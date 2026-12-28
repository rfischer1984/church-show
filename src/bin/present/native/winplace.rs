//! Windows: a window in front of the others, and the workspace window kept clear of the taskbar and maximized again
//! if it was when Church Show was last used.

#[cfg(windows)]
use super::ComponentHandle;
use super::Workspace;
use slint::winit_030::WinitWindowAccessor;
#[cfg(windows)]
use std::cell::Cell;

/// Brings a window to the front, back from minimized.
pub(super) fn to_front(w: &slint::Window) {
    if w.is_minimized() {
        w.set_minimized(false);
    }
    w.with_winit_window(|w| {
        #[cfg(windows)]
        if let Some(h) = handle(w) {
            // SAFETY: a live window of this process.
            let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(h) };
        }
        w.focus_window();
    });
}

/// Puts the workspace where it belongs once its window exists.
pub(super) fn settle(ui: &std::sync::Arc<crate::ui::Ui>, ws: &Workspace) {
    #[cfg(windows)]
    {
        let maximized = ui.native_pref(MAXIMIZED).as_deref() == Some("true");
        place_soon(ws.as_weak(), maximized, 0);
    }
    #[cfg(not(windows))]
    let _ = (ui, ws);
}

/// Windows makes the window a moment after it's asked for, and can still move or resize it while it opens: it's
/// put in place once it's there, and looked at a few times more before its place counts as the operator's.
#[cfg(windows)]
fn place_soon(weak: slint::Weak<Workspace>, maximized: bool, placed: u32) {
    slint::Timer::single_shot(std::time::Duration::from_millis(if placed == 0 { 20 } else { 200 }), move || {
        let Some(ws) = weak.upgrade() else { return };
        let there = ws.window().with_winit_window(|w| {
            if !w.is_visible().unwrap_or(true) {
                return false;
            }
            if maximized {
                if !w.is_maximized() {
                    w.set_maximized(true);
                } else {
                    keep_restored_clear(w);
                }
            } else if !w.is_maximized() {
                keep_clear(w);
            }
            true
        }) == Some(true);
        let placed = placed + u32::from(there);
        if placed < 5 {
            place_soon(weak, maximized, placed);
        } else {
            READY.set(true);
        }
    });
}

/// The workspace's size changed: whether it is maximized is remembered.
pub(super) fn resized(ui: Option<&std::sync::Arc<crate::ui::Ui>>, ws: &Workspace) {
    #[cfg(windows)]
    if READY.get() && !ws.window().is_minimized() && let Some(ui) = ui {
        // Asked of Windows: Slint hears of the change after this.
        let Some(now) = ws.window().with_winit_window(|w| w.is_maximized()) else { return };
        if NOTED.replace(Some(now)) != Some(now) {
            ui.native_set_pref(MAXIMIZED, if now { "true" } else { "false" });
        }
    }
    #[cfg(not(windows))]
    let _ = (ui, ws);
}

#[cfg(windows)]
const MAXIMIZED: &str = "window_maximized";
#[cfg(windows)]
thread_local! {
    /// The window was put in place: what it does from now on is the operator's.
    static READY: Cell<bool> = const { Cell::new(false) };
    static NOTED: Cell<Option<bool>> = const { Cell::new(None) };
}

#[cfg(windows)]
fn handle(w: &winit::window::Window) -> Option<windows::Win32::Foundation::HWND> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(h) = w.window_handle().ok()?.as_raw() else { return None };
    Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _))
}

/// Moves and shrinks the window until all of it is on its display, beside the taskbar.
#[cfg(windows)]
fn keep_clear(w: &winit::window::Window) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let Some(h) = handle(w) else { return };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut at = RECT::default();
    // SAFETY: a live window of this process, and structures of the right size.
    unsafe {
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() || GetWindowRect(h, &mut at).is_err() {
            return;
        }
        let r = |r: RECT| (r.left, r.top, r.right - r.left, r.bottom - r.top);
        let to = fit(r(info.rcWork), r(at));
        if to != r(at) {
            let _ = SetWindowPos(h, None, to.0, to.1, to.2, to.3, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// The place a maximized window goes back to, kept clear of the taskbar the same way.
#[cfg(windows)]
fn keep_restored_clear(w: &winit::window::Window) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, SetWindowPlacement, WINDOWPLACEMENT};
    let Some(h) = handle(w) else { return };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut first = info;
    let mut place = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: a live window of this process, and structures of the right size.
    unsafe {
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool()
            || !GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut first).as_bool()
            || GetWindowPlacement(h, &mut place).is_err()
        {
            return;
        }
        // Windows counts this place from the corner of the main display's free area.
        let (dx, dy) = (first.rcWork.left - first.rcMonitor.left, first.rcWork.top - first.rcMonitor.top);
        let (work, at) = (info.rcWork, place.rcNormalPosition);
        let area = (work.left - dx, work.top - dy, work.right - work.left, work.bottom - work.top);
        let was = (at.left, at.top, at.right - at.left, at.bottom - at.top);
        let to = fit(area, was);
        if to != was {
            place.rcNormalPosition = RECT { left: to.0, top: to.1, right: to.0 + to.2, bottom: to.1 + to.3 };
            let _ = SetWindowPlacement(h, &place);
        }
    }
}

/// The window (x, y, width, height) inside `area`: no bigger than it, and moved only as far as it has to be.
#[cfg(any(windows, test))]
fn fit(area: (i32, i32, i32, i32), win: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let (w, h) = (win.2.min(area.2), win.3.min(area.3));
    (win.0.clamp(area.0, area.0 + area.2 - w), win.1.clamp(area.1, area.1 + area.3 - h), w, h)
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn the_window_stays_clear_of_the_taskbar() {
        // 1920 x 1080 with a 48-pixel taskbar at the bottom.
        let area = (0, 0, 1920, 1032);
        assert_eq!(fit(area, (208, 208, 1376, 899)), (208, 133, 1376, 899), "up until the bottom shows");
        assert_eq!(fit(area, (100, 50, 1376, 899)), (100, 50, 1376, 899), "it fits, so it stays");
        assert_eq!(fit((0, 0, 1366, 728), (10, 10, 1376, 899)), (0, 0, 1366, 728), "a small display");
        assert_eq!(fit((-1920, 40, 1920, 1040), (-300, 0, 1376, 899)), (-1376, 40, 1376, 899), "a display to the left, taskbar at the top");
    }
}
