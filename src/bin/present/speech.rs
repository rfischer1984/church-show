//! Listen's speech engine: whisper.cpp in a small library loaded at run time (vendor/whisper/README.md), the speech
//! models it needs (downloaded when the operator asks), and the worker that turns what Listen hears into words.
//! The sound and the words stay on this computer.

use std::ffi::{CString, c_char, c_float, c_int, c_void};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use crate::listen::RATE;

/// The speech models Listen offers. Bigger hears singing better but needs a faster computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Fast,
    Accurate,
}

impl Model {
    pub const ALL: [Model; 2] = [Model::Fast, Model::Accurate];

    pub fn key(self) -> &'static str {
        match self {
            Model::Fast => "fast",
            Model::Accurate => "accurate",
        }
    }

    pub fn from_key(k: &str) -> Model {
        if k == "accurate" { Model::Accurate } else { Model::Fast }
    }

    /// What the operator sees in Settings → Listen.
    pub fn label(self) -> &'static str {
        match self {
            Model::Fast => "Fast (148 MB)",
            Model::Accurate => "Accurate (574 MB, needs a fast computer)",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Model::Fast => "ggml-base.en.bin",
            Model::Accurate => "ggml-large-v3-turbo-q5_0.bin",
        }
    }

    fn size(self) -> u64 {
        match self {
            Model::Fast => 147_964_211,
            Model::Accurate => 574_041_195,
        }
    }

    fn sha256(self) -> &'static str {
        match self {
            Model::Fast => "a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002",
            Model::Accurate => "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        }
    }

    pub fn path(self) -> PathBuf {
        churchshow::platform::app_dir().join("Listen models").join(self.file())
    }

    /// Downloaded (and checked when it was).
    pub fn ready(self) -> bool {
        std::fs::metadata(self.path()).is_ok_and(|m| m.len() == self.size())
    }

    /// Downloads the model from the whisper.cpp project's page and checks it against the checksum Church Show
    /// knows. `progress` gets bytes so far; `cancel` stops it (Err(None)). Picks up a stopped download.
    pub fn download(self, progress: &dyn Fn(u64, u64), cancel: &AtomicBool) -> Result<PathBuf, Option<String>> {
        let dest = self.path();
        if self.ready() {
            return Ok(dest);
        }
        let dir = dest.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| Some(format!("Church Show couldn't make the folder for speech models ({e}).")))?;
        let part = dest.with_extension("partial");
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let have = if have >= self.size() { 0 } else { have };
        // The model page sends the file from a download server, so redirects are followed here (nothing private
        // is sent). Each wait for data gives up after a minute.
        let client = reqwest::blocking::Client::builder()
            .user_agent(format!("ChurchShow/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .map_err(|e| Some(format!("Church Show couldn't start a secure connection ({e}).")))?;
        let mut req = client.get(format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{}", self.file()));
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let mut res = req.send().map_err(|e| Some(crate::sync_client::offline(&e)))?;
        let resumed = match res.status().as_u16() {
            206 => have > 0,
            200 => false,
            s => return Err(Some(format!("The model download server answered {s}. Try again later."))),
        };
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .map_err(|e| Some(format!("Church Show couldn't save the speech model ({e}).")))?;
        let mut done = if resumed { have } else { 0 };
        let mut buf = vec![0u8; 1 << 16];
        let mut last = std::time::Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(None);
            }
            let n = res
                .read(&mut buf)
                .map_err(|_| Some("The download stopped. Check the internet connection and try again; it picks up where it left off.".to_string()))?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > self.size() {
                let _ = std::fs::remove_file(&part);
                return Err(Some("The download was bigger than the speech model should be, so it was stopped. Try again.".into()));
            }
            f.write_all(&buf[..n]).map_err(|e| Some(format!("Church Show couldn't save the speech model ({e}).")))?;
            if last.elapsed() > Duration::from_millis(250) {
                last = std::time::Instant::now();
                progress(done, self.size());
            }
        }
        f.sync_all().ok();
        drop(f);
        if done != self.size() {
            return Err(Some("The download ended early. Try again; it picks up where it left off.".into()));
        }
        progress(done, self.size());
        if churchshow::library::hash_file(&part).ok().as_deref() != Some(self.sha256()) {
            let _ = std::fs::remove_file(&part);
            return Err(Some("The downloaded speech model didn't match the one Church Show expects, so it wasn't kept. Try again.".into()));
        }
        std::fs::rename(&part, &dest).map_err(|e| Some(format!("Church Show couldn't save the speech model ({e}).")))?;
        Ok(dest)
    }
}

/// The engine library's calls (tools/listen-engine/cs_listen.c).
struct Api {
    open: unsafe extern "C" fn(*const c_char, c_int) -> *mut c_void,
    hear: unsafe extern "C" fn(*mut c_void, *const c_float, c_int, *const c_char, c_int, c_float, *mut c_char, c_int) -> c_int,
    close: unsafe extern "C" fn(*mut c_void),
    _lib: libloading::Library,
}

fn library_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OPENPRESENTER_LISTEN_ENGINE") {
        return Some(PathBuf::from(p));
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let names: &[&str] = if cfg!(windows) { &["cs_listen.dll"] } else { &["../Frameworks/libcs_listen.dylib", "libcs_listen.dylib"] };
    let found = names.iter().map(|n| dir.join(n)).find(|p| p.is_file());
    // A development build (cargo run) uses the copy in vendor/.
    found.or_else(|| {
        let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/whisper");
        let p = if cfg!(windows) { dev.join("windows-x64/cs_listen.dll") } else { dev.join("macos-arm64/libcs_listen.dylib") };
        p.is_file().then_some(p)
    })
}

