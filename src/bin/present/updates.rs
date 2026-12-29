//! App updates from the suite's sync server: check, download (resuming), verify, install.
//!
//! A release listing is trusted only if its Ed25519 signature matches the public key built
//! in here; the key's private half stays on the developer's Mac, so the server alone can't
//! hand out a changed build. The download must then match the signed size and SHA-256.
//!
//! One state (`Phase`) under one lock decides everything; the network and file work is
//! behind `Io` so the rules can be tested without either.

use crate::sync_client::{offline, APP_ID};
use crate::syncserver::SyncServer;
use base64::Engine as _;
use churchshow::library::{hash_file, hex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The update server and the public half of the key that signs its releases (`suite-sync release keygen`).
/// Both are set when the app is built (CHURCH_SHOW_UPDATE_SERVER, CHURCH_SHOW_UPDATE_KEY, see
/// tools/release-servers.sh). A build without them never checks for updates.
const UPDATE_SERVER: Option<&str> = option_env!("CHURCH_SHOW_UPDATE_SERVER");
const UPDATE_KEY: Option<&str> = option_env!("CHURCH_SHOW_UPDATE_KEY");

/// Whether this build checks for updates.
pub fn available() -> bool {
    server().is_some() && key().is_some()
}

/// Whether this copy may check without being asked.
fn automatic() -> bool {
    available() && std::env::var_os("OPENPRESENTER_NO_UPDATES").is_none()
}

fn key() -> Option<&'static str> {
    UPDATE_KEY.filter(|k| !k.is_empty())
}

/// Finds the server in use, if this is its Web Address (`Connection::at`): updates then come the same way
/// as everything else.
pub static IN_USE: std::sync::OnceLock<Box<dyn Fn(&str) -> Option<SyncServer> + Send + Sync>> = std::sync::OnceLock::new();

pub fn server() -> Option<SyncServer> {
    std::env::var("OPENPRESENTER_UPDATE_SERVER").ok().filter(|s| !s.is_empty())
        .or_else(|| UPDATE_SERVER.filter(|s| !s.is_empty()).map(str::to_string))
        .map(|address| IN_USE.get().and_then(|find| find(&address)).unwrap_or_else(|| SyncServer::for_updates(&address)))
}

const NO_UPDATES: &str = "This copy of Church Show doesn't check for updates. Get new versions from the place you downloaded it.";

pub fn platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("macos", _) => "macos-x64",
        ("windows", "aarch64") => "windows-arm64",
        ("windows", _) => "windows-x64",
        _ => "linux-x64",
    }
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// A release as the server lists it (see suite-sync API.md).
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
pub struct Release {
    pub app: String,
    pub platform: String,
    pub version: String,
    pub notes: String,
    pub sha256: String,
    pub size: u64,
    pub file_name: String,
    pub signature: String,
    pub url: String,
}

impl Release {
    pub(crate) fn signed_message(&self) -> Vec<u8> {
        let notes = hex(&Sha256::digest(self.notes.as_bytes()));
        format!("suite-sync release v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n", self.app, self.platform, self.version, self.sha256, self.size, self.file_name, notes).into_bytes()
    }

    /// Signed with our key, for this app and platform, and in the expected form.
    fn trusted(&self, key: &str) -> Result<(), String> {
        let b64 = base64::engine::general_purpose::STANDARD;
        let ok = match (b64.decode(key), b64.decode(self.signature.trim())) {
            (Ok(k), Ok(s)) => ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, k).verify(&self.signed_message(), &s).is_ok(),
            _ => false,
        };
        if !ok {
            return Err("The update couldn't be verified (its signature doesn't match), so it wasn't installed.".into());
        }
        if self.app != APP_ID || self.platform != platform() {
            return Err("The server offered an update for a different app or computer.".into());
        }
        let name_ok = !self.file_name.is_empty() && self.file_name.len() <= 120 && self.file_name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._- ()".contains(&b));
        if !name_ok || self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) || !is_version(&self.version) {
            return Err("The update's details aren't in the expected form.".into());
        }
        Ok(())
    }
}

/// Numbers with dots, optionally ending in a, b or rc (the server's rule).
pub(crate) fn is_version(v: &str) -> bool {
    let nums = v.strip_suffix("rc").or_else(|| v.strip_suffix('a')).or_else(|| v.strip_suffix('b')).unwrap_or(v);
    v.len() <= 40 && !nums.is_empty() && nums.split('.').all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Compares versions by their numbers ("0.27.10" > "0.27.9"); a, b, rc endings only break
/// ties (a < b < rc < none). Same rule as the server.
pub fn newer(a: &str, b: &str) -> std::cmp::Ordering {
    fn key(v: &str) -> (Vec<u64>, u8) {
        let nums = v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(u64::MAX)).collect();
        let rank = if v.ends_with("rc") { 2 } else if v.ends_with('b') { 1 } else if v.ends_with('a') { 0 } else { 3 };
        (nums, rank)
    }
    key(a).cmp(&key(b))
}

// ------------------------------------------------------------------ the state

/// What to do once the update is downloaded and checked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    /// Quit now and open the new version (only if nothing is on a screen by then).
    Now,
    /// Put it in when Church Show next quits (safe during a service).
    OnQuit,
}

/// What Try Again does after a problem.
#[derive(Clone, Debug, PartialEq)]
enum Retry {
    Check,
    Install(Release, When),
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available(Release),
    Downloading { release: Release, done: u64, when: When },
    Installing { release: Release, when: When },
    /// Ready (`staged`); goes in when Church Show quits.
    Waiting { release: Release, staged: PathBuf },
    /// Quitting now so the new version opens; goes back to Waiting if the quit is cancelled.
    Restarting { release: Release, staged: PathBuf },
    Failed { message: String, retry: Retry },
}

