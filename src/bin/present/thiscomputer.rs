//! What Church Show tells the user's own sync server about this computer, so the server's admin page
//! can show it on the computer's page: the operating system (in the User-Agent) and the free space
//! on the disk that holds Church Show's data (the X-Free-Space header). Nothing here is sent to any
//! other host.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The operating system, like "macOS 27.2" or "Windows 11 24H2". None: it couldn't be read.
/// Read once per launch.
pub fn os_label() -> Option<&'static str> {
    static OS: OnceLock<Option<String>> = OnceLock::new();
    OS.get_or_init(|| read_os().map(|s| clean(&s)).filter(|s| !s.is_empty())).as_deref()
}

/// The User-Agent for every request to the server (`syncserver`):
/// `ChurchShow/<version> (<OS name> <OS version>; <arch>)`, or `ChurchShow/<version> (<OS family>; <arch>)`
/// when the system's version can't be read. The version stays first (the server reads `ChurchShow/<version>`).
pub fn user_agent() -> &'static str {
    static UA: OnceLock<String> = OnceLock::new();
    UA.get_or_init(|| format_user_agent(env!("CARGO_PKG_VERSION"), os_label(), family(), arch()))
}

fn format_user_agent(version: &str, os: Option<&str>, family: &str, arch: &str) -> String {
    format!("ChurchShow/{version} ({}; {arch})", os.unwrap_or(family))
}

/// The OS family when the version can't be read.
fn family() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        other => other,
    }
}

/// The processor type, as Apple and Microsoft name it.
fn arch() -> &'static str {
    arch_name(std::env::consts::ARCH)
}

fn arch_name(rust_arch: &str) -> &str {
    match rust_arch {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        "x86" => "x86",
        other => other,
    }
}

/// Keeps only characters that are safe inside the User-Agent's brackets.
fn clean(s: &str) -> String {
    let kept: String = s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').filter(|c| !matches!(c, '(' | ')' | ';')).collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(target_os = "macos")]
fn read_os() -> Option<String> {
    // The same value `sw_vers -productVersion` prints, without starting a program.
    let mut buf = [0u8; 64];
    let mut len = buf.len();
    let name = c"kern.osproductversion";
    let ok = unsafe { libc::sysctlbyname(name.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) } == 0;
    if !ok || len == 0 {
        return None;
    }
    let version = std::ffi::CStr::from_bytes_until_nul(&buf[..len.min(buf.len())]).ok()?.to_str().ok()?.trim();
    (!version.is_empty()).then(|| format!("macOS {version}"))
}

#[cfg(windows)]
fn read_os() -> Option<String> {
    // The registry has the real build number (GetVersionEx reports an older one to apps without a manifest entry).
    let build: u32 = win_reg("CurrentBuildNumber")?.trim().parse().ok()?;
    let release = win_reg("DisplayVersion").or_else(|| win_reg("ReleaseId"));
    Some(windows_label(build, release.as_deref()))
}

#[cfg(any(windows, test))]
fn windows_label(build: u32, release: Option<&str>) -> String {
    let name = if build >= 22000 { "Windows 11" } else { "Windows 10" };
    match release.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => format!("{name} {r}"),
        None => name.to_string(),
    }
}

/// A text value from HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion.
#[cfg(windows)]
fn win_reg(value: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let key = wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let name = wide(value);
    let mut buf = [0u16; 128];
    let mut bytes = (buf.len() * 2) as u32;
    let err = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut bytes) };
    if err != 0 {
        return None;
    }
    let chars = (bytes as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..chars]);
    Some(s.trim_end_matches('\0').to_string())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn read_os() -> Option<String> {
    None
}

// ------------------------------------------------------------------ free space

/// How long a free-space reading is used before it's read again.
const REFRESH: Duration = Duration::from_secs(5 * 60);

/// The last free-space reading and whether a new one is being read.
#[derive(Default)]
struct Cached {
    bytes: Option<u64>,
    at: Option<Instant>,
    reading: bool,
}

impl Cached {
    /// The value to send now, and whether the caller should start a new reading.
    fn take(&mut self, now: Instant) -> (Option<u64>, bool) {
        let stale = self.at.is_none_or(|t| now.saturating_duration_since(t) >= REFRESH);
        let start = stale && !self.reading;
        if start {
            self.reading = true;
        }
        (self.bytes, start)
    }

    fn store(&mut self, bytes: Option<u64>, now: Instant) {
        self.bytes = bytes;
        self.at = Some(now);
        self.reading = false;
    }
}

fn cache() -> &'static Mutex<Cached> {
    static CACHE: OnceLock<Mutex<Cached>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Free bytes on the disk that holds Church Show's data, from the last reading (at most 5 minutes old
