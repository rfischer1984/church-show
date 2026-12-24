//! NDI® video output, using the NDI runtime installed on the Mac (loaded at run
//! time, so Church Show runs fine without it). NDI® is a registered trademark
//! of Vizrt NDI AB; the runtime comes from https://ndi.video (NDI Tools).
//!
//! Each sender has its own thread that sends the latest frame at 30 fps
//! (NDI receivers expect a steady stream), clocked by the NDI library.

use libloading::{Library, Symbol};
use std::ffi::{CString, c_char, c_void};
#[cfg_attr(windows, allow(unused_imports))]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[repr(C)]
struct SendCreate {
    p_ndi_name: *const c_char,
    p_groups: *const c_char,
    clock_video: bool,
    clock_audio: bool,
}

#[repr(C)]
struct VideoFrameV2 {
    xres: i32,
    yres: i32,
    four_cc: u32,
    frame_rate_n: i32,
    frame_rate_d: i32,
    picture_aspect_ratio: f32,
    frame_format_type: i32,
    timecode: i64,
    p_data: *const u8,
    line_stride_in_bytes: i32,
    p_metadata: *const c_char,
    timestamp: i64,
}

const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    (a as u32) | ((b as u32) << 8) | ((c as u32) << 16) | ((d as u32) << 24)
}
const FOURCC_BGRA: u32 = fourcc(b'B', b'G', b'R', b'A');
const FOURCC_BGRX: u32 = fourcc(b'B', b'G', b'R', b'X');
const FRAME_PROGRESSIVE: i32 = 1;
const TIMECODE_SYNTHESIZE: i64 = i64::MAX;

type InitFn = unsafe extern "C" fn() -> bool;
type CreateFn = unsafe extern "C" fn(*const SendCreate) -> *mut c_void;
type SendVideoFn = unsafe extern "C" fn(*mut c_void, *const VideoFrameV2);
type DestroyFn = unsafe extern "C" fn(*mut c_void);

struct Lib {
    lib: Library,
    path: PathBuf,
}

/// Where the NDI runtime is usually installed.
fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("OPENPRESENTER_NDI_LIB") {
        v.push(PathBuf::from(p));
    }
    // The NDI runtime installer sets these (Windows; also on some Macs).
    let lib_name = if cfg!(windows) { "Processing.NDI.Lib.x64.dll" } else { "libndi.dylib" };
    for var in ["NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5"] {
        if let Some(d) = std::env::var_os(var) {
            v.push(PathBuf::from(d).join(lib_name));
        }
    }
    #[cfg(windows)]
    {
        // NDI Tools / NDI Runtime: C:\Program Files\NDI\<NDI 6 Runtime | NDI 6 Tools …>\…\Processing.NDI.Lib.x64.dll
        for root in [std::env::var_os("ProgramFiles"), std::env::var_os("ProgramFiles(x86)")].into_iter().flatten() {
            let ndi = PathBuf::from(root).join("NDI");
            let mut dirs = vec![ndi.clone()];
            for _ in 0..3 {
                let next: Vec<PathBuf> = dirs.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())).collect();
                v.extend(dirs.iter().map(|d| d.join(lib_name)).filter(|p| p.exists()));
                dirs = next;
            }
        }
    }
    #[cfg(not(windows))]
    for p in [
        "/usr/local/lib/libndi.dylib",
        "/usr/local/lib/libndi.6.dylib",
        "/usr/local/lib/libndi.5.dylib",
        "/Library/NDI SDK for Apple/lib/macOS/libndi.dylib",
        "/Library/NDI 6 SDK/lib/macOS/libndi.dylib",
    ] {
        v.push(PathBuf::from(p));
    }
    // NDI Tools (Video Monitor, Scan Converter, …) carry the runtime inside each app,
    // as libndi.dylib or libndi_advanced.dylib (same API).
    #[cfg(not(windows))]
    {
        v.extend(ndi_tools_libs(Path::new("/Applications")));
        v.extend(ndi_tools_libs(Path::new("/Applications/NDI Tools")));
        v.extend(ndi_tools_libs(&churchshow::platform::home().join("Applications")));
    }
    v
}

