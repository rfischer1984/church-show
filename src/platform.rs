//! The app's name and folders, and the few things that differ between macOS and Windows: where settings and logs
//! live, file/folder pickers, and showing things in Finder / Explorer.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The user's home folder.
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The app's name, as people see it.
pub const APP_NAME: &str = "Church Show";
/// The app's name before it became Church Show (used once, to move old folders).
const OLD_NAME: &str = "OpenPresenter";

fn app_dir_named(name: &str) -> PathBuf {
    #[cfg(windows)]
    if let Some(d) = std::env::var_os("APPDATA") {
        return PathBuf::from(d).join(name);
    }
    home().join("Library/Application Support").join(name)
}

/// Church Show's settings folder: ~/Library/Application Support/Church Show (macOS)
/// or %APPDATA%\Church Show (Windows).
pub fn app_dir() -> PathBuf {
    app_dir_named(APP_NAME)
}

/// The date and time at the start of a line in the log.
pub fn log_time() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Where logs go: ~/Library/Logs/Church Show or %LOCALAPPDATA%\Church Show\Logs.
pub fn logs_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(d) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(d).join(APP_NAME).join("Logs");
    }
    home().join("Library/Logs").join(APP_NAME)
}

/// The default presentations folder: Documents/Church Show Library.
pub fn default_library() -> PathBuf {
    home().join("Documents").join(format!("{APP_NAME} Library"))
}

/// Old → new folder pairs from the rename to Church Show.
fn renamed_folders() -> [(PathBuf, PathBuf); 2] {
    [
        (app_dir_named(OLD_NAME), app_dir()),
        (home().join("Documents").join(format!("{OLD_NAME} Library")), default_library()),
    ]
}

/// Points a saved path (or text holding paths) at the renamed folders. Paths that
/// don't mention an old folder come back unchanged.
pub fn update_old_paths(text: &str) -> std::borrow::Cow<'_, str> {
    let mut out = std::borrow::Cow::Borrowed(text);
    for (old, new) in renamed_folders() {
        let (old, new) = (old.display().to_string(), new.display().to_string());
        // As written in a file, and as escaped inside JSON (Windows backslashes).
        for (o, n) in [(old.clone(), new.clone()), (old.replace('\\', "\\\\"), new.replace('\\', "\\\\"))] {
            if out.contains(&o) {
                out = std::borrow::Cow::Owned(out.replace(&o, &n));
            }
        }
    }
    out
}

/// One-time move after the rename from OpenPresenter: renames the settings folder and
/// Documents/OpenPresenter Library (nothing is copied or deleted), then points the
/// app's own saved settings at the new folders. Does nothing once done, or when a
/// Church Show folder already exists. Returns what was moved, for the log.
pub fn move_old_folders() -> Vec<String> {
    let mut moved = Vec::new();
    let mut app_moved = false;
    for (i, (old, new)) in renamed_folders().into_iter().enumerate() {
        if old.is_dir() && !new.exists() {
            match std::fs::rename(&old, &new) {
                Ok(()) => {
                    moved.push(format!("{} → {}", old.display(), new.display()));
                    app_moved |= i == 0;
                }
                Err(e) => moved.push(format!("couldn't move {}: {e}", old.display())),
            }
        }
    }
    if app_moved {
        fix_saved_paths(&app_dir());
    }
    moved
}

/// Rewrites old folder paths in the app's own .json files (settings, playlists,
/// routes, project workspaces…). Presentations are fixed as they load instead.
fn fix_saved_paths(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            fix_saved_paths(&p);
        } else if p.extension().is_some_and(|x| x == "json") {
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let mut fixed = update_old_paths(&text).into_owned();
            // The library's own section in order.json is keyed by the app's name.
            if p.file_name().is_some_and(|n| n == "order.json") {
                fixed = fixed.replace(&format!("\"{OLD_NAME}\":"), &format!("\"{APP_NAME}\":"));
            }
            if fixed != text {
                let tmp = p.with_extension("json.moving");
                if std::fs::write(&tmp, &fixed).is_ok() {
                    let _ = std::fs::rename(&tmp, &p);
                }
            }
        }
    }
}

#[cfg(test)]
mod rename_tests {
    /// Reads this computer's sound output (prints it; the result depends on the computer).
    #[test]
    fn reads_the_sound_output() {
        let out = super::sound_output();
        eprintln!("sound output: {out:?}");
        #[cfg(target_os = "macos")]
        assert!(out.is_ok(), "{out:?}");
    }

