//! One Church Show at a time on a computer. A second start (the icon double-clicked twice) brings the open window to
//! the front, hands it any files it was given, and ends. Two copies would share the same saved files, and the second
//! would have no NDI and would say that the first one had closed unexpectedly.
//!
//! The first copy holds a lock on a file for as long as it runs, however it ends, and listens on this computer only.
//! A small file only this user can read says where, with a key.

use serde_json::{json, Value};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long a second start waits for a copy that is closing, or slow to answer.
const WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq)]
pub enum Start {
    /// No other copy is open: carry on.
    First,
    /// The open copy came to the front: this one ends.
    Handed,
    /// Another copy is open and doesn't answer.
    Stuck,
}

type Handler = Box<dyn Fn(Vec<PathBuf>) + Send>;

/// The lock is let go when the process ends.
static LOCK: OnceLock<File> = OnceLock::new();
static HANDLER: Mutex<Option<Handler>> = Mutex::new(None);
/// Asked before the window was ready.
static EARLY: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);
static CLOSING: AtomicBool = AtomicBool::new(false);

/// Called first thing, before anything is read or noted about the last run. `files` are the ones this start was given.
pub fn start(files: &[PathBuf]) -> Start {
    let dir = churchshow::platform::app_dir();
    let _ = std::fs::create_dir_all(&dir);
    let (start, lock) = start_in(&dir, files, WAIT);
    if let Some(lock) = lock {
        let _ = LOCK.set(lock);
    }
    if start == Start::First && let Err(e) = listen(&dir) {
        eprintln!("warning: a second start can't reach this one: {e}");
    }
    start
}

fn start_in(dir: &Path, files: &[PathBuf], wait: Duration) -> (Start, Option<File>) {
    let end = Instant::now() + wait;
    loop {
        // A disk that can't lock files never stops Church Show from starting.
        let Ok(f) = File::options().create(true).truncate(false).write(true).open(dir.join("open.lock")) else { return (Start::First, None) };
        match f.try_lock() {
            Ok(()) => return (Start::First, Some(f)),
            Err(std::fs::TryLockError::Error(_)) => return (Start::First, None),
            Err(std::fs::TryLockError::WouldBlock) => {}
        }
        if hand_over(dir, files).unwrap_or(false) {
            return (Start::Handed, None);
        }
        if Instant::now() >= end {
            return (Start::Stuck, None);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn access(dir: &Path) -> PathBuf {
    dir.join("open-copy.json")
}

/// Asks the open copy to come to the front. False when it is closing.
fn hand_over(dir: &Path, files: &[PathBuf]) -> anyhow::Result<bool> {
    let v: Value = serde_json::from_slice(&std::fs::read(access(dir))?)?;
    let port = u16::try_from(v["port"].as_u64().unwrap_or(0))?;
    // Windows lets only the program in front hand the front to another.
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let conn = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1))?;
    conn.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut line = serde_json::to_vec(&json!({ "key": v["key"], "files": files }))?;
    line.push(b'\n');
    (&conn).write_all(&line)?;
    let mut answer = String::new();
    BufReader::new((&conn).take(1000)).read_line(&mut answer)?;
    Ok(answer.trim() == "ok")
}

fn listen(dir: &Path) -> anyhow::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let key = crate::remote::random_hex(32);
    crate::assistant::write_private(&access(dir), &serde_json::to_vec(&json!({ "port": listener.local_addr()?.port(), "key": key }))?)?;
    std::thread::Builder::new().name("second-start".into()).spawn(move || {
        for conn in listener.incoming().flatten() {
            let _ = answer(conn, &key);
        }
    })?;
    Ok(())
}

fn answer(conn: TcpStream, key: &str) -> anyhow::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut line = String::new();
    BufReader::new((&conn).take(1 << 20)).read_line(&mut line)?;
    let v: Value = serde_json::from_str(&line)?;
    anyhow::ensure!(crate::assistant::same(v["key"].as_str().unwrap_or_default().as_bytes(), key.as_bytes()), "wrong key");
    if CLOSING.load(Ordering::Relaxed) {
        (&conn).write_all(b"closing\n")?;
        return Ok(());
    }
    let files: Vec<PathBuf> = serde_json::from_value(v["files"].clone()).unwrap_or_default();
    let handler = HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    match &*handler {
        Some(h) => h(files),
        None => EARLY.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().extend(files),
    }
    drop(handler);
    (&conn).write_all(b"ok\n")?;
    Ok(())
}

/// What a second start does here (`h` gets its files): called once the window can be shown.
pub fn on_second_start(h: Handler) {
    let mut handler = HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(files) = EARLY.lock().unwrap_or_else(|e| e.into_inner()).take() {
        h(files);
    }
    *handler = Some(h);
}

/// Church Show is quitting: a start from now on waits for the end and then opens.
pub fn closing() {
    CLOSING.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_goes_to_the_open_copy_and_a_start_after_it_ends_opens() {
        let dir = std::env::temp_dir().join(format!("churchshow-onecopy-{}", churchshow::doc::new_id()));
        std::fs::create_dir(&dir).unwrap();
        let soon = Duration::from_millis(1);
        let (start, lock) = start_in(&dir, &[], soon);
        assert_eq!(start, Start::First);
        assert_eq!(start_in(&dir, &[], soon).0, Start::Stuck, "open, and nobody answers");
        listen(&dir).unwrap();
        // Before the window is up, the files wait for it.
        assert_eq!(start_in(&dir, &["a.bcog".into()], soon).0, Start::Handed);
        let (tx, rx) = std::sync::mpsc::channel();
        on_second_start(Box::new(move |files| tx.send(files).unwrap()));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), [PathBuf::from("a.bcog")]);
        assert_eq!(start_in(&dir, &["b.finn".into()], soon).0, Start::Handed);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), [PathBuf::from("b.finn")]);
        closing();
        assert_eq!(start_in(&dir, &[], soon).0, Start::Stuck, "it is quitting, so it isn't brought back");
        drop(lock);
        assert_eq!(start_in(&dir, &[], soon).0, Start::First, "it has ended");
        CLOSING.store(false, Ordering::Relaxed);
    }
}