/// The NDI runtimes inside the NDI Tools apps in `dir` (plain libndi first).
#[cfg(not(windows))]
fn ndi_tools_libs(dir: &Path) -> Vec<PathBuf> {
    let mut apps: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("NDI") && n.ends_with(".app")))
        .collect();
    apps.sort();
    let mut v = Vec::new();
    for name in ["libndi.dylib", "libndi_advanced.dylib"] {
        v.extend(apps.iter().map(|a| a.join("Contents/Frameworks").join(name)).filter(|p| p.exists()));
    }
    v
}

fn lib() -> Result<&'static Lib, String> {
    // Found once, then kept; while missing, look again each time (e.g. right after installing NDI Tools).
    static LIB: std::sync::Mutex<Option<&'static Lib>> = std::sync::Mutex::new(None);
    let mut g = LIB.lock().unwrap();
    if let Some(l) = *g {
        return Ok(l);
    }
    let mut why = None;
    for p in candidates() {
        if !p.exists() {
            continue;
        }
        // SAFETY: loading the vendor's NDI runtime; its initializer has no preconditions.
        let lib = match unsafe { Library::new(&p) } {
            Ok(l) => l,
            Err(e) => {
                why.get_or_insert(format!("NDI was found ({}) but couldn't be loaded: {e}", p.display()));
                continue;
            }
        };
        let ok = unsafe { lib.get::<InitFn>(b"NDIlib_initialize\0").map(|f| f()) };
        if matches!(ok, Ok(true)) {
            let l: &'static Lib = Box::leak(Box::new(Lib { lib, path: p }));
            *g = Some(l);
            return Ok(l);
        }
    }
    Err(why.unwrap_or_else(|| "NDI isn't installed yet. Click “Install NDI Tools…”, install it, then turn this screen off and on again.".into()))
}

/// Whether NDI can be used, and from where (for Settings).
pub fn status() -> Result<String, String> {
    lib().map(|l| l.path.display().to_string())
}

/// The frame a sender shows: BGRA bytes (non-premultiplied when alpha matters).
struct Latest {
    w: u32,
    h: u32,
    bytes: Arc<Vec<u8>>,
    alpha: bool,
    /// Bumped whenever the picture actually changes.
    seq: u64,
    standby: bool,
}

fn blank_frame(w: u32, h: u32, alpha: bool, seq: u64) -> Latest {
    Latest { w, h, bytes: Arc::new(vec![0; w as usize * h as usize * 4]), alpha, seq, standby: true }
}

/// While the picture doesn't change, it's re-sent only this often (receivers keep
/// showing the last frame); a new picture goes out right away.
const STANDBY_RESEND: std::time::Duration = std::time::Duration::from_millis(100);
const IDLE_RESEND: std::time::Duration = std::time::Duration::from_millis(500);

