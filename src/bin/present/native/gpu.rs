//! Hardware acceleration (Settings → General): the graphics card draws Church Show's window.
//! If a start with it doesn't get as far as showing the window (a driver that can't, a
//! remote-desktop session), the next start uses the processor and Settings says why.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

/// How this start draws: 0 processor (setting off), 1 graphics card, 2 processor because
/// the graphics card didn't work.
static MODE: AtomicU8 = AtomicU8::new(0);

/// Written before starting with the graphics card and taken away once the window is up.
fn marker() -> PathBuf {
    churchshow::platform::app_dir().join("gpu-starting")
}

/// Whether this start tries the graphics card.
pub(super) fn wanted() -> bool {
    if !crate::settings::Settings::load().hardware_acceleration {
        return false;
    }
    if marker().exists() {
        // The last start with the graphics card never showed its window.
        MODE.store(2, Ordering::Relaxed);
        let _ = std::fs::remove_file(marker());
        let _ = std::fs::write(failed_file(), b"");
        return false;
    }
    if failed_file().exists() {
        MODE.store(2, Ordering::Relaxed);
        return false;
    }
    let _ = std::fs::write(marker(), b"");
    true
}

fn failed_file() -> PathBuf {
    churchshow::platform::app_dir().join("gpu-failed")
}

/// The graphics card drew a frame (called on every frame; only the first does anything).
pub(super) fn started(gpu: bool) {
    if gpu && MODE.load(Ordering::Relaxed) != 1 {
        let _ = std::fs::remove_file(marker());
        MODE.store(1, Ordering::Relaxed);
    }
}

/// The graphics card couldn't show the window: the next start uses the processor.
pub(super) fn failed() {
    let _ = std::fs::remove_file(marker());
    let _ = std::fs::write(failed_file(), b"");
}

/// Turning the setting on again tries the graphics card again.
pub(super) fn retry() {
    let _ = std::fs::remove_file(failed_file());
}

/// What Settings says about this start.
pub(super) fn note() -> &'static str {
    match MODE.load(Ordering::Relaxed) {
        1 => "Using the graphics card.",
        2 => "The graphics card couldn't start on this computer, so Church Show is using the processor. Turn this off and on again to retry.",
        _ => "",
    }
}
