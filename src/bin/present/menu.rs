//! The macOS menu bar. Picks are sent to the main loop as `Ev::Menu(id)`; most
//! are then passed on to the workspace page as an "action".

use crate::Ev;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use std::sync::Mutex;

fn item(id: &str, text: &str, accel: Option<(Modifiers, Code)>) -> MenuItem {
    MenuItem::with_id(id, text, true, accel.map(|(m, c)| Accelerator::new(m, c)))
}

/// ⌘ on macOS, Ctrl on Windows (Windows menus can't use the Windows key).
#[cfg(target_os = "macos")]
const CMD: Modifiers = Modifiers::META;
#[cfg(not(target_os = "macos"))]
const CMD: Modifiers = Modifiers::CONTROL;
/// Shows a file in Finder, or in File Explorer on Windows.
pub const FILE_BROWSER: &str = if cfg!(windows) { "Show in File Explorer" } else { "Show in Finder" };

pub fn build(proxy: crate::proxy::Proxy, native: bool) -> Menu {
    let proxy = Mutex::new(proxy);
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        let _ = proxy.lock().unwrap().send_event(Ev::Menu(e.id.0.clone()));
    }));
    let sep = PredefinedMenuItem::separator;
    let check_updates = item("check_updates", "Check for Updates…", None);
    let app = Submenu::with_items(
        "Church Show",
        true,
        &[
            &item("about", "About Church Show", None),
            &check_updates,
            &sep(),
            &item("settings", "Settings…", Some((CMD, Code::Comma))),
            &sep(),
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::services(None),
            #[cfg(target_os = "macos")]
            &sep(),
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::hide(None),
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::hide_others(None),
            #[cfg(target_os = "macos")]
            &PredefinedMenuItem::show_all(None),
            #[cfg(target_os = "macos")]
            &sep(),
            // Our own Quit (not the system one), so unsaved changes are asked about first.
            &item("quit", "Quit Church Show", Some((CMD, Code::KeyQ))),
        ],
    )
    .expect("menu");
    // A build without an update server (tools/release-servers.sh) never checks.
    if !crate::updates::available() {
        let _ = app.remove(&check_updates);
    }
    // Native presentations save as you go. The project commands handle older .finn workspaces.
    let file = if native {
        Submenu::with_items(
            "File",
            true,
            &[
                &item("new_pres", "New Presentation…", Some((CMD, Code::KeyN))),
                &item("new_service", "New Service…", Some((CMD | Modifiers::SHIFT, Code::KeyN))),
                &item("import_pres", "Import Presentation…", Some((CMD, Code::KeyI))),
                &item("export_pres", "Export Presentation…", None),
                &item("versions", "Earlier Versions…", None),
                &sep(),
                &item("import_media", "Import Media…", Some((CMD | Modifiers::SHIFT, Code::KeyI))),
                &item("import_audio", "Import Audio…", None),
                &sep(),
                &item("reveal", FILE_BROWSER, Some((CMD | Modifiers::SHIFT, Code::KeyR))),
                &item("reload_library", "Reload Library", None),
                &sep(),
                // Closes the window or panel on top (Scripture, Settings, a question); never the main window.
                &item("save_open_project", "Save Project…", None),
                &item("close_project", "Close Project", None),
                &item("close_panel", "Close Panel", Some((CMD, Code::KeyW))),
            ],
        )
        .expect("menu")
    } else {
        Submenu::with_items(
        "File",
        true,
        &[
            &item("new_project", "New Project", Some((CMD | Modifiers::SHIFT, Code::KeyN))),
            &item("open_project", "Open Project…", Some((CMD, Code::KeyO))),
            &item("close_project", "Close Project", None),
            &item("save_project", "Save", Some((CMD, Code::KeyS))),
            &item("save_project_as", "Save As…", Some((CMD | Modifiers::SHIFT, Code::KeyS))),
            &item("export_bundle", "Export Bundle…", None),
            &item("import_bundle", "Import Bundle…", None),
            &sep(),
            &item("new_pres", "New Presentation…", Some((CMD, Code::KeyN))),
            &item("import_pres", "Import Presentation…", Some((CMD, Code::KeyI))),
            &item("export_pres", "Export Presentation…", None),
            &item("revert", "Revert Presentation Edits", None),
            &sep(),
            &item("import_media", "Import Media…", Some((CMD | Modifiers::SHIFT, Code::KeyI))),
            &item("import_audio", "Import Audio…", None),
            &item("import_bible", "Import Bible…", None),
            &sep(),
            &item("reveal", FILE_BROWSER, Some((CMD | Modifiers::SHIFT, Code::KeyR))),
            &item("reload_library", "Reload Library", None),
            &sep(),
            &PredefinedMenuItem::close_window(None),
        ],
    )
    .expect("menu")
    };
    // The system's own Edit items only talk to standard text fields; the native window's
    // fields don't take them, so it gets its own items that pass the keys to the window.
    let edit = if native {
        Submenu::with_items(
            "Edit",
            true,
            &[
                &item("edit_undo", "Undo", Some((CMD, Code::KeyZ))),
                &item("edit_redo", "Redo", Some((CMD | Modifiers::SHIFT, Code::KeyZ))),
                &sep(),
                &item("edit_cut", "Cut", Some((CMD, Code::KeyX))),
                &item("edit_copy", "Copy", Some((CMD, Code::KeyC))),
                &item("edit_paste", "Paste", Some((CMD, Code::KeyV))),
                &item("edit_select_all", "Select All", Some((CMD, Code::KeyA))),
                &item("edit_duplicate", "Duplicate", Some((CMD, Code::KeyD))),
                &sep(),
                &item("find", "Find in Library", Some((CMD, Code::KeyF))),
            ],
        )
    } else {
        Submenu::with_items(
            "Edit",
            true,
            &[
                &PredefinedMenuItem::undo(None),
                &PredefinedMenuItem::redo(None),
                &sep(),
                &PredefinedMenuItem::cut(None),
                &PredefinedMenuItem::copy(None),
                &PredefinedMenuItem::paste(None),
                &PredefinedMenuItem::select_all(None),
                &sep(),
                &item("find", "Find in Library", Some((CMD, Code::KeyF))),
            ],
        )
    }
    .expect("menu");
    let presentation = Submenu::with_items(
        "Presentation",
        true,
        &[
            &item("next", "Next Slide  (→ or Space)", None),
            &item("prev", "Previous Slide  (←)", None),
            &item("next_item", "Next Playlist Item  (])", None),
            &item("prev_item", "Previous Playlist Item  ([)", None),
            &sep(),
            &item("clear_all", "Clear All  (Esc)", None),
            &item("clear_slide", "Clear Slide  (C)", None),
            &item("clear_media", "Clear Media  (M)", None),
            &item("clear_audio", "Stop Audio  (A)", None),
            &item("black", "Fade to Black  (B)", None),
            &sep(),
            &item("pause", "Pause / Play Video  (P)", None),
            &item("restart", "Restart Video  (R)", None),
        ],
    )
    .expect("menu");
    let editor = Submenu::with_items(
        "Editor",
        true,
        &[
            &item("edit_selected", "Edit Presentation", Some((CMD, Code::KeyE))),
            &sep(),
            &item("ed_duplicate", "Duplicate Slide", None),
            &item("ed_delete", "Delete Slide", None),
            &item("ed_up", "Move Slide Up", None),
            &item("ed_down", "Move Slide Down", None),
            &sep(),
            &item("ed_fill", "Fill Screen with Text Box", None),
            &item("ed_autosize", "Auto-size Text", None),
            &item("ed_apply_all", "Apply Look to All Slides…", None),
            &sep(),
            &item("apply_theme", "Apply Theme…", Some((CMD | Modifiers::SHIFT, Code::KeyT))),
            &item("save_theme", "Save Slide as Theme…", None),
        ],
    )
    .expect("menu");
    let screens = Submenu::with_items(
        "Screens",
        true,
        &[
            &item("present", "Present / Stop Presenting", Some((CMD, Code::Enter))),
            &item("stage", "Stage Display", None),
            &item("multiview", "Multiview", None),
            &sep(),
            &item("configure_screens", "Configure Screens…", Some((CMD | Modifiers::ALT, Code::Comma))),
            &item("remote", "Phone Remote…", None),
        ],
    )
    .expect("menu");
    let view = Submenu::with_items(
        "View",
        true,
        &[
            &item("mode_show", "Show", Some((CMD, Code::Digit1))),
            &item("mode_edit", "Edit", Some((CMD, Code::Digit2))),
            &sep(),
            &item("bigger", "Larger Slides", Some((CMD, Code::Equal))),
            &item("smaller", "Smaller Slides", Some((CMD, Code::Minus))),
            &item("normal", "Normal Size Slides", Some((CMD, Code::Digit0))),
            &sep(),
            // "service_layout" (Switch Service Layout) is off while grid groups are the only layout; see
            // native::services::SIDEBAR_LISTS.
            &item("layout_reset", "Reset Panel Sizes", None),
            &sep(),
            &PredefinedMenuItem::fullscreen(None),
        ],
    )
    .expect("menu");
    let window = Submenu::with_items(
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(None),
            &PredefinedMenuItem::maximize(Some("Zoom")),
            &sep(),
            &PredefinedMenuItem::bring_all_to_front(None),
        ],
    )
    .expect("menu");
    let help = Submenu::with_items(
        "Help",
        true,
        &[&item("help_keys", "Keyboard Shortcuts", Some((CMD, Code::Slash))), &item("changelog", "What's New (Changelog)", None), &item("logs", "Show Log Files", None)],
    )
    .expect("menu");
    // The native workspace keeps service work in the menus; account, settings, updates,
    // backups and help are in the profile bubble. The Window menu is a Mac convention.
    let menu = if !native {
        Menu::with_items(&[&app, &file, &edit, &presentation, &editor, &screens, &view, &window, &help])
    } else if cfg!(target_os = "macos") {
        Menu::with_items(&[&app, &file, &edit, &presentation, &editor, &screens, &view, &window])
    } else {
        Menu::with_items(&[&app, &file, &edit, &presentation, &editor, &screens, &view])
    }
    .expect("menu");
    // macOS: one menu bar for the app. Windows: attached to the workspace window
    // once it exists (see `attach_to_window`).
    #[cfg(target_os = "macos")]
    {
        menu.init_for_nsapp();
        window.set_as_windows_menu_for_nsapp();
        if !native {
            help.set_as_help_menu_for_nsapp();
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (&window, &help);
    menu
}

/// Windows: puts the menu bar in the workspace window.
#[cfg(windows)]
/// The native workspace hides the bar and opens the same menus from its Menu button (see
/// `show_as_popup`). Returns the window handle.
pub fn attach_to_window(menu: &Menu, window: &winit::window::Window, hidden: bool) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = window.window_handle().ok()?;
    let RawWindowHandle::Win32(w) = h.as_raw() else { return None };
    let hwnd = w.hwnd.get();
    // SAFETY: a live top-level window handle owned by this process.
    unsafe {
        dark_menus();
        let _ = menu.init_for_hwnd(hwnd);
        if hidden {
            let _ = menu.hide_for_hwnd(hwnd);
        }
    }
    Some(hwnd)
}