/// The kind of state, for the Update window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Installing,
    Waiting,
    Restarting,
    Failed,
}

/// Everything the Update window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub kind: Kind,
    pub version: String,
    pub notes: String,
    pub size: u64,
    pub done: u64,
    pub message: String,
    /// The check failed (not a download or install).
    pub failed_check: bool,
    /// The user asked for this (a check, or an install); automatic news stays quiet.
    pub asked: bool,
    /// Found because the server said so, not at launch: the Update button shows it, and the window stays shut.
    pub quiet: bool,
}

/// The network and file work (real, or a test stand-in).
pub trait Io: Send + Sync {
    fn latest(&self) -> Result<Option<Release>, String>;
    /// Downloads `r` (resuming), calling `progress` with bytes done; `Err(None)` = cancelled.
    fn download(&self, r: &Release, progress: &dyn Fn(u64), cancel: &AtomicBool) -> Result<PathBuf, Option<String>>;
    /// Gets a downloaded file ready to go in (Mac: the new app beside the running one).
    fn prepare(&self, file: &Path) -> Result<PathBuf, String>;
    /// Puts it in once this app has quit (reopening it if `reopen`).
    fn finish(&self, release: &Release, staged: &Path, reopen: bool) -> Result<(), String>;
}

/// What the updater needs from the app.
pub struct Hooks {
    /// Something changed for the Update window.
    pub changed: Box<dyn Fn() + Send + Sync>,
    /// Quit the app (asking to save first).
    pub quit: Box<dyn Fn() + Send + Sync>,
    /// Something is on a screen now.
    pub live: Box<dyn Fn() -> bool + Send + Sync>,
    /// The version the user chose to skip, and saving a new one.
    pub skipped: Box<dyn Fn() -> Option<String> + Send + Sync>,
    pub skip: Box<dyn Fn(&str) + Send + Sync>,
}

struct Inner {
    phase: Phase,
    asked: bool,
    quiet: bool,
}

/// Why Church Show checks for an update.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    /// The user asked: show "up to date" and problems too.
    Asked,
    /// At launch and once a day.
    Daily,
    /// The server said there may be a new version.
    Signalled,
}

pub struct Updater {
    inner: Mutex<Inner>,
    cancel: AtomicBool,
    io: Box<dyn Io>,
    hooks: Hooks,
    /// The public key releases must be signed with.
    key: Option<String>,
}

impl Updater {
    pub fn new(hooks: Hooks) -> Arc<Updater> {
        Updater::with_io(hooks, Box::new(RealIo), key().map(str::to_string))
    }

    pub fn with_io(hooks: Hooks, io: Box<dyn Io>, key: Option<String>) -> Arc<Updater> {
        Arc::new(Updater { inner: Mutex::new(Inner { phase: Phase::Idle, asked: false, quiet: false }), cancel: AtomicBool::new(false), io, hooks, key })
    }

    pub fn view(&self) -> View {
        let g = self.inner.lock().unwrap();
        let mut v = View { kind: Kind::Idle, version: String::new(), notes: String::new(), size: 0, done: 0, message: String::new(), failed_check: false, asked: g.asked, quiet: g.quiet };
        let mut rel = |r: &Release| {
            v.version = r.version.clone();
            v.size = r.size;
        };
        match &g.phase {
            Phase::Idle => {}
            Phase::Checking => v.kind = Kind::Checking,
            Phase::UpToDate => v.kind = Kind::UpToDate,
            Phase::Available(r) => {
                rel(r);
                v.kind = Kind::Available;
                v.notes = r.notes.clone();
            }
            Phase::Downloading { release, done, .. } => {
                rel(release);
                v.kind = Kind::Downloading;
                v.done = *done;
            }
            Phase::Installing { release, .. } => {
                rel(release);
                v.kind = Kind::Installing;
            }
            Phase::Waiting { release, .. } => {
                rel(release);
                v.kind = Kind::Waiting;
            }
            Phase::Restarting { release, .. } => {
                rel(release);
                v.kind = Kind::Restarting;
            }
            Phase::Failed { message, retry } => {
                if let Retry::Install(r, _) = retry {
                    rel(r);
                }
                v.kind = Kind::Failed;
                v.message = message.clone();
                v.failed_check = matches!(retry, Retry::Check);
            }
        }
        v
    }

    /// The window's state as JSON (for the old web workspace's /api/update).
    pub fn json(&self, live: bool) -> serde_json::Value {
        let v = self.view();
        let state = match v.kind {
            Kind::Idle => "idle",
            Kind::Checking => "checking",
            Kind::UpToDate => "up_to_date",
            Kind::Available => "available",
            Kind::Downloading => "downloading",
            Kind::Installing => "installing",
            Kind::Waiting => "waiting",
            Kind::Restarting => "restarting",
            Kind::Failed => "failed",
        };
        serde_json::json!({ "state": state, "version": v.version, "notes": v.notes, "size": v.size, "done": v.done, "total": v.size,
            "message": v.message, "checking": v.failed_check, "manual": v.asked, "quiet": v.quiet, "current": current_version(), "live": live })
    }

    fn set(&self, phase: Phase) {
        self.inner.lock().unwrap().phase = phase;
        (self.hooks.changed)();
    }

    /// Asks the server for a newer version. `asked`: the user asked (show "up to date" and
    /// problems); automatic checks only ever add news.
    pub fn check(self: &Arc<Self>, asked: bool) {
        self.look(if asked { Why::Asked } else { Why::Daily });
    }

    /// The server said there may be a new version. What's found shows quietly.
    pub fn check_signalled(self: &Arc<Self>) {
        if automatic() {
            self.look(Why::Signalled);
        }
    }