/// once it has been read). Never reads the disk on the calling thread: when the reading is old, a new
/// one starts in the background and this returns the old value (None before the first reading).
pub fn free_space() -> Option<u64> {
    let (bytes, start) = cache().lock().unwrap_or_else(|e| e.into_inner()).take(Instant::now());
    if start {
        let spawned = std::thread::Builder::new().name("free-space".into()).spawn(|| {
            let bytes = churchshow::platform::free_space(&existing(churchshow::platform::app_dir()));
            cache().lock().unwrap_or_else(|e| e.into_inner()).store(bytes, Instant::now());
        });
        if spawned.is_err() {
            cache().lock().unwrap_or_else(|e| e.into_inner()).reading = false;
        }
    }
    bytes
}

/// Reads the free space in the background at launch, so the first sync request can already send it.
pub fn warm() {
    let _ = free_space();
}

/// The folder itself, or the nearest folder above it that exists (on first launch the data folder may
/// not be made yet).
fn existing(mut path: std::path::PathBuf) -> std::path::PathBuf {
    while !path.exists() {
        if !path.pop() {
            break;
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agent_has_version_first_then_os_and_arch() {
        assert_eq!(format_user_agent("0.81.0", Some("macOS 27.2"), "macOS", "arm64"), "ChurchShow/0.81.0 (macOS 27.2; arm64)");
        assert_eq!(format_user_agent("0.81.0", Some("Windows 11 24H2"), "Windows", "x64"), "ChurchShow/0.81.0 (Windows 11 24H2; x64)");
    }

    #[test]
    fn user_agent_falls_back_to_the_os_family() {
        assert_eq!(format_user_agent("0.81.0", None, "Windows", "x64"), "ChurchShow/0.81.0 (Windows; x64)");
        assert_eq!(format_user_agent("0.81.0", None, "macOS", "arm64"), "ChurchShow/0.81.0 (macOS; arm64)");
    }

    #[test]
    fn the_real_user_agent_starts_with_the_version_and_is_a_valid_header() {
        let ua = user_agent();
        assert!(ua.starts_with(&format!("ChurchShow/{} (", env!("CARGO_PKG_VERSION"))), "{ua}");
        assert!(ua.ends_with(')'), "{ua}");
        assert!(reqwest::header::HeaderValue::from_str(ua).is_ok(), "{ua}");
        #[cfg(target_os = "macos")]
        assert!(os_label().is_some_and(|s| s.starts_with("macOS ")), "{ua}");
    }

    #[test]
    fn arch_names() {
        assert_eq!(arch_name("aarch64"), "arm64");
        assert_eq!(arch_name("x86_64"), "x64");
        assert_eq!(arch_name("riscv64"), "riscv64");
    }

    #[test]
    fn os_text_is_cleaned_for_the_header() {
        assert_eq!(clean("macOS  27.2 (beta);\n"), "macOS 27.2 beta");
        assert_eq!(clean("Windows\u{a0}11 ✓"), "Windows11");
    }

    #[test]
    fn windows_names_follow_the_build_number() {
        assert_eq!(windows_label(26100, Some("24H2")), "Windows 11 24H2");
        assert_eq!(windows_label(22000, None), "Windows 11");
        assert_eq!(windows_label(19045, Some("22H2")), "Windows 10 22H2");
        assert_eq!(windows_label(17763, Some(" ")), "Windows 10");
    }

    #[test]
    fn free_space_is_read_at_most_every_five_minutes() {
        let t0 = Instant::now();
        let mut c = Cached::default();
        // First use: nothing yet, start a reading.
        assert_eq!(c.take(t0), (None, true));
        // While it's being read, nobody starts another.
        assert_eq!(c.take(t0 + Duration::from_secs(1)), (None, false));
        c.store(Some(148_000_000_000), t0 + Duration::from_secs(1));
        // Fresh: the stored value, no new reading.
        assert_eq!(c.take(t0 + Duration::from_secs(60)), (Some(148_000_000_000), false));
        assert_eq!(c.take(t0 + Duration::from_secs(300)), (Some(148_000_000_000), false));
        // Five minutes after the reading: the old value is sent once more while a new one is read.
        assert_eq!(c.take(t0 + Duration::from_secs(301)), (Some(148_000_000_000), true));
        assert_eq!(c.take(t0 + Duration::from_secs(302)), (Some(148_000_000_000), false));
        // A reading that fails leaves the header out.
        c.store(None, t0 + Duration::from_secs(302));
        assert_eq!(c.take(t0 + Duration::from_secs(303)), (None, false));
    }

    #[test]
    fn the_nearest_existing_folder_is_used() {
        let tmp = std::env::temp_dir();
        assert_eq!(existing(tmp.join("church-show-no-such-folder").join("deeper")), tmp);
    }
}