/// Windows draws this app's menus dark, like its windows. Windows has no published call for it: these two, by number in
/// uxtheme.dll since Windows 10 1903, are what other apps use. Without them the menus stay light.
#[cfg(windows)]
unsafe fn dark_menus() {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{PCSTR, w};
    const FORCE_DARK: i32 = 2;
    // SAFETY: the signatures of SetPreferredAppMode (135) and FlushMenuThemes (136).
    unsafe {
        let Ok(lib) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        let (Some(set), Some(flush)) = (GetProcAddress(lib, PCSTR(135 as *const u8)), GetProcAddress(lib, PCSTR(136 as *const u8))) else { return };
        let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
        let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
        set(FORCE_DARK);
        flush();
    }
}

/// Windows, native workspace: the menu bar is attached but hidden, and opens as a popup from
/// the Menu button or a tap of Alt on its own.
#[cfg(windows)]
#[derive(Default)]
pub struct WinMenu {
    /// The workspace window, once the menu is attached to it.
    hwnd: Option<isize>,
    /// Alt pressed with no other key, click or focus change since.
    alt_alone: bool,
}

#[cfg(windows)]
impl WinMenu {
    pub fn attach(&mut self, menu: &Menu, window: &winit::window::Window) {
        if self.hwnd.is_none() {
            self.hwnd = attach_to_window(menu, window, true);
        }
    }