fn api() -> Result<Api, String> {
    #[cfg(target_arch = "x86_64")]
    if !std::arch::is_x86_feature_detected!("avx2") {
        return Err("This computer's processor is too old for Listen's speech engine (it needs AVX2: Intel from 2013, AMD from 2015). Listen can still record.".into());
    }
    let path = library_path().ok_or("Listen's speech engine is missing from this copy of Church Show. Install Church Show again.")?;
    unsafe {
        let lib = libloading::Library::new(&path).map_err(|e| format!("Church Show couldn't start Listen's speech engine ({e}). Install Church Show again."))?;
        let bad = |e: libloading::Error| format!("Listen's speech engine doesn't fit this version of Church Show ({e}). Install Church Show again.");
        let version: libloading::Symbol<unsafe extern "C" fn() -> c_int> = lib.get(b"cs_listen_version\0").map_err(bad)?;
        if version() != 1 {
            return Err("Listen's speech engine doesn't fit this version of Church Show. Install Church Show again.".into());
        }
        let quiet: libloading::Symbol<unsafe extern "C" fn()> = lib.get(b"cs_listen_quiet\0").map_err(bad)?;
        quiet();
        Ok(Api {
            open: *lib.get(b"cs_listen_open\0").map_err(bad)?,
            hear: *lib.get(b"cs_listen_hear\0").map_err(bad)?,
            close: *lib.get(b"cs_listen_close\0").map_err(bad)?,
            _lib: lib,
        })
    }
}

/// A loaded model, ready to turn sound into words. Used from one thread at a time.
pub struct Engine {
    api: Api,
    ctx: *mut c_void,
}

// The engine is moved to the hearing thread once and used only there.
unsafe impl Send for Engine {}

impl Engine {
    pub fn open(model: Model) -> Result<Engine, String> {
        if !model.ready() {
            return Err("Download a speech model in Settings → Listen first.".into());
        }
        let api = api()?;
        let path = CString::new(model.path().to_string_lossy().into_owned()).map_err(|_| "The speech model's folder name can't be used.".to_string())?;
        let ctx = unsafe { (api.open)(path.as_ptr(), 1) };
        if ctx.is_null() {
            return Err("Church Show couldn't read the speech model. Download it again in Settings → Listen.".into());
        }
        Ok(Engine { api, ctx })
    }

    /// The words in `samples` (16 kHz mono). Stretches the engine scores as "nobody speaking" are left out.
    pub fn hear(&mut self, samples: &[f32]) -> Result<String, String> {
        let mut out = vec![0u8; 4096];
        let threads = std::thread::available_parallelism().map(|n| n.get().clamp(2, 8)).unwrap_or(4) as c_int;
        let n = unsafe {
            (self.api.hear)(self.ctx, samples.as_ptr(), samples.len() as c_int, std::ptr::null(), threads, 0.6, out.as_mut_ptr() as *mut c_char, out.len() as c_int)
        };
        if n < 0 {
            return Err("Listen's speech engine stopped working. Turn Listen off and on again.".into());
        }
        Ok(String::from_utf8_lossy(&out[..n as usize]).trim().to_string())
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.api.close)(self.ctx) }
    }
}

/// How much sound each look covers, and how often Listen looks at most.
pub const WINDOW_SECS: usize = 5;
pub const STEP_SECS: f32 = 0.6;

/// Turns the sound arriving on `rx` into words, on the newest `WINDOW_SECS`, as often as every `STEP_SECS`. Each look
/// waits at least twice as long as the last one took, so the engine never takes more than about half of what it
/// could from a slower computer (the show and vMix come first). Quiet stretches are skipped. It always looks at the
/// newest sound, so it never falls behind.
/// Ends when the sender goes away or `heard` returns false.
pub fn hear_loop(mut engine: Engine, rx: Receiver<Vec<i16>>, mut heard: impl FnMut(Result<String, String>) -> bool) {
    let window = WINDOW_SECS * RATE as usize;
    let mut step = (STEP_SECS * RATE as f32) as usize;
    let mut buf: Vec<f32> = Vec::with_capacity(window * 2);
    let mut fresh = 0usize;
    loop {
        match rx.recv_timeout(Duration::from_secs(1)) {
            Ok(chunk) => {
                fresh += chunk.len();
                buf.extend(chunk.iter().map(|&s| s as f32 / 32768.0));
                // Whatever else has arrived meanwhile: take it all now (this is the skipping ahead).
                while let Ok(more) = rx.try_recv() {
                    fresh += more.len();
                    buf.extend(more.iter().map(|&s| s as f32 / 32768.0));
                }
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if buf.len() > window {
            buf.drain(..buf.len() - window);
        }
        if fresh < step || buf.len() < RATE as usize {
            continue;
        }
        fresh = 0;
        let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
        if rms < 0.01 {
            continue;
        }
        let took = std::time::Instant::now();
        let words = engine.hear(&buf);
        if std::env::var_os("OPENPRESENTER_LISTEN_LOG").is_some() {
            eprintln!("listen: engine took {:.2}s", took.elapsed().as_secs_f32());
        }
        if !heard(words) {
            return;
        }
        let spent = (took.elapsed().as_secs_f32() * 2.0 * RATE as f32) as usize;
        step = spent.max((STEP_SECS * RATE as f32) as usize);
    }
}
