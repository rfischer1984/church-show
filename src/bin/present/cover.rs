//! Output and Stage windows that fill a display.
//!
//! On a Mac a window covering the display is a plain borderless window over it (above that display's menu bar),
//! not macOS full screen: full screen gives the window a Space of its own, and switching to it took the
//! workspace off the operator's screen when Present was clicked with an extended display (0.77.2).
//! Elsewhere it's winit's borderless full screen.

use winit::monitor::MonitorHandle;
use winit::window::{Window, WindowAttributes};

/// Window attributes for a window that covers `monitor`.
pub fn attrs(attrs: WindowAttributes, monitor: MonitorHandle) -> WindowAttributes {
    #[cfg(target_os = "macos")]
    {
        let (pos, size) = mac::frame(&monitor);
        attrs.with_decorations(false).with_resizable(false).with_position(pos).with_inner_size(size)
    }
    #[cfg(not(target_os = "macos"))]
    {
        attrs.with_fullscreen(Some(winit::window::Fullscreen::Borderless(Some(monitor))))
    }
}

/// After the window is made with `attrs`: on a Mac, lifts it above the menu bar and keeps it on its display.
pub fn made(window: &Window) {
    #[cfg(target_os = "macos")]
    mac::lift(window, true);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

/// After an output window that doesn't cover a display is made: it floats above every app, and on a Mac it shows
/// on every Space, so a full-screen app or another desktop doesn't hide it (0.77.3).
pub fn float(window: &Window) {
    #[cfg(target_os = "macos")]
    mac::lift(window, false);
    window.set_window_level(winit::window::WindowLevel::AlwaysOnTop);
}

/// macOS can make an app's windows tabs of one window; the workspace must never become a tab on the
/// projector (seen with 0.77.1's full-screen output), so Church Show turns that off at start.
pub fn no_tabs() {
    #[cfg(target_os = "macos")]
    // SAFETY: a class method, called on the main thread at start.
    unsafe {
        let _: () = objc2::msg_send![objc2::class!(NSWindow), setAllowsAutomaticWindowTabbing: false];
    }
}

/// Whether the window covers a display now.
pub fn covers(window: &Window) -> bool {
    #[cfg(target_os = "macos")]
    {
        !window.is_decorated()
    }
    #[cfg(not(target_os = "macos"))]
    {
        window.fullscreen().is_some()
    }
}

/// Covers `monitor` with the window, or (None) makes it a floating window again (see `float`).
pub fn set(window: &Window, monitor: Option<MonitorHandle>) {
    #[cfg(target_os = "macos")]
    match monitor {
        Some(m) => {
            window.set_decorations(false);
            window.set_resizable(false);
            let (pos, size) = mac::frame(&m);
            window.set_outer_position(pos);
            let _ = window.request_inner_size(size);
            mac::lift(window, true);
        }
        None => {
            window.set_decorations(true);
            window.set_resizable(true);
            let _ = window.request_inner_size(winit::dpi::LogicalSize::new(640.0, 360.0));
            float(window);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let windowed = monitor.is_none();
        window.set_fullscreen(monitor.map(|m| winit::window::Fullscreen::Borderless(Some(m))));
        if windowed {
            float(window);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::dpi::{LogicalPosition, LogicalSize};
    use winit::monitor::MonitorHandle;
    use winit::window::Window;

    /// The display's frame in points. Its pixels are counted at its own scale, which can differ from the scale of
    /// the display the window starts on (a Retina laptop and a TV), so points place the window right on both.
    pub(super) fn frame(m: &MonitorHandle) -> (LogicalPosition<f64>, LogicalSize<f64>) {
        let sf = m.scale_factor();
        (m.position().to_logical(sf), m.size().to_logical(sf))
    }

    /// NSMainMenuWindowLevel + 1: over the menu bar and the Dock.
    const OVER_MENU_BAR: isize = 25;
    /// canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary: stays on its display whatever Space
    /// the operator's screen shows, and Cmd-` doesn't land on it.
    const STAY: usize = 1 | (1 << 4) | (1 << 6) | (1 << 8);
    /// NSFloatingWindowLevel.
    const FLOATING: isize = 3;
    /// canJoinAllSpaces | fullScreenAuxiliary | canJoinAllApplications (macOS 13+): a floating output window shows on
    /// every Space, including another app's full-screen Space.
    const EVERY_SPACE: usize = 1 | (1 << 8) | (1 << 18);

    /// `up`: covers its display (over the menu bar, on its display whatever Space shows); otherwise a floating window
    /// on every Space.
    pub(super) fn lift(window: &Window, up: bool) {
        let Ok(handle) = window.window_handle() else { return };
        let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
        // SAFETY: winit's NSView for this window, used on the main thread (window events run there).
        unsafe {
            let view: &AnyObject = h.ns_view.cast().as_ref();
            let ns_window: *mut AnyObject = msg_send![view, window];
            let Some(ns_window) = ns_window.as_ref() else { return };
            let _: () = msg_send![ns_window, setLevel: if up { OVER_MENU_BAR } else { FLOATING }];
            let _: () = msg_send![ns_window, setCollectionBehavior: if up { STAY } else { EVERY_SPACE }];
            // NSWindowTabbingModeDisallowed: never a tab, and nothing becomes a tab of it.
            let _: () = msg_send![ns_window, setTabbingMode: 2isize];
        }
    }
}