    #[test]
    fn old_folder_paths_point_at_the_new_ones() {
        let old_lib = super::home().join("Documents").join("OpenPresenter Library").join("Song.bcog").display().to_string();
        let fixed = super::update_old_paths(&old_lib);
        assert_eq!(fixed, super::default_library().join("Song.bcog").display().to_string());
        let other = "/Users/x/Pictures/OpenPresenter.png";
        assert_eq!(super::update_old_paths(other), other, "unrelated paths stay");
    }
}

/// A command that doesn't flash a console window on Windows.
fn quiet(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// What a Windows Open or Save dialog asks for.
#[cfg(windows)]
struct WinDialog<'a> {
    title: &'a str,
    multiple: bool,
    folder: bool,
    /// Save dialog with this file name (Open when None).
    save_name: Option<&'a str>,
    /// Only this kind of file ("finn").
    extension: Option<&'a str>,
}

/// Windows' own Open or Save dialog, shown by Church Show itself and owned by its window,
/// so it opens in front of Church Show on the screen Church Show is on. (A dialog from a
/// separate PowerShell process opened on the main screen, or behind Church Show.) Works
/// from any thread. Empty if cancelled.
#[cfg(windows)]
fn windows_dialog(w: WinDialog) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    use windows::core::{Interface, HSTRING, PCWSTR};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let picked = (|| -> windows::core::Result<Vec<PathBuf>> {
            let (open, save): (Option<IFileOpenDialog>, Option<IFileSaveDialog>) = if w.save_name.is_some() {
                (None, Some(CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?))
            } else {
                (Some(CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?), None)
            };
            let d: IFileDialog = match (&open, &save) {
                (Some(o), _) => o.cast()?,
                (_, Some(s)) => s.cast()?,
                _ => unreachable!(),
            };
            let mut opts = d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            if save.is_some() {
                opts |= FOS_OVERWRITEPROMPT;
            } else if w.folder {
                opts |= FOS_PICKFOLDERS;
            } else {
                opts |= FOS_FILEMUSTEXIST;
            }
            if w.multiple {
                opts |= FOS_ALLOWMULTISELECT;
            }
            d.SetOptions(opts)?;
            d.SetTitle(&HSTRING::from(w.title.trim_end_matches(':')))?;
            // Kept alive until the dialog closes (the filter points at them).
            let (label, pattern) = match w.extension {
                Some(e) => (HSTRING::from(format!("Church Show (*.{e})")), HSTRING::from(format!("*.{e}"))),
                None => (HSTRING::new(), HSTRING::new()),
            };
            if let Some(e) = w.extension {
                d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(label.as_ptr()), pszSpec: PCWSTR(pattern.as_ptr()) }])?;
                d.SetDefaultExtension(&HSTRING::from(e))?;
            }
            if let Some(n) = w.save_name {
                d.SetFileName(&HSTRING::from(n))?;
            }
            // Owned by Church Show's window when that's the one in front.
            let front = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(front, Some(&mut pid));
            let owner = (pid == std::process::id()).then_some(front);
            if d.Show(owner).is_err() {
                return Ok(Vec::new()); // cancelled
            }
            let mut items = Vec::new();
            match (&open, &save) {
                (Some(o), _) => {
                    let all = o.GetResults()?;
                    for i in 0..all.GetCount()? {
                        items.push(all.GetItemAt(i)?);
                    }
                }
                (_, Some(s)) => items.push(s.GetResult()?),
                _ => {}
            }
            let mut out = Vec::new();
            for it in items {
                let name = it.GetDisplayName(SIGDN_FILESYSPATH)?;
                if let Ok(p) = name.to_string() {
                    out.push(PathBuf::from(p));
                }
                CoTaskMemFree(Some(name.0 as _));
            }
            Ok(out)
        })();
        if com.is_ok() {
            CoUninitialize();
        }
        picked.unwrap_or_else(|e| {
            eprintln!("warning: the file dialog didn't open: {e}");
            Vec::new()
        })
    }
}

/// Native file picker. Empty if cancelled.
pub fn choose_files(prompt: &str, multiple: bool) -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        windows_dialog(WinDialog { title: prompt, multiple, folder: false, save_name: None, extension: None })
    }
    #[cfg(not(windows))]
    {
        let script = if multiple {
            "on run argv\nactivate\nset fs to choose file with prompt (item 1 of argv) with multiple selections allowed\nset o to \"\"\nrepeat with f in fs\nset o to o & POSIX path of f & linefeed\nend repeat\nreturn o\nend run"
        } else {
            "on run argv\nactivate\nreturn POSIX path of (choose file with prompt (item 1 of argv))\nend run"
        };
        match quiet("/usr/bin/osascript").args(["-e", script, prompt]).output() {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect(),
            _ => Vec::new(),
        }
    }
}