    fn look(self: &Arc<Self>, why: Why) {
        let asked = why == Why::Asked;
        // An automatic check leaves an offer, or the answer to the user's own check, where it is. Only a version
        // newer than this one replaces it.
        let mut shown = None;
        {
            let mut g = self.inner.lock().unwrap();
            match &g.phase {
                Phase::Idle => {}
                Phase::UpToDate | Phase::Failed { retry: Retry::Check, .. } if asked => {}
                Phase::UpToDate | Phase::Failed { retry: Retry::Check, .. } => shown = Some(current_version().to_string()),
                // An offer the user hasn't acted on can be refreshed by asking.
                Phase::Available(_) if asked => {}
                Phase::Available(r) => shown = Some(r.version.clone()),
                // Something is under way or waiting: show it.
                _ => {
                    if asked {
                        g.asked = true;
                        drop(g);
                        (self.hooks.changed)();
                    }
                    return;
                }
            }
            if shown.is_none() {
                g.asked = asked;
                g.quiet = why == Why::Signalled;
                g.phase = Phase::Checking;
            }
        }
        if asked {
            (self.hooks.changed)();
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let skip = (me.hooks.skipped)();
            let next = match me.io.latest() {
                Ok(Some(r)) if newer(&r.version, current_version()).is_gt() && (asked || skip.as_deref() != Some(r.version.as_str())) => match me.key.as_deref().ok_or_else(|| NO_UPDATES.to_string()).and_then(|k| r.trusted(k)) {
                    Ok(()) => Phase::Available(r),
                    Err(e) => {
                        eprintln!("warning: update {}: {e}", r.version);
                        if asked { Phase::Failed { message: e, retry: Retry::Check } } else { Phase::Idle }
                    }
                },
                Ok(_) => {
                    if asked { Phase::UpToDate } else { Phase::Idle }
                }
                Err(e) => {
                    eprintln!("warning: update check: {e}");
                    if asked { Phase::Failed { message: e, retry: Retry::Check } } else { Phase::Idle }
                }
            };
            let mut g = me.inner.lock().unwrap();
            if !asked && shown.is_none() && g.phase == Phase::Checking && g.asked && next == Phase::Idle {
                // The user asked while this check ran, so they get a full answer.
                g.phase = Phase::Idle;
                drop(g);
                me.look(Why::Asked);
                return;
            }
            let take = match (&shown, &g.phase, &next) {
                (None, Phase::Checking, _) => true,
                // Still on offer, or put away for later, but not being installed.
                (Some(old), Phase::Available(_) | Phase::Idle | Phase::UpToDate | Phase::Failed { retry: Retry::Check, .. }, Phase::Available(new)) if newer(&new.version, old).is_gt() => {
                    g.asked = false;
                    g.quiet = why == Why::Signalled;
                    true
                }
                _ => false,
            };
            if take {
                g.phase = next;
                drop(g);
                (me.hooks.changed)();
            }
        });
    }

    /// Downloads the offered update, checks it and gets it ready, then installs it `when`.
    /// From Waiting, `Now` restarts into the update already downloaded.
    pub fn install(self: &Arc<Self>, when: When) {
        let release = {
            let mut g = self.inner.lock().unwrap();
            let release = match &g.phase {
                Phase::Available(r) | Phase::Failed { retry: Retry::Install(r, _), .. } => r.clone(),
                Phase::Waiting { .. } if when == When::Now => {
                    drop(g);
                    return self.restart_now();
                }
                _ => return,
            };
            g.asked = true;
            g.phase = Phase::Downloading { release: release.clone(), done: 0, when };
            release
        };
        self.cancel.store(false, Ordering::Relaxed);
        (self.hooks.changed)();
        let me = self.clone();
        std::thread::spawn(move || {
            let progress = |done: u64| {
                let mut g = me.inner.lock().unwrap();
                if let Phase::Downloading { done: d, .. } = &mut g.phase {
                    *d = done;
                    drop(g);
                    (me.hooks.changed)();
                }
            };
            let staged = match me.io.download(&release, &progress, &me.cancel) {
                Err(None) => return me.set(Phase::Available(release)),
                Err(Some(e)) => return me.fail(e, Retry::Install(release, when)),
                Ok(file) => {
                    me.set(Phase::Installing { release: release.clone(), when });
                    match me.io.prepare(&file) {
                        Ok(s) => s,
                        Err(e) => return me.fail(e, Retry::Install(release, when)),
                    }
                }
            };
            me.set(Phase::Waiting { release, staged });
            // Restarting now only if nothing went on a screen in the meantime.
            if when == When::Now {
                me.restart_now();
            }
        });
    }

    fn fail(&self, message: String, retry: Retry) {
        eprintln!("warning: update: {message}");
        self.set(Phase::Failed { message, retry });
    }

    /// A downloaded update: quit now so it goes in and the new version opens. Refused while
    /// something is on a screen (it stays waiting for quit).
    pub fn restart_now(&self) {
        if (self.hooks.live)() {
            return;
        }
        {
            let mut g = self.inner.lock().unwrap();
            let Phase::Waiting { release, staged } = &g.phase else { return };
            g.phase = Phase::Restarting { release: release.clone(), staged: staged.clone() };
        }
        (self.hooks.changed)();
        (self.hooks.quit)();
    }

    /// The quit was cancelled: the update keeps waiting.
    pub fn quit_cancelled(&self) {
        let mut g = self.inner.lock().unwrap();
        if let Phase::Restarting { release, staged } = &g.phase {
            g.phase = Phase::Waiting { release: release.clone(), staged: staged.clone() };
            drop(g);
            (self.hooks.changed)();
        }
    }

    /// Church Show is quitting: a ready update goes in now (one helper, whichever way it
    /// was asked for), reopening only after Restart.
    pub fn finish_on_quit(&self) {
        let (release, staged, reopen) = {
            let mut g = self.inner.lock().unwrap();
            let taken = match std::mem::replace(&mut g.phase, Phase::Idle) {
                Phase::Waiting { release, staged } => Some((release, staged, false)),
                Phase::Restarting { release, staged } => Some((release, staged, true)),
                other => {
                    g.phase = other;
                    None
                }
            };
            match taken {
                Some(t) => t,
                None => return,
            }
        };
        if let Err(e) = self.io.finish(&release, &staged, reopen) {
            eprintln!("warning: update not installed at quit: {e}");
        }
    }

    /// Stops a download (what's downloaded is kept, so starting again picks up there).
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// After a problem: check again, or install again the same way as before.
    pub fn retry(self: &Arc<Self>) {
        let retry = match &self.inner.lock().unwrap().phase {
            Phase::Failed { retry, .. } => retry.clone(),
            _ => return,
        };
        match retry {
            Retry::Check => self.check(true),
            Retry::Install(_, when) => self.install(when),
        }
    }

    /// Don't offer this version again automatically.
    pub fn skip(&self) {
        let version = match &self.inner.lock().unwrap().phase {
            Phase::Available(r) => r.version.clone(),
            _ => return,
        };
        (self.hooks.skip)(&version);
        self.dismiss();
    }

    /// Closes the window: an offer or result is put away; something ready keeps waiting.
    pub fn dismiss(&self) {
        {
            let mut g = self.inner.lock().unwrap();
            g.asked = false;
            if matches!(g.phase, Phase::Available(_) | Phase::UpToDate | Phase::Failed { .. }) {
                g.phase = Phase::Idle;
            }
        }
        (self.hooks.changed)();
    }

    /// Checks at launch (after a short wait) and then once a day while `enabled` says so.
    pub fn start_daily(self: &Arc<Self>, enabled: impl Fn() -> bool + Send + 'static) {
        std::thread::spawn(|| tidy(&downloads_dir()));
        if !automatic() {
            return;
        }
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(15));
            loop {
                let Some(me) = weak.upgrade() else { return };
                if enabled() && automatic() {
                    me.check(false);
                }
                drop(me);
                std::thread::sleep(Duration::from_secs(24 * 3600));
            }
        });
    }
}

