//! Safe start: when Church Show closed during its first 30 seconds last time, this start leaves off what it
//! would turn on by itself (the screens, the Remote, sharing with other computers and phones) and asks before
//! turning them on. A start that runs 30 seconds, or quits normally, counts as fine.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// How long a start must run before it counts as fine.
pub const FINE_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

/// This start is a safe start.
static SAFE: AtomicBool = AtomicBool::new(false);
/// What starts by itself is still held back (until the operator turns it on or changes Settings).
static HOLDING: AtomicBool = AtomicBool::new(false);

fn marker() -> PathBuf {
    churchshow::platform::app_dir().join("starting")
}

/// Called first thing: a marker left from the last start means it ended early. Returns whether this is a safe start.
pub fn begin() -> bool {
    let safe = marker().exists();
    SAFE.store(safe, Ordering::Relaxed);
    HOLDING.store(safe, Ordering::Relaxed);
    let _ = std::fs::create_dir_all(churchshow::platform::app_dir());
    let _ = std::fs::write(marker(), b"");
    safe
}

/// This start ran long enough, or is quitting normally: the next start is a normal one.
pub fn started_fine() {
    let _ = std::fs::remove_file(marker());
}

pub fn active() -> bool {
    SAFE.load(Ordering::Relaxed)
}

/// Whether what starts by itself is still held back.
pub fn holding() -> bool {
    HOLDING.load(Ordering::Relaxed)
}

/// The operator turned things on (or changed Settings): nothing is held back any more.
pub fn resume() {
    HOLDING.store(false, Ordering::Relaxed);
}

/// What this start left off, in words ("show the screens"), from what Settings would have turned on.
pub fn skipped(screens: bool, remote: bool, sharing: bool) -> Vec<&'static str> {
    [(screens, "show the screens"), (remote, "start the Remote"), (sharing, "share with other computers and phones")]
        .into_iter()
        .filter_map(|(on, what)| on.then_some(what))
        .collect()
}

/// The question a safe start asks, or None when nothing was left off.
pub fn question(skipped: &[&str]) -> Option<String> {
    let list = match skipped {
        [] => return None,
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    Some(format!(
        "Church Show closed while starting last time.\nTo be safe, this start didn't {list}. Turn them on now, or carry on and turn them on later in Settings."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_only_what_was_left_off() {
        assert_eq!(question(&skipped(false, false, false)), None);
        assert!(question(&skipped(false, true, false)).unwrap().contains("this start didn't start the Remote."));
        assert!(question(&skipped(true, true, true)).unwrap().contains("didn't show the screens, start the Remote or share with other computers and phones."));
    }
}
