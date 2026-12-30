//! The service log: what happened on the screens while presenting, to copy and send to whoever is helping.
//! It's off until it's turned on in Settings, General.
//! One file a day in the logs folder ("Service log 2027-01-03.txt"), kept apart from present.log, which holds
//! more than should be passed on. Email and web addresses and PINs are left out of it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const NAME: &str = "Service log ";
/// Older ones are removed.
const KEEP: usize = 12;
/// The most that's copied: the end of the file.
const COPY: usize = 400_000;
/// A picture this late on a playing video or a fade is seen.
const LATE: Duration = Duration::from_millis(100);

static ON: AtomicBool = AtomicBool::new(false);
/// The file being written, for the last words of a crash.
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// One line of the app's own log goes in the service log too, while presenting.
pub fn note(line: &str) {
    if ON.load(Ordering::Relaxed) && !line.is_empty() {
        send(line);
    }
}

/// Written on a thread of its own, so a slow disk never holds up the show.
fn send(line: &str) {
    static OUT: OnceLock<Sender<(PathBuf, String)>> = OnceLock::new();
    let Some(path) = FILE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return };
    let out = OUT.get_or_init(|| {
        let (tx, rx) = channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            for (path, line) in rx {
                write(&path, &line);
            }
        });
        tx
    });
    let _ = out.send((path, format!("{} {}", churchshow::platform::log_time(), private(line))));
}

fn write(path: &Path, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Presenting started, with what's worth knowing about this computer and its screens.
pub fn start(about: &[String]) {
    let dir = churchshow::platform::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    tidy(&dir);
    let day = chrono::Local::now().format("%Y-%m-%d");
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.join(format!("{NAME}{day}.txt")));
    ON.store(true, Ordering::Relaxed);
    send("=== Service log started ===");
    for line in about {
        send(line);
    }
}

pub fn stop() {
    if ON.load(Ordering::Relaxed) {
        send("=== Service log stopped ===");
        ON.store(false, Ordering::Relaxed);
    }
}

/// The app ends: said at once, since the thread that writes ends with it.
pub fn quit() {
    if ON.swap(false, Ordering::Relaxed)
        && let Some(path) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
    {
        write(path, &format!("{} === Church Show quit while presenting ===", churchshow::platform::log_time()));
    }
}

/// If the app crashes while presenting, the log says where.
pub fn catch_crashes() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if ON.load(Ordering::Relaxed)
            && let Ok(path) = FILE.try_lock()
            && let Some(path) = path.as_ref()
        {
            write(path, &format!("{} CRASH: {}", churchshow::platform::log_time(), private(&info.to_string())));
        }
        usual(info);
    }));
}

/// The newest service log, as it is now (its end, if it's very long). None: there isn't one yet.
pub fn newest() -> std::io::Result<Option<String>> {
    let Some(path) = all(&churchshow::platform::logs_dir()).pop() else { return Ok(None) };
    let text = String::from_utf8_lossy(&std::fs::read(path)?).into_owned();
    Ok(Some(last_part(&text, COPY)))
}

fn last_part(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let from = (text.len() - most..text.len()).find(|&i| text.is_char_boundary(i)).unwrap_or(0);
    let from = text[from..].find('\n').map_or(from, |n| from + n + 1);
    format!("(The start is left out: the whole log is in the logs folder.)\n{}", &text[from..])
}

/// The service logs in `dir`, oldest first (their names are their days).
fn all(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(NAME) && n.ends_with(".txt")))
        .collect();
    found.sort();
    found
}

fn tidy(dir: &Path) {
    let logs = all(dir);
    for old in &logs[..logs.len().saturating_sub(KEEP)] {
        let _ = std::fs::remove_file(old);
    }
}

/// `line` without email addresses, web and network addresses, PINs and the name of the user's folder.
fn private(line: &str) -> String {
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let line = if home.len() > 3 { line.replace(&home, "~") } else { line.to_string() };
    let pin = line.contains("PIN");
    line.split(' ').map(|word| {
        let bare = word.trim_matches(|c: char| !c.is_alphanumeric());
        if word.contains("://") || is_address(bare) {
            "(address)"
        } else if bare.split_once('@').is_some_and(|(_, host)| host.contains('.')) {
            "(email)"
        } else if pin && bare.len() >= 4 && bare.chars().all(|c| c.is_ascii_digit()) {
            "(PIN)"
        } else {
            word
        }
    }).collect::<Vec<_>>().join(" ")
}

/// "192.168.1.20", "192.168.1.20:8080" or "sync.example.org:443".
fn is_address(word: &str) -> bool {
    let (host, port) = word.split_once(':').map_or((word, None), |(h, p)| (h, Some(p)));
    host.parse::<std::net::Ipv4Addr>().is_ok()
        || (host.contains('.') && port.is_some_and(|p| p.len() > 1 && p.chars().all(|c| c.is_ascii_digit())))
}