// ------------------------------------------------------------------ the real network and files

/// Where downloaded updates are kept.
fn downloads_dir() -> PathBuf {
    churchshow::platform::app_dir().join("Updates")
}

/// Deletes old downloaded updates: the two newest versions stay (one may be waiting to go in), with a started download
/// of theirs. Only files named the way `download` names them ("0.89.2-Church-Show-…") are touched.
fn tidy(dir: &Path) {
    let version = |name: &str| {
        let (v, rest) = name.split_once('-')?;
        let ours = v.split('.').count() == 3 && v.split('.').all(|n| n.parse::<u32>().is_ok()) && rest.starts_with("Church-Show-");
        ours.then(|| v.to_string())
    };
    let files: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|f| Some((version(f.file_name().to_str()?)?, f.path())))
        .collect();
    let mut versions: Vec<&String> = files.iter().map(|(v, _)| v).collect();
    versions.sort_by(|a, b| newer(b, a));
    versions.dedup();
    for (_, path) in files.iter().filter(|(v, _)| !versions.iter().take(2).any(|k| *k == v)) {
        if let Err(e) = std::fs::remove_file(path) {
            eprintln!("warning: old update {} not deleted: {e}", path.display());
        }
    }
}

struct RealIo;

impl Io for RealIo {
    fn latest(&self) -> Result<Option<Release>, String> {
        #[derive(Deserialize)]
        struct Info {
            latest: Option<Release>,
        }
        let server = server().ok_or_else(|| NO_UPDATES.to_string())?;
        let path = format!("/v1/updates/{APP_ID}/{}?current={}", platform(), current_version());
        let res = server.update_request(reqwest::Method::GET, &path, Duration::from_secs(20))?.send().map_err(|e| offline(&e))?;
        if !res.status().is_success() {
            return Err(format!("The update server answered {}. Try again later.", res.status()));
        }
        res.json::<Info>().map(|i| i.latest).map_err(|_| "The update server's answer wasn't understood. Try again later.".into())
    }

    fn download(&self, r: &Release, progress: &dyn Fn(u64), cancel: &AtomicBool) -> Result<PathBuf, Option<String>> {
        let dir = downloads_dir();
        std::fs::create_dir_all(&dir).map_err(|e| Some(format!("Church Show couldn't make its Updates folder ({e}).")))?;
        let dest = dir.join(format!("{}-{}", r.version, r.file_name));
        if dest.exists() && hash_file(&dest).ok().as_deref() == Some(r.sha256.as_str()) {
            return Ok(dest);
        }
        let part = dir.join(format!("{}-{}.partial", r.version, r.file_name));
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        let have = if have > r.size { 0 } else { have };
        // Each wait for data gives up after a minute, so a stalled download can't hang.
        let server = server().ok_or_else(|| Some(NO_UPDATES.to_string()))?;
        let mut req = server.update_request(reqwest::Method::GET, &r.url, Duration::from_secs(60)).map_err(Some)?;
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let mut res = req.send().map_err(|e| Some(offline(&e)))?;
        let resumed = match res.status().as_u16() {
            206 => have > 0,
            200 => false,
            s => return Err(Some(format!("The update server answered {s} for the download. Try again later."))),
        };
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)
            .map_err(|e| Some(format!("Church Show couldn't save the update ({e}).")))?;
        copy_download(&mut res, &mut f, if resumed { have } else { 0 }, r.size, progress, cancel)?;
        f.sync_all().ok();
        drop(f);
        if hash_file(&part).ok().as_deref() != Some(r.sha256.as_str()) {
            let _ = std::fs::remove_file(&part);
            return Err(Some("The downloaded update didn't match what was published, so it wasn't installed. Try again.".into()));
        }
        std::fs::rename(&part, &dest).map_err(|e| Some(format!("Church Show couldn't save the update ({e}).")))?;
        tidy(&dir);
        Ok(dest)
    }

    fn prepare(&self, file: &Path) -> Result<PathBuf, String> {
        prepare(file)
    }

    fn finish(&self, release: &Release, staged: &Path, reopen: bool) -> Result<(), String> {
        // On Windows the downloaded installer itself waits on the disk, maybe for hours, until Church Show quits.
        if cfg!(windows) {
            still_as_published(staged, release)?;
        }
        finish(staged, reopen)
    }
}