pub struct Sender {
    pub name: String,
    latest: Arc<Mutex<Option<Latest>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

struct Instance(*mut c_void);
// SAFETY: an NDI send instance may be used from the thread that owns it; we only
// move it into that one sending thread.
unsafe impl Send for Instance {}

impl Sender {
    pub fn new(name: &str, transparent: bool) -> Result<Sender, String> {
        let l = lib()?;
        let cname = CString::new(name.replace('\0', "")).map_err(|e| e.to_string())?;
        let create: Symbol<CreateFn> = unsafe { l.lib.get(b"NDIlib_send_create\0") }.map_err(|e| e.to_string())?;
        let desc = SendCreate { p_ndi_name: cname.as_ptr(), p_groups: std::ptr::null(), clock_video: true, clock_audio: false };
        let inst = unsafe { create(&desc) };
        if inst.is_null() {
            return Err("NDI couldn't create the source".into());
        }
        let inst = Instance(inst);
        let latest: Arc<Mutex<Option<Latest>>> = Arc::new(Mutex::new(Some(blank_frame(1920, 1080, transparent, 0))));
        let stop = Arc::new(AtomicBool::new(false));
        let (lt, st) = (latest.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name(format!("ndi {name}"))
            .spawn(move || {
                let inst = inst;
                let send: Symbol<SendVideoFn> = match unsafe { l.lib.get(b"NDIlib_send_send_video_v2\0") } {
                    Ok(f) => f,
                    Err(_) => return,
                };
                let destroy: Symbol<DestroyFn> = match unsafe { l.lib.get(b"NDIlib_send_destroy\0") } {
                    Ok(f) => f,
                    Err(_) => return,
                };
                let black = Arc::new(vec![0u8; 1920 * 1080 * 4]);
                let mut sent: Option<(u64, std::time::Instant)> = None;
                while !st.load(Ordering::SeqCst) {
                    let (w, h, bytes, alpha, seq, standby) = match lt.lock().unwrap().as_ref() {
                        Some(f) => (f.w, f.h, f.bytes.clone(), f.alpha, f.seq, f.standby),
                        None => (1920, 1080, black.clone(), false, 0, true),
                    };
                    // Nothing new: only a keep-alive copy now and then (most of NDI's
                    // CPU use is compressing frames, so re-sending a still picture at
                    // 30 fps is wasted work).
                    if sent.is_some_and(|(s, at)| s == seq && at.elapsed() < if standby { STANDBY_RESEND } else { IDLE_RESEND }) {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    sent = Some((seq, std::time::Instant::now()));
                    let frame = VideoFrameV2 {
                        xres: w as i32,
                        yres: h as i32,
                        four_cc: if alpha { FOURCC_BGRA } else { FOURCC_BGRX },
                        frame_rate_n: 30000,
                        frame_rate_d: 1000,
                        picture_aspect_ratio: w as f32 / h.max(1) as f32,
                        frame_format_type: FRAME_PROGRESSIVE,
                        timecode: TIMECODE_SYNTHESIZE,
                        p_data: bytes.as_ptr(),
                        line_stride_in_bytes: (w * 4) as i32,
                        p_metadata: std::ptr::null(),
                        timestamp: 0,
                    };
                    // Synchronous send; with clock_video the library paces changing pictures to 30 fps.
                    unsafe { send(inst.0, &frame) };
                }
                unsafe { destroy(inst.0) };
            })
            .map_err(|e| e.to_string())?;
        Ok(Sender { name: name.into(), latest, stop, thread: Some(thread) })
    }

    /// Replaces the picture being sent. `alpha`: keep transparency (text-only outputs).
    /// Keep the named source available to receivers without sending the show.
    pub fn set_standby(&self, w: u32, h: u32, transparent: bool) {
        let mut latest = self.latest.lock().unwrap();
        if latest.as_ref().is_some_and(|f| f.standby && f.w == w && f.h == h && f.alpha == transparent) { return; }
        let seq = latest.as_ref().map_or(0, |f| f.seq + 1);
        *latest = Some(blank_frame(w, h, transparent, seq));
    }
    pub fn set_frame(&self, img: &churchshow::render::Image, alpha: bool) {
        let mut bytes = Vec::with_capacity(img.pixels.len() * 4);
        for &p in &img.pixels {
            let a = p >> 24;
            let (mut r, mut g, mut b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
            if alpha && a > 0 && a < 255 {
                // Our pixels are premultiplied; NDI's BGRA isn't.
                r = (r * 255 + a / 2) / a;
                g = (g * 255 + a / 2) / a;
                b = (b * 255 + a / 2) / a;
            }
            bytes.extend_from_slice(&[b.min(255) as u8, g.min(255) as u8, r.min(255) as u8, if alpha { a as u8 } else { 255 }]);
        }
        let mut g = self.latest.lock().unwrap();
        let seq = match g.as_ref() {
            // Same picture again (e.g. a redraw with nothing new): keep it, don't count it as a change.
            Some(f) if !f.standby && f.w == img.width && f.h == img.height && f.alpha == alpha && *f.bytes == bytes => return,
            Some(f) => f.seq + 1,
            None => 1,
        };
        *g = Some(Latest { w: img.width, h: img.height, bytes: Arc::new(bytes), alpha, seq, standby: false });
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod standby_tests {
    use super::*;
    #[test]
    fn standby_source_has_no_presentation_pixels_and_keeps_its_alpha_mode() {
        for alpha in [false, true] {
            let frame = blank_frame(16, 9, alpha, 42);
            assert!(frame.standby); assert_eq!(frame.alpha, alpha); assert_eq!(frame.seq,42);
            assert!(frame.bytes.iter().all(|b| *b == 0));
            assert_eq!(frame.bytes.len(),16*9*4);
        }
        assert!(STANDBY_RESEND < IDLE_RESEND);
    }
}