/// How the main screen's pictures came along, for a line a minute.
#[derive(Default)]
pub struct Frames {
    count: u32,
    slowest: Duration,
    late: u32,
    longest: Duration,
    last: Option<Instant>,
    /// When the line was last written.
    told: Option<Instant>,
}

impl Frames {
    /// A picture went up. `moving`: a video or a fade needs the next one soon.
    pub fn painted(&mut self, began: Instant, now: Instant, moving: bool) {
        self.count += 1;
        self.slowest = self.slowest.max(now - began);
        if let Some(gap) = self.last.map(|last| now - last)
            && gap > LATE
        {
            self.late += 1;
            self.longest = self.longest.max(gap);
        }
        self.last = moving.then_some(now);
    }

    /// Nothing moves any more (the video ended or was paused): the next picture can't be late.
    pub fn rest(&mut self) {
        self.last = None;
    }

    /// The minute's line, once a minute.
    pub fn minute(&mut self, now: Instant) -> Option<String> {
        if now - *self.told.get_or_insert(now) < Duration::from_secs(60) {
            return None;
        }
        let last = self.last;
        let f = std::mem::replace(self, Frames { told: Some(now), last, ..Default::default() });
        let late = if f.late == 0 { "none late".to_string() } else { format!("{} late, the longest wait {} ms", f.late, f.longest.as_millis()) };
        let memory = memory().map(|b| format!("; memory {} MB", b / 1_000_000)).unwrap_or_default();
        Some(format!("check: {} pictures, the slowest took {} ms, {late}{memory}", f.count, f.slowest.as_millis()))
    }
}

/// The memory this app uses, in bytes.
#[cfg(target_os = "macos")]
fn memory() -> Option<u64> {
    // SAFETY: the call fills the struct it's given, whose version it's told.
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let done = libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut info).cast());
        (done == 0).then_some(info.ri_phys_footprint)
    }
}
#[cfg(windows)]
fn memory() -> Option<u64> {
    use windows_sys::Win32::System::{ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS}, Threading::GetCurrentProcess};
    // SAFETY: the call fills the struct it's given, whose size it's told.
    unsafe {
        let mut info: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        (K32GetProcessMemoryInfo(GetCurrentProcess(), &mut info, size) != 0).then_some(info.WorkingSetSize as u64)
    }
}
#[cfg(not(any(target_os = "macos", windows)))]
fn memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_emails_and_pins_are_left_out() {
        assert_eq!(private("remote:  http://192.168.1.20:1025/        stage: http://192.168.1.20:1025/stage"), "remote:  (address)        stage: (address)");
        assert_eq!(private("can't reach sync.example.org:443 (10.0.0.4)"), "can't reach (address) (address)");
        assert_eq!(private("signed in as pat@example.org."), "signed in as (email)");
        assert_eq!(private("the PIN is 482913"), "the PIN is (PIN)");
        let usual = "3/12 Amazing Grace — slide 4/26  [Verse 1]  media: 02-Evergreen.mp4";
        assert_eq!(private(usual), usual);
        assert_eq!(private("slow: drop 492.6 ms at 10:30"), "slow: drop 492.6 ms at 10:30");
    }

    #[test]
    fn a_long_log_is_copied_from_its_end_in_whole_lines() {
        assert_eq!(last_part("one\ntwo\n", 100), "one\ntwo\n");
        let copied = last_part("first é\nsecond\nthird\n", 9);
        assert!(copied.ends_with("\nthird\n") && !copied.contains("second"), "{copied}");
    }

    #[test]
    fn only_a_wait_during_a_video_or_fade_is_late() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut f = Frames::default();
        assert_eq!(f.minute(t), None);
        f.painted(t, t + ms(5), false);
        f.painted(t + ms(5000), t + ms(5010), true);
        f.painted(t + ms(5030), t + ms(5040), true);
        f.painted(t + ms(5400), t + ms(5440), false);
        let line = f.minute(t + ms(60_000)).unwrap();
        assert!(line.starts_with("check: 4 pictures, the slowest took 40 ms, 1 late, the longest wait 400 ms"), "{line}");
        assert_eq!(f.minute(t + ms(61_000)), None);
        f.painted(t + ms(62_000), t + ms(62_010), true);
        f.rest();
        f.painted(t + ms(70_000), t + ms(70_010), true);
        let line = f.minute(t + ms(120_000)).unwrap();
        assert!(line.starts_with("check: 2 pictures, the slowest took 10 ms, none late"), "after a video ended: {line}");
    }

    #[test]
    fn the_newest_logs_are_kept() {
        let dir = std::env::temp_dir().join(format!("church-show-service-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("present.log"), "").unwrap();
        for day in 1..=KEEP + 3 {
            std::fs::write(dir.join(format!("{NAME}2027-01-{day:02}.txt")), "").unwrap();
        }
        tidy(&dir);
        let left = all(&dir);
        assert_eq!(left.len(), KEEP);
        assert!(left[0].ends_with(format!("{NAME}2027-01-04.txt")));
        assert!(dir.join("present.log").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