/// The downloaded file is still the one that was checked. (A changed one is downloaded again next time.)
fn still_as_published(file: &Path, r: &Release) -> Result<(), String> {
    if hash_file(file).ok().as_deref() == Some(r.sha256.as_str()) {
        Ok(())
    } else {
        Err("The update changed after it was downloaded, so it wasn't installed. Church Show downloads it again next time.".into())
    }
}

/// Copies the download body, stopping at `size` bytes, on cancel, or when it ends early.
fn copy_download(src: &mut dyn Read, dst: &mut dyn Write, start: u64, size: u64, progress: &dyn Fn(u64), cancel: &AtomicBool) -> Result<(), Option<String>> {
    let mut done = start;
    let mut buf = vec![0u8; 1 << 16];
    let mut last = std::time::Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(None);
        }
        let n = src.read(&mut buf).map_err(|_| Some("The download stopped. Check the internet connection and try again; it picks up where it left off.".to_string()))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > size {
            return Err(Some("The download was bigger than the update should be, so it was stopped.".into()));
        }
        dst.write_all(&buf[..n]).map_err(|e| Some(format!("Church Show couldn't save the update ({e}).")))?;
        if last.elapsed().as_millis() > 250 {
            last = std::time::Instant::now();
            progress(done);
        }
    }
    if done != size {
        return Err(Some("The download ended early. Try again; it picks up where it left off.".into()));
    }
    progress(done);
    Ok(())
}