    /// Whether this event finishes an Alt tap. Windows sends made-up key events when focus
    /// moves (Alt+Tab): those, and Alt with a key or a click, never count.
    pub fn alt_tapped(&mut self, event: &winit::event::WindowEvent) -> bool {
        use winit::event::{ElementState, WindowEvent};
        use winit::keyboard::{Key, NamedKey};
        match event {
            WindowEvent::KeyboardInput { event: k, is_synthetic: false, .. } => {
                let alt = matches!(k.logical_key, Key::Named(NamedKey::Alt));
                match (alt, k.state) {
                    (true, ElementState::Pressed) if !k.repeat => self.alt_alone = true,
                    (true, ElementState::Released) if self.alt_alone => {
                        self.alt_alone = false;
                        return true;
                    }
                    (false, ElementState::Pressed) => self.alt_alone = false,
                    _ => {}
                }
            }
            WindowEvent::KeyboardInput { .. } | WindowEvent::Focused(false) | WindowEvent::MouseInput { .. } => self.alt_alone = false,
            _ => {}
        }
        false
    }

    /// The whole menu as a popup at (x, y) in the window (logical pixels). Picks go through
    /// the same menu events as the menu bar.
    pub fn show(&self, menu: &Menu, x: f64, y: f64) {
        use muda::ContextMenu;
        let Some(hwnd) = self.hwnd else { return };
        // SAFETY: the workspace window's handle, from `attach_to_window`.
        unsafe {
            menu.show_context_menu_for_hwnd(hwnd, Some(muda::dpi::Position::Logical(muda::dpi::LogicalPosition::new(x, y))));
        }
    }
}
