//! The live session: which service (or presentation) and slide are up, and whether Church Show is presenting, noted
//! while it runs. After an unexpected close, the next start offers to pick up there. It never puts anything on the
//! screens by itself: the operator opens it and presents when ready.

use serde::{Deserialize, Serialize};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
pub struct Session {
    /// True from the first note until a clean quit: still true at the next start means Church Show didn't quit.
    pub running: bool,
    /// When this was noted (seconds since 1970).
    pub at: u64,
    pub src: String,
    pub title: String,
    pub index: usize,
    pub presenting: bool,
}

fn path() -> std::path::PathBuf {
    churchshow::platform::app_dir().join("live-session.json")
}

fn now() -> u64 {
    churchshow::platform::unix_now() as u64
}

/// The last session noted (to skip notes that change nothing) and the writer: a thread of its own, so a slow disk
/// never holds up the show. It writes only the newest note.
static LAST: Mutex<Option<Session>> = Mutex::new(None);
static WRITER: OnceLock<Mutex<Sender<Session>>> = OnceLock::new();

fn writer() -> &'static Mutex<Sender<Session>> {
    WRITER.get_or_init(|| {
        let (tx, rx) = channel::<Session>();
        let _ = std::thread::Builder::new().name("live-session".into()).spawn(move || {
            while let Ok(mut s) = rx.recv() {
                while let Ok(newer) = rx.try_recv() {
                    s = newer;
                }
                if let Ok(bytes) = serde_json::to_vec_pretty(&s) {
                    let _ = churchshow::safewrite::write(&path(), &bytes);
                }
            }
        });
        Mutex::new(tx)
    })
}

/// Notes what's live now (cheap when nothing changed).
pub fn note(src: &str, title: &str, index: usize, presenting: bool) {
    let s = Session { running: true, at: 0, src: src.to_string(), title: title.to_string(), index, presenting };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|l| Session { at: 0, ..l.clone() } == s) {
        return;
    }
    let s = Session { at: now(), ..s };
    *last = Some(s.clone());
    drop(last);
    let _ = writer().lock().unwrap_or_else(|e| e.into_inner()).send(s);
}

/// Church Show is quitting normally: nothing to offer next time. Written right away (the app is about to end).
pub fn clean_exit() {
    let s = Session { running: false, at: now(), ..LAST.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default() };
    if let Ok(bytes) = serde_json::to_vec_pretty(&s) {
        let _ = churchshow::safewrite::write(&path(), &bytes);
    }
}

/// At start: the session the last run left behind if it didn't quit normally and something was open. Read once,
/// before this run's first note replaces the file (`main` calls it first thing).
pub fn left_behind() -> Option<Session> {
    static LEFT: OnceLock<Option<Session>> = OnceLock::new();
    LEFT.get_or_init(|| {
        let s: Session = serde_json::from_slice(&std::fs::read(path()).ok()?).ok()?;
        (s.running && !s.src.is_empty()).then_some(s)
    })
    .clone()
}

/// "at 10:42 AM" (today) or "on Dec 6 at 10:42 AM".
pub fn when(at: u64) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_opt(at as i64, 0).single() else { return String::new() };
    if t.date_naive() == chrono::Local::now().date_naive() { t.format("at %-I:%M %p").to_string() } else { t.format("on %b %-d at %-I:%M %p").to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unclean_exit_with_something_open_is_offered() {
        let s = Session { running: true, at: 1, src: "op:x".into(), title: "Sunday".into(), index: 4, presenting: true };
        let back: Session = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        let offered = |s: &Session| s.running && !s.src.is_empty();
        assert!(offered(&s));
        assert!(!offered(&Session { running: false, ..s.clone() }));
        assert!(!offered(&Session { src: String::new(), ..s }));
        assert!(!when(1).is_empty());
    }
}