/// The .app this program runs from (…/Church Show.app/Contents/MacOS/present).
#[cfg(target_os = "macos")]
fn running_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// Mac: copies the new app out of the disk image next to the running one (as
/// `.Church Show.app.update`). Returns where it is.
#[cfg(target_os = "macos")]
fn prepare(dmg: &Path) -> Result<PathBuf, String> {
    use std::process::Command;
    let bundle = running_bundle().ok_or("Updates install only in the installed app (not when run from the build folder).")?;
    let folder = bundle.parent().ok_or("Church Show couldn't find its own folder.")?.to_path_buf();
    let probe = folder.join(".church-show-update-probe");
    if std::fs::write(&probe, b"").is_err() {
        return Err(format!("Church Show can't replace itself in {} (no permission). Install the update by hand, or move Church Show into your Applications folder.", folder.display()));
    }
    let _ = std::fs::remove_file(&probe);
    let mount = std::env::temp_dir().join(format!("church-show-update-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&mount);
    let ran = |c: &mut Command| c.output().map(|o| o.status.success()).unwrap_or(false);
    // hdiutil is deprecated on newer macOS; its replacement is tried if it ever stops working.
    let ok = ran(Command::new("/usr/bin/hdiutil").args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"]).arg(&mount).arg(dmg))
        || ran(Command::new("/usr/sbin/diskutil").args(["image", "attach", "--mountOptions", "nobrowse", "--readOnly", "--mountPoint"]).arg(&mount).arg(dmg));
    if !ok {
        return Err("Church Show couldn't open the downloaded update. Try again.".into());
    }
    let name = bundle.file_name().map(|n| n.to_owned()).unwrap_or_default();
    let staged = folder.join(format!(".{}.update", name.to_string_lossy()));
    let _ = std::fs::remove_dir_all(&staged);
    let copied = Command::new("/usr/bin/ditto").arg(mount.join(&name)).arg(&staged).status().map(|s| s.success()).unwrap_or(false);
    if !ran(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet"]).arg(&mount)) {
        let _ = ran(Command::new("/usr/sbin/diskutil").args(["eject"]).arg(&mount));
    }
    let _ = std::fs::remove_dir(&mount);
    if !copied || !staged.join("Contents/Info.plist").exists() {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(format!("The update didn't contain {}. It wasn't installed.", name.to_string_lossy()));
    }
    Ok(staged)
}

/// Mac: starts a small helper that waits for this app to quit and swaps in the staged app.
/// Only one helper can run (a lock folder), and a failed swap puts the old app back.
#[cfg(target_os = "macos")]
fn finish(staged: &Path, reopen: bool) -> Result<(), String> {
    use std::process::Command;
    let bundle = running_bundle().ok_or("Updates install only in the installed app (not when run from the build folder).")?;
    let script = "pid=$1; new=$2; app=$3
mkdir \"$app.updating\" 2>/dev/null || exit 0
trap 'rmdir \"$app.updating\"' EXIT
i=0; while kill -0 \"$pid\" 2>/dev/null; do sleep 0.5; i=$((i+1)); [ \"$i\" -gt 1200 ] && exit 1; done
rm -rf \"$app.old\"
if mv \"$app\" \"$app.old\"; then
  if mv \"$new\" \"$app\"; then rm -rf \"$app.old\"; [ -n \"$4\" ] || open \"$app\"; else mv \"$app.old\" \"$app\"; fi
fi";
    // Testing switch: swap without opening the new version.
    let no_reopen = !reopen || std::env::var_os("OPENPRESENTER_NO_RELAUNCH").is_some();
    use std::os::unix::process::CommandExt;
    Command::new("/bin/sh")
        // Its own process group: macOS ends an app's process group when the app quits (it
        // was opened from Finder or the Dock), and the helper must outlive the app.
        .process_group(0)
        .args(["-c", script, "church-show-update"])
        .arg(std::process::id().to_string())
        .arg(staged)
        .arg(&bundle)
        .arg(if no_reopen { "no-reopen" } else { "" })
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Church Show couldn't start the installer ({e})."))
}

/// Windows: the downloaded installer is what goes in.
#[cfg(windows)]
fn prepare(file: &Path) -> Result<PathBuf, String> {
    Ok(file.to_path_buf())
}

/// Windows: the helper script. It waits for Church Show to quit (ending it after 30
/// seconds if it hangs on the way out), runs the installer with only a progress bar, then
/// opens the new version. Each step goes in %LOCALAPPDATA%\Church Show\Logs\update.log.
#[cfg(windows)]
const WINDOWS_HELPER: &str = r#"param([int]$AppPid, [string]$Setup, [string]$Open)
$dir = Join-Path $env:LOCALAPPDATA 'Church Show\Logs'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$log = Join-Path $dir 'update.log'
function Note($m) { Add-Content -Path $log -Value ("{0:yyyy-MM-dd HH:mm:ss} {1}" -f (Get-Date), $m) }
Note "Waiting for Church Show (process $AppPid) to quit"
$p = Get-Process -Id $AppPid -ErrorAction SilentlyContinue
if ($p -and -not $p.WaitForExit(30000)) {
  Note 'Church Show was still running after 30 seconds, so the helper ended it'
  Stop-Process -Id $AppPid -Force -ErrorAction SilentlyContinue
  Start-Sleep -Seconds 2
}
Note "Installing $Setup"
try {
  if ($Setup -like '*.msi') {
    $s = Start-Process -FilePath 'msiexec.exe' -ArgumentList '/i', ('"' + $Setup + '"'), '/passive' -Wait -PassThru
  } else {
    $s = Start-Process -FilePath $Setup -ArgumentList '/passive' -Wait -PassThru
  }
  Note "The installer finished (code $($s.ExitCode))"
} catch {
  Note "The installer didn't start: $_"
  exit 1
}
if ($Open) {
  Note "Opening $Open"
  Start-Process -FilePath $Open
}
"#;

/// Windows: like the Mac, a small hidden helper (WINDOWS_HELPER) installs the update
/// once Church Show has quit.
#[cfg(windows)]
fn finish(file: &Path, reopen: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let script = file.with_file_name("install-update.ps1");
    std::fs::write(&script, WINDOWS_HELPER).map_err(|e| format!("Church Show couldn't write its installer helper ({e}). The update is saved in {}; open it to update.", file.display()))?;
    let no_reopen = !reopen || std::env::var_os("OPENPRESENTER_NO_RELAUNCH").is_some();
    let open = std::env::current_exe().ok().filter(|_| !no_reopen).map(|p| p.display().to_string()).unwrap_or_default();
    let powershell = std::env::var_os("SystemRoot")
        .map(|r| PathBuf::from(r).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("powershell.exe"));
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    // Out of any job Church Show runs in, so closing it doesn't close the helper too.
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let start = |flags: u32| {
        Command::new(&powershell)
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
            .arg(&script)
            .arg("-AppPid")
            .arg(std::process::id().to_string())
            .arg("-Setup")
            .arg(file)
            .arg("-Open")
            .arg(&open)
            .creation_flags(flags)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    // A job that doesn't allow breaking away refuses the first try.
    start(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| start(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP))
        .map(|_| ())
        .map_err(|e| format!("Church Show couldn't start the installer ({e}). The update is saved in {}; open it to update.", file.display()))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn prepare(_file: &Path) -> Result<PathBuf, String> {
    Err("Updates can't be installed automatically on this system.".into())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn finish(_file: &Path, _reopen: bool) -> Result<(), String> {
    Err("Updates can't be installed automatically on this system.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn key_pair() -> ring::signature::Ed25519KeyPair {
        let pkcs8 = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        ring::signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
    }

    fn public(pair: &ring::signature::Ed25519KeyPair) -> String {
        use ring::signature::KeyPair;
        base64::engine::general_purpose::STANDARD.encode(pair.public_key().as_ref())
    }

    fn signed(version: &str) -> (Release, String) {
        let pair = key_pair();
        (signed_by(&pair, version), public(&pair))
    }

    fn signed_by(pair: &ring::signature::Ed25519KeyPair, version: &str) -> Release {
        let mut r = Release {
            app: APP_ID.into(),
            platform: platform().into(),
            version: version.into(),
            notes: "New: things.".into(),
            sha256: "a".repeat(64),
            size: 10,
            file_name: "Church-Show-9.9.9-alpha.dmg".into(),
            signature: String::new(),
            url: "/x".into(),
        };
        r.signature = base64::engine::general_purpose::STANDARD.encode(pair.sign(&r.signed_message()).as_ref());
        r
    }

    #[test]
    fn old_downloads_are_deleted_and_the_two_newest_stay() {
        let dir = std::env::temp_dir().join(format!("church-show-tidy-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(dir.join("0.1.0-Church-Show-folder")).unwrap();
        let old = ["0.9.9-Church-Show-0.9.9-alpha-Setup.exe", "0.88.0-Church-Show-0.88.0-alpha-Setup.exe", "0.88.0-Church-Show-0.88.0-alpha-Setup.exe.partial"];
        let kept = ["0.89.10-Church-Show-0.89.10-alpha-Setup.exe", "0.89.9-Church-Show-0.89.9-alpha-Setup.exe", "0.89.10-Church-Show-0.89.10-alpha.dmg.partial", "notes.txt", "0.1.0-something-else.exe", "Church-Show-0.1.0.dmg"];
        for f in old.iter().chain(&kept) {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        tidy(&dir);
        for f in old {
            assert!(!dir.join(f).exists(), "{f} is deleted");
        }
        for f in kept.iter().chain(&["0.1.0-Church-Show-folder"]) {
            assert!(dir.join(f).exists(), "{f} stays");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_compare_like_the_server() {
        use std::cmp::Ordering::*;
        assert_eq!(newer("0.27.10", "0.27.9"), Greater);
        assert_eq!(newer("0.28.0", "0.27.1"), Greater);
        assert_eq!(newer("0.28.0", "0.28.0"), Equal);
        assert_eq!(newer("0.28.0b", "0.28.0a"), Greater);
        assert_eq!(newer("0.28.0", "0.28.0rc"), Greater);
        assert!(!is_version("0.28.0rc1") && !is_version("v1") && is_version("0.16.3.1a"));
    }

    #[test]
    fn signatures_are_checked() {
        let (r, key) = signed("9.9.9");
        assert!(r.trusted(&key).is_ok());
        let mut changed = r.clone();
        changed.notes = "Also install this helper.".into();
        assert!(changed.trusted(&key).is_err(), "changed notes");
        let mut other = r.clone();
        other.size = 11;
        assert!(other.trusted(&key).is_err(), "changed size");
        assert!(r.trusted(&signed("9.9.9").1).is_err(), "someone else's key");
        let mut path = r.clone();
        path.file_name = "../evil.dmg".into();
        assert!(path.trusted(&key).is_err(), "file name with a path");
    }

    #[test]
    fn a_changed_installer_is_noticed() {
        use sha2::Digest;
        let file = std::env::temp_dir().join(format!("cs-update-test-{}.exe", churchshow::doc::new_id()));
        std::fs::write(&file, b"installer").unwrap();
        let (mut r, _) = signed("9.9.9");
        r.sha256 = churchshow::library::hex(&sha2::Sha256::digest(b"installer"));
        assert!(still_as_published(&file, &r).is_ok());
        std::fs::write(&file, b"something else").unwrap();
        assert!(still_as_published(&file, &r).is_err());
        std::fs::remove_file(&file).unwrap();
        assert!(still_as_published(&file, &r).is_err(), "gone");
    }

    #[test]
    fn downloads_stop_at_the_size_and_on_cancel() {
        let cancel = AtomicBool::new(false);
        let mut out = Vec::new();
        assert!(copy_download(&mut &b"0123456789"[..], &mut out, 0, 10, &|_| {}, &cancel).is_ok());
        assert_eq!(out, b"0123456789");
        assert!(copy_download(&mut &b"0123456789extra"[..], &mut Vec::new(), 0, 10, &|_| {}, &cancel).is_err(), "too big");
        assert!(copy_download(&mut &b"0123"[..], &mut Vec::new(), 0, 10, &|_| {}, &cancel).is_err(), "ended early");
        assert!(copy_download(&mut &b"456789"[..], &mut Vec::new(), 4, 10, &|_| {}, &cancel).is_ok(), "resumed");
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(copy_download(&mut &b"0123456789"[..], &mut Vec::new(), 0, 10, &|_| {}, &cancel), Err(None));
    }

    /// Stand-in network and files: `finish` calls are counted.
    struct FakeIo {
        latest: Arc<Mutex<Option<Release>>>,
        finishes: Arc<AtomicUsize>,
        reopened: Arc<AtomicBool>,
    }

    impl Io for FakeIo {
        fn latest(&self) -> Result<Option<Release>, String> {
            Ok(self.latest.lock().unwrap().clone())
        }
        fn download(&self, _r: &Release, progress: &dyn Fn(u64), _c: &AtomicBool) -> Result<PathBuf, Option<String>> {
            progress(10);
            Ok("/tmp/x.dmg".into())
        }
        fn prepare(&self, _f: &Path) -> Result<PathBuf, String> {
            Ok("/tmp/staged".into())
        }
        fn finish(&self, _r: &Release, _s: &Path, reopen: bool) -> Result<(), String> {
            self.finishes.fetch_add(1, Ordering::SeqCst);
            self.reopened.store(reopen, Ordering::SeqCst);
            Ok(())
        }
    }

    struct Rig {
        up: Arc<Updater>,
        live: Arc<AtomicBool>,
        quits: Arc<AtomicUsize>,
        finishes: Arc<AtomicUsize>,
        reopened: Arc<AtomicBool>,
        latest: Arc<Mutex<Option<Release>>>,
        skipped: Arc<Mutex<Option<String>>>,
        pair: ring::signature::Ed25519KeyPair,
    }

    impl Rig {
        /// The server lists this version from now on.
        fn publish(&self, version: &str) {
            *self.latest.lock().unwrap() = Some(signed_by(&self.pair, version));
        }

        fn offers(&self, version: &str) {
            for _ in 0..200 {
                let v = self.up.view();
                if v.kind == Kind::Available && v.version == version {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("never offered {version}; now {:?}", self.up.view());
        }
    }

    /// An updater whose server offers `version` signed with the built-in key's stand-in.
    fn rig(available: bool) -> Rig {
        let (live, quits, finishes, reopened) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (latest, skipped) = (Arc::new(Mutex::new(None)), Arc::new(Mutex::new(None::<String>)));
        let (l, q, s) = (live.clone(), quits.clone(), skipped.clone());
        let pair = key_pair();
        let hooks = Hooks {
            changed: Box::new(|| {}),
            quit: Box::new(move || {
                q.fetch_add(1, Ordering::SeqCst);
            }),
            live: Box::new(move || l.load(Ordering::SeqCst)),
            skipped: Box::new(move || s.lock().unwrap().clone()),
            skip: Box::new(|_| {}),
        };
        let io = FakeIo { latest: latest.clone(), finishes: finishes.clone(), reopened: reopened.clone() };
        let up = Updater::with_io(hooks, Box::new(io), Some(public(&pair)));
        if available {
            // Skip the signature step: put the offer in place as a check would.
            let (r, _) = signed("9.9.9");
            up.inner.lock().unwrap().phase = Phase::Available(r);
        }
        Rig { up, live, quits, finishes, reopened, latest, skipped, pair }
    }

    fn wait_for(up: &Updater, kind: Kind) {
        for _ in 0..200 {
            if up.view().kind == kind {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("never reached {kind:?}; now {:?}", up.view());
    }

    #[test]
    fn install_when_i_quit_waits_then_goes_in_once_without_reopening() {
        let r = rig(true);
        r.up.install(When::OnQuit);
        wait_for(&r.up, Kind::Waiting);
        assert_eq!(r.quits.load(Ordering::SeqCst), 0, "doesn't quit by itself");
        r.up.finish_on_quit();
        r.up.finish_on_quit();
        assert_eq!(r.finishes.load(Ordering::SeqCst), 1, "one helper, however often quit is reached");
        assert!(!r.reopened.load(Ordering::SeqCst));
    }

    #[test]
    fn restart_now_after_waiting_starts_one_helper_and_reopens() {
        let r = rig(true);
        r.up.install(When::OnQuit);
        wait_for(&r.up, Kind::Waiting);
        r.up.install(When::Now); // Restart Now
        assert_eq!(r.up.view().kind, Kind::Restarting);
        assert_eq!(r.quits.load(Ordering::SeqCst), 1);
        r.up.finish_on_quit();
        r.up.finish_on_quit();
        assert_eq!(r.finishes.load(Ordering::SeqCst), 1);
        assert!(r.reopened.load(Ordering::SeqCst));
    }

    #[test]
    fn install_and_restart_waits_if_a_service_started_meanwhile() {
        let r = rig(true);
        r.live.store(true, Ordering::SeqCst);
        r.up.install(When::Now);
        wait_for(&r.up, Kind::Waiting);
        assert_eq!(r.quits.load(Ordering::SeqCst), 0, "never quits during a service");
        r.up.restart_now();
        assert_eq!(r.up.view().kind, Kind::Waiting, "Restart Now is refused while live");
    }

    #[test]
    fn a_cancelled_quit_keeps_the_update_waiting() {
        let r = rig(true);
        r.up.install(When::Now);
        wait_for(&r.up, Kind::Restarting);
        r.up.quit_cancelled();
        assert_eq!(r.up.view().kind, Kind::Waiting);
        r.up.finish_on_quit();
        assert!(!r.reopened.load(Ordering::SeqCst), "goes in at the next quit, without reopening");
    }

    #[test]
    fn a_signalled_version_is_offered_quietly_and_a_daily_one_isnt() {
        let r = rig(false);
        r.publish("9.9.8");
        r.up.look(Why::Signalled);
        r.offers("9.9.8");
        assert!(r.up.view().quiet && !r.up.view().asked);
        r.up.dismiss();
        r.up.look(Why::Daily);
        r.offers("9.9.8");
        assert!(!r.up.view().quiet);
    }

    #[test]
    fn a_newer_version_replaces_an_offer_that_wasnt_acted_on() {
        for why in [Why::Signalled, Why::Daily] {
            let r = rig(false);
            r.publish("9.9.8");
            r.up.look(Why::Daily);
            r.offers("9.9.8");
            r.publish("9.9.7");
            r.up.look(why);
            std::thread::sleep(Duration::from_millis(60));
            assert_eq!(r.up.view().version, "9.9.8", "an older version never replaces it");
            r.publish("9.9.9");
            r.up.look(why);
            r.offers("9.9.9");
            assert_eq!(r.up.view().quiet, why == Why::Signalled);
        }
    }

    #[test]
    fn a_signal_never_disturbs_an_update_being_installed() {
        let r = rig(false);
        r.publish("9.9.8");
        r.up.look(Why::Daily);
        r.offers("9.9.8");
        r.up.install(When::OnQuit);
        wait_for(&r.up, Kind::Waiting);
        r.publish("9.9.9");
        r.up.look(Why::Signalled);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!((r.up.view().kind, r.up.view().version.as_str()), (Kind::Waiting, "9.9.8"));
    }

    #[test]
    fn a_signal_respects_a_skipped_version_and_bad_signatures() {
        let r = rig(false);
        *r.skipped.lock().unwrap() = Some("9.9.8".into());
        r.publish("9.9.8");
        r.up.look(Why::Signalled);
        wait_for(&r.up, Kind::Idle);
        *r.latest.lock().unwrap() = Some(signed("9.9.9").0);
        r.up.look(Why::Signalled);
        wait_for(&r.up, Kind::Idle); // Signed by someone else.
    }

    #[test]
    fn asking_during_an_automatic_check_still_gets_an_answer() {
        let r = rig(false);
        let hold = r.latest.lock().unwrap();
        r.up.look(Why::Signalled);
        r.up.look(Why::Asked);
        drop(hold);
        wait_for(&r.up, Kind::UpToDate);
    }

    #[test]
    fn an_automatic_check_leaves_the_users_answer_up_until_theres_news() {
        let r = rig(false);
        r.up.look(Why::Asked);
        wait_for(&r.up, Kind::UpToDate);
        r.up.look(Why::Signalled);
        assert_eq!(r.up.view().kind, Kind::UpToDate);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(r.up.view().kind, Kind::UpToDate);
        r.publish("9.9.9");
        r.up.look(Why::Signalled);
        r.offers("9.9.9");
    }

    #[test]
    fn automatic_checks_never_hide_news_or_problems() {
        let r = rig(false);
        r.up.inner.lock().unwrap().phase = Phase::Failed { message: "x".into(), retry: Retry::Install(signed("9.9.9").0, When::Now) };
        r.up.check(false);
        assert_eq!(r.up.view().kind, Kind::Failed, "an install problem stays until it's seen");
        r.up.check(true);
        assert!(r.up.view().asked);
    }
}