/// Native folder picker. None if cancelled.
pub fn choose_folder(prompt: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        windows_dialog(WinDialog { title: prompt, multiple: false, folder: true, save_name: None, extension: None }).into_iter().next()
    }
    #[cfg(not(windows))]
    {
        let script = "on run argv\nactivate\nreturn POSIX path of (choose folder with prompt (item 1 of argv))\nend run";
        match quiet("/usr/bin/osascript").args(["-e", script, prompt]).output() {
            Ok(o) if o.status.success() => {
                let p = String::from_utf8_lossy(&o.stdout).trim().trim_end_matches('/').to_string();
                (!p.is_empty()).then(|| PathBuf::from(p))
            }
            _ => None,
        }
    }
}

/// Shows a file selected in Finder / Explorer.
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let path = PathBuf::from(path.display().to_string().replace('/', "\\"));
        std::thread::spawn(move || {
            if select_in_explorer(&path).is_err() {
                // Explorer reads its command line itself: only the path goes in quotes, or a path with spaces opens Documents.
                let _ = quiet("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
            }
        });
    }
    #[cfg(not(windows))]
    let _ = Command::new("/usr/bin/open").arg("-R").arg(path).spawn();
}

/// Opens the file's folder with the file selected, also when that folder is open already.
#[cfg(windows)]
fn select_in_explorer(path: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    // SAFETY: COM is started and ended on this thread, and the item list is freed once.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let item = ILCreateFromPathW(&windows::core::HSTRING::from(path));
        let shown = if item.is_null() { Err(windows::core::Error::from_thread()) } else { SHOpenFolderAndSelectItems(item, None, 0) };
        if !item.is_null() {
            ILFree(Some(item));
        }
        CoUninitialize();
        shown
    }
}

/// Seconds since 1970 by this computer's clock.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Opens a folder, file or web address with the system's default app.
pub fn open(target: &str) {
    #[cfg(windows)]
    let _ = quiet("explorer.exe").arg(target).spawn();
    #[cfg(not(windows))]
    let _ = Command::new("/usr/bin/open").arg(target).spawn();
}

/// The system's own file picker, for projects and exports (`extension` says which). macOS must call this on its UI
/// thread. Some(name) asks where to save; None asks what to open.
pub fn choose_document_file(name: Option<&str>, extension: &str) -> anyhow::Result<Option<PathBuf>> {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSSavePanel, NSOpenPanel, NSModalResponseOK, NSModalResponseCancel};
        use objc2_foundation::{NSArray, NSString};
        let mtm = MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("The project dialog must run on the main thread"))?;
        fn finish(panel: &NSSavePanel, extension: &str) -> anyhow::Result<Option<PathBuf>> {
            #[allow(deprecated)]
            panel.setAllowedFileTypes(Some(&NSArray::from_slice(&[&*NSString::from_str(extension)])));
            let response = panel.runModal();
            if response == NSModalResponseCancel { return Ok(None); }
            anyhow::ensure!(response == NSModalResponseOK, "The project file dialog could not be opened");
            let path = panel.URL().and_then(|u| u.path()).ok_or_else(|| anyhow::anyhow!("The dialog did not return a file path"))?;
            Ok(Some(PathBuf::from(path.to_string())))
        }
        if let Some(name) = name {
            let panel = NSSavePanel::savePanel(mtm);
            panel.setTitle(Some(&NSString::from_str(match extension { "bcog" => "Export Presentation", "zip" => "Export Bundle", _ => "Save Project As" })));
            panel.setCanCreateDirectories(true);
            panel.setNameFieldStringValue(&NSString::from_str(name));
            finish(&panel, extension)
        } else {
            let panel = NSOpenPanel::openPanel(mtm);
            panel.setTitle(Some(&NSString::from_str(if extension == "zip" { "Import Bundle" } else { "Open Project" })));
            panel.setCanChooseDirectories(false); panel.setCanChooseFiles(true); panel.setAllowsMultipleSelection(false);
            finish(&panel, extension)
        }
    }
    #[cfg(windows)]
    {
        let title = match (name.is_some(), extension) {
            (true, "bcog") => "Export Presentation",
            (true, "zip") => "Export Bundle",
            (true, _) => "Save Project As",
            (false, "zip") => "Import Bundle",
            (false, _) => "Open Project",
        };
        Ok(windows_dialog(WinDialog { title, multiple: false, folder: false, save_name: name, extension: Some(extension) }).into_iter().next())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    { let _ = (name, extension); anyhow::bail!("Project file dialogs are supported on macOS and Windows") }
}

/// Free space, in bytes, on the disk that holds `path` (for the person using this computer).
pub fn free_space(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        #[allow(clippy::unnecessary_cast)]
        return Some(st.f_bavail as u64 * st.f_frsize as u64);
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free: u64 = 0;
        let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        return (ok != 0).then_some(free);
    }
    #[allow(unreachable_code)]
    None
}

/// The computer's sound output, where Church Show's audio and video sound plays (the system's default).
#[derive(Clone, Debug, PartialEq)]
pub struct SoundOutput {
    /// The output's name, as the system's Sound settings show it.
    pub name: String,
    pub muted: bool,
    /// The output's volume, 0.0–1.0, when the system reports one.
    pub volume: Option<f32>,
}

/// The default sound output. Ok(None): the computer has none. Err: it couldn't be read.
pub fn sound_output() -> anyhow::Result<Option<SoundOutput>> {
    #[cfg(target_os = "macos")]
    return mac_sound::default_output();
    #[cfg(windows)]
    return win_sound::default_output();
    #[allow(unreachable_code)]
    Err(anyhow::anyhow!("not supported on this system"))
}

#[cfg(target_os = "macos")]
mod mac_sound {
    use super::SoundOutput;
    use std::ffi::c_void;

    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(id: u32, address: *const Address, qualifier_size: u32, qualifier: *const c_void, size: *mut u32, data: *mut c_void) -> i32;
        fn AudioObjectHasProperty(id: u32, address: *const Address) -> u8;
    }

    const fn code(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }
    const SYSTEM: u32 = 1;
    const GLOBAL: u32 = code(b"glob");
    const OUTPUT: u32 = code(b"outp");
    const MAIN: u32 = 0;

    fn get<T: Copy>(id: u32, selector: u32, scope: u32, element: u32) -> Option<T> {
        let address = Address { selector, scope, element };
        if unsafe { AudioObjectHasProperty(id, &address) } == 0 {
            return None;
        }
        let mut value = std::mem::MaybeUninit::<T>::zeroed();
        let mut size = std::mem::size_of::<T>() as u32;
        let status = unsafe { AudioObjectGetPropertyData(id, &address, 0, std::ptr::null(), &mut size, value.as_mut_ptr().cast()) };
        (status == 0 && size as usize == std::mem::size_of::<T>()).then(|| unsafe { value.assume_init() })
    }

    fn name(id: u32) -> String {
        let address = Address { selector: code(b"name"), scope: GLOBAL, element: MAIN };
        let mut buf = [0u8; 256];
        let mut size = buf.len() as u32;
        let status = unsafe { AudioObjectGetPropertyData(id, &address, 0, std::ptr::null(), &mut size, buf.as_mut_ptr().cast()) };
        if status != 0 {
            return String::new();
        }
        let end = buf[..size as usize].iter().position(|b| *b == 0).unwrap_or(size as usize);
        String::from_utf8_lossy(&buf[..end]).trim().to_string()
    }

    pub(super) fn default_output() -> anyhow::Result<Option<SoundOutput>> {
        let id: u32 = get(SYSTEM, code(b"dOut"), GLOBAL, MAIN).ok_or_else(|| anyhow::anyhow!("the sound output couldn't be read"))?;
        if id == 0 {
            return Ok(None);
        }
        let muted = get::<u32>(id, code(b"mute"), OUTPUT, MAIN).is_some_and(|m| m != 0);
        // The output's main volume (the one the menu bar's slider moves), else its first channel's.
        let volume = get::<f32>(id, code(b"vmvc"), OUTPUT, MAIN).or_else(|| get::<f32>(id, code(b"volm"), OUTPUT, MAIN)).or_else(|| get::<f32>(id, code(b"volm"), OUTPUT, 1));
        Ok(Some(SoundOutput { name: name(id), muted, volume }))
    }
}

#[cfg(windows)]
mod win_sound {
    use super::SoundOutput;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};

    pub(super) fn default_output() -> anyhow::Result<Option<SoundOutput>> {
        unsafe {
            // Already set up on this thread is fine.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            // No output at all: Windows says "not found".
            let Ok(device) = devices.GetDefaultAudioEndpoint(eRender, eConsole) else { return Ok(None) };
            let name = device
                .OpenPropertyStore(STGM_READ)
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
                .map(|v| v.to_string())
                .unwrap_or_default();
            let volume: Option<IAudioEndpointVolume> = device.Activate(CLSCTX_ALL, None).ok();
            let muted = volume.as_ref().and_then(|v| v.GetMute().ok()).is_some_and(|m| m.as_bool());
            let level = volume.as_ref().and_then(|v| v.GetMasterVolumeLevelScalar().ok());
            Ok(Some(SoundOutput { name, muted, volume: level }))
        }
    }
}
