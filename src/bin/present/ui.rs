//! The workspace window's back end: a small HTTP server on 127.0.0.1 (random port,
//! session token) that the embedded web view talks to.
//!
//! Library listings, slide lists and thumbnails are produced here, on server
//! threads, with their own renderer. Anything that changes the show is sent to the
//! main loop as an `Ev`. Live state comes back through `publish` (long-polled by
//! the page), and the live preview through `set_preview`.

use crate::deck::{self, Slide};
use crate::Ev;
use churchshow::media::{self, MediaKind};
use churchshow::render::{Image, PxRect, Renderer};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};
use tiny_http::{Header, Method, Request, Response, Server};

const PAGE: &str = include_str!("web/workspace.html");
/// The order-file key for Church Show's own presentations folder.
mod edit_steps;
mod service_clips;
mod thumbs;
pub(crate) use thumbs::thumb_threads;
use thumbs::{ThumbRenderers, Thumbs};
pub(crate) use service_clips::listed_service_clips;

/// The themes in the Themes folder (not ones taken out of the app), for library sync.
pub(crate) fn listed_themes(library: &Path) -> Vec<PathBuf> {
    let removed = read_removed();
    std::fs::read_dir(churchshow::library::themes_dir(library))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| churchshow::doc::is_native_path(p) && !removed.contains(&path_key(p))).collect())
        .unwrap_or_default()
}

const OWN_LIB: &str = "Church Show";

type Resp = Response<std::io::Cursor<Vec<u8>>>;

/// Undo or Redo of a whole-presentation change found the file no longer as that change left (or
/// found) it: something else changed it since, and putting the old copy back would erase that.
#[cfg(feature = "native-workspace")]
#[derive(Debug)]
pub(crate) struct ChangedSince(pub String);

#[cfg(feature = "native-workspace")]
impl std::fmt::Display for ChangedSince {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "“{}” changed since", self.0)
    }
}

#[cfg(feature = "native-workspace")]
impl std::error::Error for ChangedSince {}

/// Undo or Redo of a whole-presentation change: `now` (the file as it is) becomes `to`, but only if it is still
/// exactly `expect`, what that change left or found. Otherwise nothing changes and it says so.
#[cfg(feature = "native-workspace")]
fn put_back(now: &mut churchshow::doc::Doc, to: &churchshow::doc::Doc, expect: &churchshow::doc::Doc) -> Result<(), ChangedSince> {
    if *now != *expect {
        return Err(ChangedSince(now.name.clone()));
    }
    *now = to.clone();
    Ok(())
}

fn media_files_equal(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let mut remaining = a.metadata()?.len();
    if remaining != b.metadata()?.len() { return Ok(false); }
    let (mut left, mut right) = ([0u8; 64 * 1024], [0u8; 64 * 1024]);
    while remaining > 0 {
        let n = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?; b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] { return Ok(false); }
        remaining -= n as u64;
    }
    Ok(a.read(&mut left[..1])? == 0 && b.read(&mut right[..1])? == 0)
}

fn hash_assets(v: &serde_json::Value, base: &Path, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    match v {
        serde_json::Value::Object(o) => {
            if let Some(p) = o.get("path").and_then(|v| v.as_str()).filter(|p| !p.is_empty()) {
                let path = base.join(p);
                path.hash(h);
                std::fs::metadata(&path).ok().map(|m| (m.len(), m.modified().ok())).hash(h);
            }
            for v in o.values() { hash_assets(v, base, h); }
        }
        serde_json::Value::Array(a) => for v in a { hash_assets(v, base, h); },
        _ => {}
    }
}

/// The app-wide files temporarily replaced when a .finn project is opened.
const WORKSPACE_FILES: [&str; 6] = [
    "project-workspace.json", "playlists.json", "routes.json", "bins.json",
    "settings.json", "order.json",
];
const PERSONAL_WORKSPACE: &str = "personal-workspace-before-project.json";
const PROJECT_SESSION: &str = "project-session.json";

type WorkspaceUpdate = (PathBuf, Option<Vec<u8>>);

fn read_workspace_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn replace_workspace_file(path: &Path, bytes: Option<&[u8]>) -> anyhow::Result<()> {
    match bytes {
        Some(bytes) => crate::project::write_bytes(path, bytes),
        None => crate::recovery::clear(path),
    }
}

/// Roll back only files replaced by this attempt. If rollback fails, retain the
/// staging workspace because a persisted settings file may still refer to it.
fn write_workspace_updates(updates: &[WorkspaceUpdate], cleanup_staging: &mut bool) -> anyhow::Result<()> {
    let old = updates.iter().map(|(file, _)| read_workspace_file(file))
        .collect::<std::io::Result<Vec<_>>>()?;
    for (i, (file, bytes)) in updates.iter().enumerate() {
        if let Err(e) = replace_workspace_file(file, bytes.as_deref()) {
            for ((file, _), bytes) in updates[..i].iter().zip(&old[..i]).rev() {
                if !*cleanup_staging && file.file_name().is_some_and(|name| name == PROJECT_SESSION) {
                    continue;
                }
                if let Err(err) = replace_workspace_file(file, bytes.as_deref()) {
                    *cleanup_staging = false;
                    eprintln!("Workspace rollback failed for {}: {err}", file.display());
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

type WorkspaceSnapshot = std::collections::BTreeMap<String, Option<String>>;

fn snapshot_personal_workspace(app_dir: &Path) -> anyhow::Result<()> {
    let files = WORKSPACE_FILES.into_iter().map(|name| {
        let bytes = read_workspace_file(&app_dir.join(name))?;
        Ok((name.to_string(), bytes.map(String::from_utf8).transpose()?))
    }).collect::<anyhow::Result<WorkspaceSnapshot>>()?;
    crate::project::write_json(&app_dir.join(PERSONAL_WORKSPACE), &serde_json::to_value(files)?)
}

fn personal_workspace_updates(app_dir: &Path) -> anyhow::Result<Vec<WorkspaceUpdate>> {
    use anyhow::Context;
    let missing = "Church Show could not find a verified copy of My Library from before this project opened. Sync is still paused.";
    let bytes = std::fs::read(app_dir.join(PERSONAL_WORKSPACE)).context(missing)?;
    let mut files: WorkspaceSnapshot = serde_json::from_slice(&bytes).context(missing)?;
    let mut updates = Vec::new();
    for name in WORKSPACE_FILES {
        let saved = files.remove(name).context(missing)?;
        if let Some(text) = &saved {
            let value: serde_json::Value = serde_json::from_str(text).context(missing)?;
            if name == "settings.json" {
                let mut settings: crate::settings::Settings = serde_json::from_value(value).context(missing)?;
                settings.validate().map_err(anyhow::Error::msg)?;
                anyhow::ensure!(!settings.library_dir().starts_with(app_dir.join("ProjectWorkspaces")), "{missing}");
            }
        }
        updates.push((app_dir.join(name), saved.map(String::into_bytes)));
    }
    // Keep the project marker until all personal files are back in place.
    updates.push((app_dir.join(PROJECT_SESSION), None));
    Ok(updates)
}

struct DeckEntry {
    team_service: Option<String>,
    stamp: Option<SystemTime>,
    title: String,
    items: Vec<String>,
    slides: Arc<Vec<Slide>>,
}

/// The current edit draft; journaled locally until committed to working storage.
struct EditSession {
    src: String,
    doc: churchshow::doc::DocFile,
    dirty: bool,
    base: Vec<u8>,
    journal: PathBuf,
    version: u64,
    thumbs: HashMap<(String, u32, u64, Option<usize>), Arc<Vec<u8>>>,
    /// Undo and Redo in Edit.
    steps: edit_steps::Steps,
}

#[derive(Clone, serde::Serialize, Deserialize)]
pub(super) struct PanelLayout {
    left: f64,
    right: f64,
    bottom: f64,
}

#[derive(Deserialize)]
struct PanelLayoutReq {
    mode: String,
    #[serde(flatten)]
    layout: PanelLayout,
}

/// Opens (makes active), renames, or creates (no id) a media folder; returns its id.
fn media_folder_set(id: Option<String>, name: Option<String>) -> anyhow::Result<String> {
    let _guard = BINS_LOCK.lock().unwrap();
    let mut bins = read_bins();
    let id = match id {
        Some(id) => {
            anyhow::ensure!(bins.folders.iter().any(|f| f.id == id), "Folder not found");
            if let Some(name) = name {
                let name = name.trim();
                anyhow::ensure!(!name.is_empty() && name.chars().count() <= 80, "Use a folder name between 1 and 80 characters");
                anyhow::ensure!(!bins.folders.iter().any(|f| f.id != id && f.name.eq_ignore_ascii_case(name)), "A folder with that name already exists");
                ensure_not_built_in(name)?;
                bins.folders.iter_mut().find(|f| f.id == id).unwrap().name = name.into();
            }
            bins.active = id.clone();
            id
        }
        None => bins.create(name.as_deref().unwrap_or(""))?,
    };
    write_bins(&bins)?;
    Ok(id)
}

fn layout_path() -> PathBuf {
    crate::settings::path().with_file_name("workspace-layout.json")
}

pub struct Ui {
    project: Mutex<crate::project::Session>,
    /// Linked files the open project couldn't find (for Locate…).
    unresolved: Mutex<Vec<String>>,
    /// The library on this computer (songs, and the media it keeps), opened on first use.
    library: Mutex<Option<churchshow::library::Library>>,
    /// Unsaved edits found after a crash, until the window tells the operator.
    recovery_notice: Mutex<Option<crate::recovery::Notice>>,
    layouts: Mutex<std::collections::BTreeMap<String, PanelLayout>>,
    /// Results of the last Finder drop (for the page).
    last_import: Mutex<serde_json::Value>,
    /// Output id → (version, preview) for outputs with their own slides.
    chan_previews: Mutex<HashMap<String, (u64, Arc<Image>)>>,
    bible: Mutex<Option<Arc<churchshow::bible::Bible>>>,
    lan: Arc<crate::lan::Lan>,
    settings: Arc<Mutex<crate::settings::Settings>>,
    edit: Mutex<Option<EditSession>>,
    pub url: String,
    token: String,
    state: Mutex<(u64, serde_json::Value)>,
    state_cv: Condvar,
    preview: Mutex<(u64, Option<Arc<Image>>)>,
    preview_cv: Condvar,
    thumbs: Mutex<Thumbs>,
    renderer: Mutex<Renderer>,
    thumb_renderers: Arc<ThumbRenderers>,
    proxy: crate::proxy::Proxy,
    pub updater: Arc<crate::updates::Updater>,
    pub account: Arc<crate::account::Account>,
    /// Keeps the library the same on every computer signed in to the account.
    pub sync: Arc<crate::librarysync::Syncer>,
    /// Something is on a screen now (the update window doesn't pop up, and updates wait).
    live: Arc<std::sync::atomic::AtomicBool>,
    /// Present is on, whether or not something is on a screen.
    presenting: Arc<std::sync::atomic::AtomicBool>,
}

/// Current screen content or audio protects a service from an update. Retained previews
/// and NDI sources on standby do not count after presenting stops.
fn is_live(v: &serde_json::Value) -> bool {
    let slide_up = |s: &serde_json::Value| s["shown"].as_u64().is_some() && s["cleared"].as_bool() != Some(true) && s["black"].as_bool() != Some(true);
    let countdown = v["countdown"].as_str().is_some();
    let channel_up = v["channels"].as_array().is_some_and(|channels| channels.iter().any(|c| {
        let running = v["outputs"].as_array().is_some_and(|outputs| outputs.iter().any(|o| o["id"] == c["id"] && o["running"].as_bool() == Some(true)));
        running && (slide_up(c) || c["media"].as_bool() == Some(true) || c["alert"].as_str().is_some())
    }));
    let audience = v["output"].as_bool() == Some(true)
        && (slide_up(v) || v["media"].is_object() || v["main_alert"].as_str().is_some() || countdown || channel_up);
    let stage = v["stage"].as_bool() == Some(true) && v["stage_content"].as_bool() == Some(true);
    audience || stage || v["audio"].as_str().is_some()
}

pub(crate) fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).expect("valid header")
}

// No Access-Control-Allow-Origin: only this server's own pages (and apps, which don't use CORS) read its answers,
// never a web page from somewhere else.
pub(crate) fn json<T: serde::Serialize>(v: &T) -> Resp {
    Response::from_data(serde_json::to_vec(v).unwrap_or_default())
        .with_header(header("Content-Type", "application/json"))
        .with_header(header("Cache-Control", "no-store"))
}

fn error(code: u16, msg: impl std::fmt::Display) -> Resp {
    json(&serde_json::json!({ "error": msg.to_string() })).with_status_code(code)
}

fn png(bytes: Vec<u8>, cache: bool) -> Resp {
    Response::from_data(bytes)
        .with_header(header("Content-Type", "image/png"))
        .with_header(header("Cache-Control", if cache { "max-age=600" } else { "no-store" }))
}

fn query_param(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Content fingerprint of a cue.
fn slide_rev(s: &churchshow::doc::Slide) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_vec(s).unwrap_or_default().hash(&mut h);
    h.finish()
}

/// With OPENPRESENTER_TIMING set: how long `what` took since `t`, on stderr.
pub(crate) fn took(what: &str, t: std::time::Instant) {
    if std::env::var_os("OPENPRESENTER_TIMING").is_some() {
        eprintln!("timing: {what} {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    }
}

fn file_stamp(src: &str) -> Option<SystemTime> {
    src.strip_prefix("file:").and_then(|f| std::fs::metadata(f).ok()?.modified().ok())
}

/// Whether the presentation file at `p` is there and has document id `doc`.
#[cfg(feature = "native-workspace")]
fn has_doc_id(p: &Path, doc: &str) -> bool {
    churchshow::library::deck_facts(p).is_some_and(|f| f.id == doc)
}

/// What a file is in the Media and Audio lists: "image", "video", "audio" or "pdf".
fn row_kind(p: &Path) -> Option<&'static str> {
    if churchshow::pdfpages::is_pdf(p) {
        return Some("pdf");
    }
    MediaKind::of_path(p).map(churchshow::doc::kind_name)
}

/// Church Show's own list of files added with the Import buttons.
fn bins_path() -> PathBuf {
    churchshow::platform::app_dir().join("bins.json")
}

/// Presentations taken out of the app with Remove (the files stay where they are):
/// ~/Library/Application Support/Church Show/removed.json, a list of file paths.
fn removed_file() -> PathBuf {
    churchshow::platform::app_dir().join("removed.json")
}

fn read_removed() -> Vec<String> {
    std::fs::read(removed_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(crate) fn shared_presentations() -> Vec<PathBuf> {
    let dir = crate::settings::Settings::load().library_dir();
    let mut files: Vec<_> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| churchshow::doc::is_native_path(p)).collect()).unwrap_or_default();
    let removed = read_removed();
    files.retain(|p| !removed.contains(&path_key(p)));
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    crate::routes::order::apply(OWN_LIB, &mut files);
    files
}

/// Takes a presentation out of the app (library sync: deleted on another computer).
pub(crate) fn hide_presentation(p: &Path) -> anyhow::Result<()> {
    let key = path_key(p);
    update_removed(|l| if !l.contains(&key) { l.push(key) })
}

/// Changes the removed list under one lock (Remove and Undo can overlap), written atomically.
fn update_removed<T>(f: impl FnOnce(&mut Vec<String>) -> T) -> anyhow::Result<T> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = read_removed();
    let before = list.clone();
    let out = f(&mut list);
    if list != before {
        crate::project::write_json(&removed_file(), &serde_json::to_value(&list)?)?;
    }
    Ok(out)
}

/// Replaces every string equal to a key of `map` (paths) inside `v`.
fn replace_strings(v: &mut serde_json::Value, map: &HashMap<String, String>) {
    match v {
        serde_json::Value::String(s) => { if let Some(n) = map.get(s.as_str()) { *s = n.clone(); } }
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| replace_strings(x, map)),
        serde_json::Value::Object(o) => o.values_mut().for_each(|x| replace_strings(x, map)),
        _ => {}
    }
}

/// One spelling per file, so the list matches however the path was written.
fn path_key(p: &Path) -> String {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()).display().to_string()
}


// Serialize read/modify/write operations across picker, drop and HTTP threads.
static BINS_LOCK: Mutex<()> = Mutex::new(());

#[derive(serde::Serialize, Deserialize, Clone)]
pub(crate) struct MediaFolder {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) items: Vec<PathBuf>,
}
#[derive(serde::Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct Bins {
    media: Vec<PathBuf>, // legacy imports, migrated into the Media folder
    pub(crate) audio: Vec<PathBuf>,
    pub(crate) folders: Vec<MediaFolder>,
    active: String,
    /// Each file's SHA-256 (path → hash), so library sync still knows a file that's gone.
    pub(crate) known: std::collections::BTreeMap<String, String>,
}
impl Bins {
    fn migrate(&mut self) {
        if !self.folders.iter().any(|f| f.id == "media") {
            self.folders.insert(0, MediaFolder { id: "media".into(), name: "Media".into(), items: Vec::new() });
        }
        let root = self.folders.iter_mut().find(|f| f.id == "media").unwrap();
        for p in self.media.drain(..) { if !root.items.contains(&p) { root.items.push(p); } }
        if self.active.is_empty() { self.active = "media".into(); }
    }
    fn list(&mut self, audio: bool, folder: &str) -> &mut Vec<PathBuf> {
        if audio { return &mut self.audio; }
        let index = self.folders.iter().position(|f| f.id == folder).unwrap_or(0);
        &mut self.folders[index].items
    }
    fn remove(&mut self, path: &Path, folder: Option<&str>) {
        if let Some(id) = folder {
            if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) { f.items.retain(|p| p != path); }
        } else { self.audio.retain(|p| p != path); }
    }
    /// Deletes one folder. Files it alone held move to the Library's own folder ("media"), so Backgrounds,
    /// Videos and Slide decks keep them. False when there's no such folder.
    fn delete_folder(&mut self, id: &str) -> bool {
        let Some(at) = self.folders.iter().position(|f| f.id == id && f.id != "media") else { return false };
        let gone = self.folders.remove(at);
        let kept: std::collections::HashSet<PathBuf> = self.folders.iter().flat_map(|f| f.items.iter().cloned()).collect();
        let orphans: Vec<PathBuf> = gone.items.into_iter().filter(|p| !kept.contains(p)).collect();
        if let Some(root) = self.folders.iter_mut().find(|f| f.id == "media") {
            root.items.extend(orphans);
        }
        true
    }
    fn create(&mut self, name: &str) -> anyhow::Result<String> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty() && name.chars().count() <= 80, "Use a folder name between 1 and 80 characters");
        anyhow::ensure!(!self.folders.iter().any(|f| f.name.eq_ignore_ascii_case(name)), "A folder with that name already exists");
        ensure_not_built_in(name)?;
        let id = churchshow::doc::new_id();
        self.folders.push(MediaFolder { id: id.clone(), name: name.into(), items: Vec::new() });
        self.active = id.clone();
        Ok(id)
    }
}
/// The Library's own folders: a folder of yours can't take one of their names.
pub(crate) const BUILT_IN_FOLDERS: [&str; 7] = ["Backgrounds", "Videos", "Slide decks", "Trivia", "Lyrics", "Scripture", "Media"];

fn ensure_not_built_in(name: &str) -> anyhow::Result<()> {
    match BUILT_IN_FOLDERS.iter().find(|b| b.eq_ignore_ascii_case(name)) {
        Some(b) => anyhow::bail!("The Library already has a {b} folder. Pick another name."),
        None => Ok(()),
    }
}

fn read_bins() -> Bins {
    let mut b: Bins = std::fs::read(bins_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    b.migrate();
    b
}
/// Library sync's: told when the Media or Audio lists change here.
pub(crate) static BINS_CHANGED: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

fn write_bins(b: &Bins) -> anyhow::Result<()> {
    write_bins_quiet(b)?;
    if let Some(f) = BINS_CHANGED.get() {
        f();
    }
    Ok(())
}

/// The Media and Audio lists as they are now.
pub(crate) fn bins_snapshot() -> Bins {
    let _guard = BINS_LOCK.lock().unwrap();
    read_bins()
}

/// Changes the Media and Audio lists without telling library sync (it made the change).
pub(crate) fn bins_update_quiet<R>(f: impl FnOnce(&mut Bins) -> anyhow::Result<R>) -> anyhow::Result<R> {
    let _guard = BINS_LOCK.lock().unwrap();
    let mut bins = read_bins();
    let r = f(&mut bins)?;
    write_bins_quiet(&bins)?;
    Ok(r)
}

fn write_bins_quiet(b: &Bins) -> anyhow::Result<()> {
    let p = bins_path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(b)?)?;
    Ok(())
}
fn add_local_bins(media_bins: &mut Vec<serde_json::Value>, audio_bins: &mut Vec<serde_json::Value>) -> String {
    let _guard = BINS_LOCK.lock().unwrap();
    let bins = read_bins();
    let added = |list: &[PathBuf]| -> Vec<serde_json::Value> {
        list.iter().filter_map(|p| {
            let mut item = media_item(&p.file_stem()?.to_string_lossy(), p, row_kind(p)?);
            item["local"] = true.into();
            Some(item)
        }).collect()
    };
    for folder in &bins.folders {
        let items = added(&folder.items);
        if let Some(bin) = media_bins.iter_mut().find(|b| b["id"].as_str() == Some(&folder.id)) {
            let existing = bin["items"].as_array_mut().unwrap();
            for item in items { if !existing.iter().any(|x| x["path"] == item["path"]) { existing.push(item); } }
        } else {
            media_bins.push(serde_json::json!({"id":folder.id, "name":folder.name, "local": true, "items":items}));
        }
    }
    if !bins.audio.is_empty() {
        audio_bins.push(serde_json::json!({"name":"Imported here", "local":true, "items":added(&bins.audio)}));
    }
    bins.active
}

fn media_item(name: &str, path: &Path, kind: &str) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "path": path.display().to_string(),
        "kind": kind,
        "online": media::is_online_only(path),
    })
}

#[derive(Deserialize)]
struct CmdReq {
    cmd: String,
    #[serde(default)]
    n: Option<usize>,
}
#[derive(Deserialize)]
struct OpenReq {
    src: String,
    #[serde(default)]
    slide: usize,
}
#[derive(Deserialize)]
struct MediaReq {
    path: String,
}
#[derive(Deserialize)]
struct OnReq {
    on: bool,
}
#[derive(Deserialize)]
struct PathReq {
    path: String,
}
#[derive(Deserialize)]
struct EditReq {
    cue: String,
    #[serde(default)]
    element: usize,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    look: Option<churchshow::edit::TextLook>,
    #[serde(default)]
    frame: Option<churchshow::edit::Frame>,
    #[serde(default)]
    color: Option<String>,
    /// A transition's length (seconds).
    #[serde(default)]
    seconds: Option<f32>,
    #[serde(default)]
    delta: isize,
    /// A copied box (pastebox) and the slide size it was copied from.
    #[serde(default)]
    obj: Option<serde_json::Value>,
    #[serde(default)]
    from: Option<churchshow::doc::Size>,
}

#[derive(Deserialize)]
struct PlaylistReq {
    #[serde(default)]
    playlist: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    src: String,
    #[serde(default)]
    index: usize,
    #[serde(default)]
    delta: isize,
    /// Insert/move target position (None = end).
    #[serde(default)]
    to: Option<usize>,
    /// Screens for an item (None = all).
    #[serde(default)]
    screens: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct AbbrevReq {
    abbrev: String,
}

#[derive(Deserialize)]
struct KindReq {
    kind: String,
    folder: Option<String>,
}
#[derive(Deserialize)]
struct FolderReq {
    id: Option<String>,
    name: Option<String>,
}
#[derive(Deserialize)]
struct UnimportReq {
    path: String,
    folder: Option<String>,
}

fn body<T: for<'de> Deserialize<'de>>(req: &mut Request) -> Result<T, Resp> {
    let mut s = String::new();
    std::io::Read::read_to_string(req.as_reader(), &mut s).map_err(|e| error(400, e))?;
    serde_json::from_str(&s).map_err(|e| error(400, format!("bad request: {e}")))
}

impl Ui {
    pub fn start(
        proxy: crate::proxy::Proxy,
        settings: Arc<Mutex<crate::settings::Settings>>,
        lan: Arc<crate::lan::Lan>,
    ) -> anyhow::Result<Arc<Ui>> {
        let server = Server::http(("127.0.0.1", 0)).map_err(|e| anyhow::anyhow!("can't start workspace server: {e}"))?;
        let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(0);
        let token = churchshow::edit::new_uuid().replace('-', "");
        let library = settings.lock().unwrap().library_dir();
        let (recovered, errors) = crate::recovery::restore_pending(&crate::recovery::dir(), &library, None);
        let draft = match recovered {
            Some((doc, journal)) => {
                let base = std::fs::read(&doc.path).unwrap_or_default();
                Some(EditSession { src:format!("file:{}",doc.path.display()), doc, dirty:true, base, journal, version:1, thumbs:HashMap::new(), steps:Default::default() })
            }
            None => None,
        };
        let notice = crate::recovery::Notice::new(draft.as_ref().map(|e| (e.src.clone(), e.doc.doc.name.clone())), &errors);
        let (sync_server, device_name) = {
            let s = settings.lock().unwrap();
            (s.sync_server.clone(), s.computer_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(crate::lan::computer_name))
        };
        // Every playlist gets its id (sources name lists by id) before anything is shown.
        if let Err(e) = crate::oplist::tidy_stored() {
            eprintln!("warning: playlists not tidied: {e}");
        }
        let live = Arc::new(std::sync::atomic::AtomicBool::new(false));
        // Until the first state comes, as Settings has it.
        let presenting = Arc::new(std::sync::atomic::AtomicBool::new(settings.lock().unwrap().output_at_launch));
        let account = {
            let (p, st) = (proxy.clone(), settings.clone());
            let save_server = move |server: Option<&crate::syncserver::ServerName>| {
                let mut s = st.lock().unwrap();
                s.sync_server = server.map(|s| s.saved().to_string());
                if let Err(e) = s.save() {
                    eprintln!("warning: settings not saved: {e}");
                }
            };
            let connection = crate::connection::Connection::new(churchshow::platform::app_dir().join("servers.json"), lan.servers.clone(), presenting.clone());
            // Before 0.86.0 the official builds had their sync server filled in: the one updates come from.
            crate::account::Account::new(sync_server, crate::updates::server().map(|s| s.name().clone()), device_name, connection, save_server, move || {
                let _ = p.send_event(Ev::TeamChanged);
            })
        };
        {
            let account = account.clone();
            let _ = crate::updates::IN_USE.set(Box::new(move |address| account.connection.at(address)));
        }
        {
            let proxy = proxy.clone();
            crate::teams::start(account.clone(), move || {
                let _ = proxy.send_event(Ev::TeamChanged);
            });
        }
        let sync = {
            let (p, q, routes) = (proxy.clone(), proxy.clone(), proxy.clone());
            crate::librarysync::Syncer::new(
                account.clone(),
                move || {
                    let _ = p.send_event(Ev::Update);
                },
                move || {
                    let _ = q.send_event(Ev::PersonalLibraryChanged);
                    // A lane list that came by sync can change which screens play which lanes.
                    let _ = q.send_event(Ev::RecheckLanes);
                    let _ = q.send_event(Ev::Menu("library_synced".into()));
                },
                move || {
                    let _ = routes.send_event(Ev::RecheckLanes);
                },
            )
        };
        {
            // Media and Audio list changes sync soon.
            let s = Arc::downgrade(&sync);
            let _ = BINS_CHANGED.set(Box::new(move || {
                if let Some(s) = s.upgrade() {
                    s.poke();
                }
            }));
            let s = Arc::downgrade(&sync);
            let _ = crate::servicesections::CHANGED.set(Box::new(move || {
                if let Some(s) = s.upgrade() {
                    s.poke();
                }
            }));
            let s = Arc::downgrade(&sync);
            let lanes_proxy = proxy.clone();
            let _ = crate::lanelist::CHANGED.set(Box::new(move || {
                let _ = lanes_proxy.send_event(Ev::RecheckLanes);
                if let Some(s) = s.upgrade() {
                    s.poke();
                }
            }));
            let s = Arc::downgrade(&sync);
            let _ = crate::triviastore::CHANGED.set(Box::new(move || {
                if let Some(s) = s.upgrade() {
                    s.poke();
                }
            }));
            let s = Arc::downgrade(&sync);
            let _ = crate::triviagames::CHANGED.set(Box::new(move || {
                if let Some(s) = s.upgrade() {
                    s.poke();
                }
            }));
        }
        let renderer = Renderer::new();
        let ui = Arc::new(Ui {
            project: Mutex::new(crate::project::Session::load()),
            recovery_notice: Mutex::new(notice),
            url: format!("http://127.0.0.1:{port}/?t={token}"),
            token,
            state: Mutex::new((1, serde_json::Value::Null)),
            state_cv: Condvar::new(),
            preview: Mutex::new((0, None)),
            preview_cv: Condvar::new(),
            thumbs: Mutex::new(Thumbs::default()),
            // Panel sizes for this computer: from the library (or the older layout file).
            layouts: Mutex::new(
                churchshow::library::Library::open_default().ok().and_then(|l| l.pref("panel_layouts").ok().flatten()).and_then(|v| serde_json::from_value(v).ok())
                    .or_else(|| std::fs::read(layout_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()))
                    .unwrap_or_default(),
            ),
            edit: Mutex::new(draft),
            settings: settings.clone(),
            lan,
            bible: Mutex::new(None),
            chan_previews: Mutex::new(HashMap::new()),
            unresolved: Mutex::new(Vec::new()),
            library: Mutex::new(None),
            last_import: Mutex::new(serde_json::Value::Null),
            thumb_renderers: Arc::new(ThumbRenderers::new(renderer.images.clone())),
            renderer: Mutex::new(renderer),
            updater: {
                let (p, q, l, s1, s2) = (proxy.clone(), proxy.clone(), live.clone(), settings.clone(), settings.clone());
                crate::updates::Updater::new(crate::updates::Hooks {
                    changed: Box::new(move || {
                        let _ = p.send_event(Ev::Update);
                    }),
                    quit: Box::new(move || {
                        let _ = q.send_event(Ev::Menu("quit".into()));
                    }),
                    live: Box::new(move || l.load(std::sync::atomic::Ordering::Relaxed)),
                    skipped: Box::new(move || s1.lock().unwrap().skip_update.clone()),
                    skip: Box::new(move |v| {
                        let mut s = s2.lock().unwrap();
                        s.skip_update = Some(v.to_string());
                        if let Err(e) = s.save() {
                            eprintln!("warning: settings not saved: {e}");
                        }
                    }),
                })
            },
            account,
            sync,
            proxy,
            live,
            presenting,
        });
        let u = ui.clone();
        std::thread::Builder::new().name("workspace".into()).spawn(move || {
            for req in server.incoming_requests() {
                let u = u.clone();
                std::thread::spawn(move || u.handle(req));
            }
        })?;
        Ok(ui)
    }

    /// New live state for the page (wakes long-polls).
    pub fn publish(&self, mut v: serde_json::Value) {
        let live = is_live(&v);
        self.live.store(live, std::sync::atomic::Ordering::Relaxed);
        self.presenting.store(v["output"].as_bool() == Some(true), std::sync::atomic::Ordering::Relaxed);
        v["update"] = self.updater.json(live);
        let mut st = self.state.lock().unwrap();
        if st.1 == v {
            return;
        }
        st.0 += 1;
        v["version"] = st.0.into();
        st.1 = v;
        self.state_cv.notify_all();
    }

    /// Something is on a screen now.
    pub fn live(&self) -> bool {
        self.live.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Checks at launch (after a short wait) and then once a day, if turned on.
    pub fn start_update_checks(self: &Arc<Self>) {
        let settings = self.settings.clone();
        self.updater.start_daily(move || settings.lock().unwrap().auto_update);
        self.sync.start();
        let (account, sync, updater, settings) = (self.account.clone(), self.sync.clone(), self.updater.clone(), self.settings.clone());
        crate::signal::start(crate::signal::Hooks {
            client: Box::new(move || account.staying_client()),
            library: Box::new(move || sync.poke()),
            teams: Box::new(crate::teams::check_soon),
            release: Box::new(move |server| {
                // Only the server this build gets its updates from can say there's a new one.
                let ours = crate::updates::server().is_some_and(|s| s.name() == server);
                let wanted = settings.lock().unwrap().auto_update;
                if ours && wanted {
                    updater.check_signalled();
                }
            }),
        });
    }

    /// New live preview frame (any size; scaled down here).
    pub fn set_preview(&self, frame: &Image) {
        // Sharp in the preview pane on high-resolution screens; never bigger than the frame.
        let w = frame.width.clamp(1, 1280);
        let h = (w as f32 * frame.height as f32 / frame.width.max(1) as f32).round().max(1.0) as u32;
        let mut small = Image::filled(w, h, 0xff00_0000);
        let r = PxRect::new(0.0, 0.0, w as f32, h as f32);
        small.draw_image(frame, r, r, 1.0);
        let mut p = self.preview.lock().unwrap();
        p.0 += 1;
        p.1 = Some(Arc::new(small));
        self.preview_cv.notify_all();
    }

    pub fn set_channel_preview(&self, id: &str, frame: &Image) {
        let (w, h) = (960u32, 540u32);
        // Transparent outputs keep their transparency (the page shows a checkerboard).
        let mut small = Image::new(w, h);
        let r = PxRect::new(0.0, 0.0, w as f32, h as f32);
        small.draw_image(frame, r, r, 1.0);
        let mut g = self.chan_previews.lock().unwrap();
        let v = g.get(id).map_or(1, |p| p.0 + 1);
        g.insert(id.to_string(), (v, Arc::new(small)));
    }

    /// The screen shows Main again: its own picture is dropped (the preview goes back to Main's).
    pub fn forget_channel_preview(&self, id: &str) {
        self.chan_previews.lock().unwrap().remove(id);
    }

    // ---- For the native workspace (in-process, no HTTP) ----

    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_library(&self) -> serde_json::Value {
        let mut library = self.library_json();
        let lists = crate::oplist::read();
        library["op_playlists"] = Self::library_list_rows(lists);
        library
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_deck(&self, src: &str) -> anyhow::Result<(String, Vec<String>, Arc<Vec<Slide>>)> {
        self.deck(src)
    }
    /// Load previews from the current service without using a cached lane deck.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_lane_deck(
        &self,
        list: Arc<crate::oplist::List>,
        scope: crate::team_live::LibraryScope,
        lane: &crate::oplist::Lane,
    ) -> anyhow::Result<Vec<Slide>> {
        let mut slides = deck::lane_preview_slides(list, scope, lane)?;
        if self.settings.lock().unwrap().ignore_backgrounds {
            deck::strip_backgrounds(&mut slides);
        }
        Ok(slides)
    }
    /// A slide thumbnail as PNG bytes.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_thumb(&self, src: &str, i: usize, w: u32) -> anyhow::Result<Arc<Vec<u8>>> {
        self.thumb(src, i, w)
    }
    /// A slide thumbnail drawn the way a screen shows it (its lower third, the layers it leaves out).
    /// Main, and a screen without a look of its own, get the plain thumbnail.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_screen_thumb(&self, src: &str, i: usize, w: u32, screen: &str) -> anyhow::Result<Arc<Vec<u8>>> {
        let look = self.settings.lock().unwrap().outputs.iter().find(|o| o.id == screen).map(|o| deck::look_for_deck(src, &o.look));
        let Some(look) = look.filter(|l| *l != crate::settings::ScreenLook::default()) else { return self.thumb(src, i, w) };
        let (_, _, slides) = self.deck(src)?;
        let mut slide = [slides.get(i).ok_or_else(|| anyhow::anyhow!("no slide {i}"))?.clone()];
        deck::apply_look(&mut slide, &look);
        Ok(Arc::new(self.render_thumbnail(&slide[0], w.clamp(80, 1280))?))
    }
    /// The cards now show `src`'s slides at `w`: its pictures at other sizes aren't needed.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_thumbs_keep(&self, src: &str, w: u32) {
        let w = w.clamp(80, 1280);
        self.thumbs.lock().unwrap_or_else(|e| e.into_inner()).pngs.retain(|k, _| k.0 != src || k.2 == w);
    }
    /// What to tell the operator about edits found after a crash (once).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_take_recovery(&self) -> Option<crate::recovery::Notice> {
        self.recovery_notice.lock().unwrap().take()
    }
    /// Project state: {path, name, dirty}.
    #[cfg(feature = "native-workspace")]
    /// Whether a project is open (None: it is being read or saved right now).
    pub(crate) fn native_project_open(&self) -> Option<bool> {
        self.project.try_lock().ok().map(|p| p.workspace.is_some())
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_project_status(&self) -> serde_json::Value {
        self.project_status()
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_close_project(&self) -> anyhow::Result<serde_json::Value> {
        self.project_close()
    }
    /// The Scripture window's remembered choices (kept with the project).
    #[cfg(feature = "native-workspace")]
    fn native_workspace_state(&self) -> serde_json::Value {
        std::fs::read(churchshow::platform::app_dir().join("project-workspace.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| serde_json::json!({}))
    }
    /// File → Export Bundle… (asks where). Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_export_bundle(&self) -> anyhow::Result<serde_json::Value> {
        self.project_export_bundle(self.native_workspace_state())
    }
    /// File → Import Bundle… (asks which); opens it as an unsaved project. Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_import_bundle(&self) -> anyhow::Result<serde_json::Value> {
        match self.document_dialog(None, "zip")? {
            Some(p) => self.project_open(&p, true),
            None => Ok(serde_json::json!({ "cancelled": true })),
        }
    }
    /// Save / Save As. Shows file dialogs, so it must not run on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_save_project(&self, as_new: bool) -> anyhow::Result<serde_json::Value> {
        self.project_save(None, as_new, self.native_workspace_state())
    }
    /// Open Project… (asks for the file). Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_open_project(&self) -> anyhow::Result<serde_json::Value> {
        match self.project_dialog(None)? {
            Some(p) => self.project_open(&p, false),
            None => Ok(serde_json::json!({"cancelled": true})),
        }
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_new_project(&self) -> anyhow::Result<serde_json::Value> {
        self.project_new()
    }
    /// Checks, saves and applies new settings; says whether a restart is needed.
    fn settings_save(&self, mut new: crate::settings::Settings) -> Result<(crate::settings::Settings, bool), (u16, String)> {
        new.validate().map_err(|m| (422, m.to_string()))?;
        new.save().map_err(|e| (500, e.to_string()))?;
        let old = std::mem::replace(&mut *self.settings.lock().unwrap(), new.clone());
        if old.ignore_backgrounds != new.ignore_backgrounds {
            let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
            t.decks.clear();
            t.forgot += 1;
            t.pngs.clear();
        }
        self.lan.set_enabled(new.peers_on(), new.computer_name.clone().unwrap_or_else(crate::lan::computer_name));
        self.lan.set_manual(new.manual_peers.clone());
        let _ = self.proxy.send_event(Ev::Settings);
        if old.screens_here() != new.screens_here() {
            crate::teams::check_soon();
        }
        let restart = old.remote_port != new.remote_port || old.remote_pin != new.remote_pin;
        Ok((new, restart))
    }
    /// Saves the panel sizes for "show" or "edit" (for this computer, in the library).
    fn set_layout(&self, mode: String, layout: PanelLayout) -> anyhow::Result<std::collections::BTreeMap<String, PanelLayout>> {
        let mut current = self.layouts.lock().unwrap();
        let mut next = current.clone();
        next.insert(mode, layout);
        // Kept for this computer in the library (projects don't change it).
        self.with_library(|l| l.set_pref("panel_layouts", &serde_json::to_value(&next)?))?;
        let path = layout_path();
        std::fs::create_dir_all(path.parent().unwrap())?;
        churchshow::safewrite::write(&path, &serde_json::to_vec_pretty(&next)?)?;
        *current = next.clone();
        Ok(next)
    }
    /// The saved panel sizes for "show" or "edit": (left, right, bottom).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_layout(&self, mode: &str) -> Option<(f64, f64, f64)> {
        self.layouts.lock().unwrap().get(mode).map(|l| (l.left, l.right, l.bottom))
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_set_layout(&self, mode: &str, left: f64, right: f64, bottom: f64) -> anyhow::Result<()> {
        anyhow::ensure!([left, right, bottom].iter().all(|v| v.is_finite() && (100.0..=8192.0).contains(v)), "invalid panel sizes");
        self.set_layout(mode.to_string(), PanelLayout { left, right, bottom }).map(|_| ())
    }
    /// What Settings shows beside the settings: folders, this computer, the live state
    /// (displays, phone remote), the network and NDI.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_settings_info(&self) -> serde_json::Value {
        let st = self.settings.lock().unwrap().clone();
        serde_json::json!({
            "path": crate::settings::path().display().to_string(),
            "mac_name": crate::lan::computer_name(),
            "library_dir": st.library_dir().display().to_string(),
            "store_dir": churchshow::platform::app_dir().join("Library").display().to_string(),
            "state": self.state.lock().unwrap().1.clone(),
            "network": self.lan.status(),
            "ndi": match crate::ndi::status() { Ok(p) => serde_json::json!({ "ok": true, "path": p }), Err(e) => serde_json::json!({ "ok": false, "error": e }) },
        })
    }
    /// Lyrics files (.txt) chosen by the user, added as songs: (added songs, errors).
    /// Shows a file dialog, so not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_import_songs(&self) -> (Vec<serde_json::Value>, Vec<String>) {
        let (mut added, mut errors) = (Vec::new(), Vec::new());
        for p in churchshow::platform::choose_files("Choose lyrics files (.txt) to add:", true) {
            match self.import_song(&p) {
                Ok(v) => added.push(v),
                Err(e) => errors.push(format!("{}: {e}", media::file_name(&p))),
            }
        }
        (added, errors)
    }
    /// Pictures/videos (or audio) chosen by the user, into a media folder. Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_import_media(&self, audio: bool, folder: &str) -> anyhow::Result<usize> {
        self.import(audio, folder)
    }
    /// A shared file put in your own Library (a copy, in the Library folder for its type).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_add_to_library(&self, path: &str) -> anyhow::Result<()> {
        let p = Path::new(path);
        anyhow::ensure!(p.is_file(), "That file isn't on this computer yet. Try again when it has downloaded.");
        self.import_path(p, "media").map(|_| ())
    }
    /// Takes a file off a media folder or the audio list (the file itself stays).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_unimport(&self, path: &str, folder: Option<&str>) -> anyhow::Result<()> {
        self.remove_import(Path::new(path), folder)
    }
    /// Opens (remembers) or renames a media folder (like the regular workspace).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_media_folder(&self, id: &str, name: Option<&str>) -> anyhow::Result<String> {
        media_folder_set(Some(id.to_string()), name.map(str::to_string))
    }
    /// Deletes one of your own media folders. Its files stay in the Library and in other folders.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_delete_media_folder(&self, id: &str) -> anyhow::Result<()> {
        anyhow::ensure!(id != "media", "That folder is part of the Library and can't be deleted.");
        let _guard = BINS_LOCK.lock().unwrap();
        let mut bins = read_bins();
        anyhow::ensure!(bins.delete_folder(id), "That folder isn't there any more.");
        if bins.active == id {
            bins.active = "media".into();
        }
        write_bins(&bins)
    }
    /// A new media folder; returns its id.
    #[cfg(feature = "native-workspace")]
    /// `open`: the new folder becomes the open one (New Folder); an AI assistant's leaves yours open.
    pub(crate) fn native_new_media_folder(&self, name: &str, open: bool) -> anyhow::Result<String> {
        let _guard = BINS_LOCK.lock().unwrap();
        let mut bins = read_bins();
        let was_open = bins.active.clone();
        let id = bins.create(name)?;
        if !open {
            bins.active = was_open;
        }
        write_bins(&bins)?;
        Ok(id)
    }
    /// One picture, video, PDF or audio file on this computer into the Media library (an AI assistant's
    /// Import): into `folder` (a folder id; audio goes in Audio). Returns (kind, the library's path).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_add_media_file(&self, path: &Path, folder: &str) -> anyhow::Result<(String, PathBuf)> {
        anyhow::ensure!(path.is_file(), "There's no file at {}. Check the path and try again.", path.display());
        let (kind, dest) = self.add_media_path(path, folder, true)?;
        // Draw a PDF's pages now, so showing it the first time is quick (as Import does).
        if kind == "pdf" {
            let _ = crate::deck::pdf_pages(&dest);
        }
        Ok((kind.to_string(), dest))
    }
    /// Which screens `src` goes to (None = all).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_route(&self, src: &str) -> Option<Vec<String>> {
        crate::routes::read().get(src).cloned()
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_set_route(&self, src: &str, screens: Option<Vec<String>>) -> anyhow::Result<()> {
        crate::routes::set(src, screens)?;
        let _ = self.proxy.send_event(Ev::Routes);
        Ok(())
    }
    /// A library preference (kept in the library database), e.g. how songs are shown.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pref(&self, key: &str) -> Option<String> {
        self.with_library(|l| l.pref(key)).ok().flatten().and_then(|v| v.as_str().map(str::to_string))
    }
    /// Don't remind me: Church Show opens without asking for a sync server.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_skip_server_setup(&self) {
        let mut s = self.settings.lock().unwrap();
        s.skip_server_setup = true;
        if let Err(e) = s.save() {
            eprintln!("warning: settings not saved: {e}");
        }
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_set_pref(&self, key: &str, value: &str) {
        let _ = self.with_library(|l| l.set_pref(key, &serde_json::Value::String(value.into())));
    }
    /// A reference looked up the way the regular workspace's Scripture window does:
    /// {label, abbrev, book, spans, rows: [[book, chapter, verse, text]]}.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_lookup(&self, abbrev: &str, reference: &str) -> anyhow::Result<serde_json::Value> {
        let b = self.bible(abbrev)?;
        let spans = churchshow::bible::parse_refs(&b, reference)?;
        Ok(serde_json::json!({
            "label": churchshow::bible::label_all(&b, &spans),
            "abbrev": b.abbrev,
            "book": spans[0].book,
            "spans": spans,
            "rows": churchshow::bible::verses_full(&b, &spans).into_iter().map(|(bk, c, v, t)| serde_json::json!([b.books[bk].name, c, v, t])).collect::<Vec<_>>(),
        }))
    }
    /// A Bible's books: (name, verses in each chapter).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_chapters(&self, abbrev: &str) -> anyhow::Result<Vec<(String, Vec<usize>)>> {
        Ok(self.bible(abbrev)?.books.iter().map(|b| (b.name.clone(), b.chapters.iter().map(|c| c.len()).collect())).collect())
    }
    /// Verses with these words: (hits [[book, chapter, verse, text]], total).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_search(&self, abbrev: &str, q: &str) -> anyhow::Result<(Vec<serde_json::Value>, usize)> {
        let b = self.bible(abbrev)?;
        let (hits, total) = churchshow::bible::search(&b, q, 200);
        Ok((hits.into_iter().map(|(bk, c, v, t)| serde_json::json!([b.books[bk].name, c, v, t])).collect(), total))
    }
    /// Import a Bible file (asks which). Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_import(&self) -> Result<Vec<String>, String> {
        self.bible_import().map_err(|e| e.to_string())
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_remove(&self, abbrev: &str) -> anyhow::Result<()> {
        churchshow::bible::uninstall(abbrev)?;
        *self.bible.lock().unwrap() = None;
        self.sync.poke();
        Ok(())
    }
    /// The operator starts a service section's lanes by hand (one with nothing of its own on Main).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_start_lanes(&self, list: &str, key: &str) {
        let _ = self.proxy.send_event(Ev::LaneSection { list: list.into(), key: key.into() });
    }
    /// The operator clicked a lane tile while presenting (service, section, lane id, item number).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_lane_play(&self, list: &str, key: &str, lane: &str, item: usize, slide: usize) {
        let _ = self.proxy.send_event(Ev::LanePlay { list: list.into(), key: key.into(), lane: lane.into(), item, slide });
    }
    /// Show Main or Clear on a lane's tab.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_lane_stop(&self, lane: &str, clear: bool) {
        let _ = self.proxy.send_event(Ev::LaneStop { lane: lane.into(), clear });
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_lane_clear(&self, lane: &str, media: bool) {
        let _ = self.proxy.send_event(Ev::LaneClear { lane: lane.into(), media });
    }
    /// Library sync put in or took out a Bible: the next lookup reads it again.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bibles_synced(&self) {
        *self.bible.lock().unwrap() = None;
    }
    /// Is this Bible the one built into the app (it can't be removed)?
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_builtin(&self, abbrev: &str) -> bool {
        churchshow::bible::list().iter().any(|b| b.abbrev == abbrev && b.builtin)
    }
    /// Saves a passage to the library as a presentation; returns its source.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_scripture_save(&self, spec: serde_json::Value) -> anyhow::Result<(String, String)> {
        let spec: crate::deck::ScriptureSpec = serde_json::from_value(spec)?;
        let path = self.scripture_save(&spec, "", None)?;
        Ok((format!("file:{}", path.display()), path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()))
    }
    /// The templates: [{name, path, src}].
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_templates(&self) -> Vec<serde_json::Value> {
        self.templates_json()
    }
    /// A new presentation (from a theme, or blank); returns its path.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_blank(&self, name: &str, theme: Option<&str>) -> anyhow::Result<PathBuf> {
        self.pres_blank(name, theme)
    }
    /// A new presentation from a picture or video; returns its path.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_from_media(&self, media: &str) -> anyhow::Result<PathBuf> {
        self.pres_from_media(media, "", None)
    }
    /// An editable copy of a service item for that service alone (a service
    /// clip): a presentation's slides, a Bible passage's slides, or a slide with
    /// a picture or video. Returns the clip's path; the library and the Bible never change.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_service_clip_of(&self, item_src: &str, name: &str) -> anyhow::Result<PathBuf> {
        let doc = if let Some(p) = item_src.strip_prefix("file:") {
            churchshow::doc::Doc::load(Path::new(p))?
        } else if let Some(j) = item_src.strip_prefix("scripture:") {
            crate::deck::scripture_doc(&serde_json::from_str(j)?)?
        } else if let Some(p) = item_src.strip_prefix("media:") {
            let mut d = churchshow::doc::Doc::new(name);
            self.add_media_slides(&mut d, Path::new(p))?;
            d
        } else if let Some(j) = item_src.strip_prefix("song:") {
            crate::deck::song_doc(&serde_json::from_str(j)?)?
        } else {
            anyhow::bail!("this item has no slides to edit");
        };
        let dir = churchshow::library::service_clips_dir(&self.lib_dir());
        std::fs::create_dir_all(&dir)?;
        let stem = if name.trim().is_empty() { doc.name.clone() } else { name.trim().to_string() };
        let path = churchshow::doc::free_path(&dir, &stem);
        churchshow::library::write_service_clip(&path, doc)?;
        Ok(path)
    }
    /// An item's own look (Edit Look…): a one-slide service clip, its first slide with words in the look
    /// it has now. The item uses it as its template, so its words still come from the song or presentation.
    /// `item_src` is a "song:" source or a presentation; `at` is the slide whose words show while it's edited.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_look_of(&self, item_src: &str, name: &str, at: usize) -> anyhow::Result<PathBuf> {
        let mut doc = if let Some(j) = item_src.strip_prefix("song:") {
            crate::deck::song_doc(&serde_json::from_str(j)?)?
        } else if let Some(p) = item_src.strip_prefix("file:") {
            crate::deck::doc_from_path(Path::new(p))?
        } else {
            anyhow::bail!("only songs and presentations have a look to edit");
        };
        let words = |s: &churchshow::doc::Slide| s.boxes.iter().any(|b| !b.text().trim().is_empty());
        let at = Some(at).filter(|i| doc.slides.get(*i).is_some_and(words)).or_else(|| doc.slides.iter().position(words))
            .ok_or_else(|| anyhow::anyhow!("it has no slide with words, so there's no look to set"))?;
        let mut slide = doc.slides.swap_remove(at);
        slide.group = None;
        doc.slides = vec![slide];
        doc.groups.clear();
        let dir = churchshow::library::service_clips_dir(&self.lib_dir());
        std::fs::create_dir_all(&dir)?;
        let title = if name.trim().is_empty() { doc.name.trim().to_string() } else { name.trim().to_string() };
        let path = churchshow::doc::free_path(&dir, &format!("{title} (look)"));
        churchshow::library::write_service_clip(&path, doc)?;
        Ok(path)
    }
    /// Whether a presentation is already a service clip (its own copy for one service).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_is_service_clip(&self, path: &Path) -> bool {
        path.parent() == Some(churchshow::library::service_clips_dir(&self.lib_dir()).as_path())
            || churchshow::doc::Doc::load(path).is_ok_and(|d| churchshow::library::is_service_clip(&d))
    }
    /// A new presentation from a picture or video, placed at `index` in the library list.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_from_media_at(&self, media: &str, index: usize) -> anyhow::Result<PathBuf> {
        self.pres_from_media(media, "", Some(index))
    }
    /// Media embedded in an imported presentation must outlast its temporary files.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_keep_imported_media(&self, path: &Path) -> anyhow::Result<PathBuf> {
        let root = churchshow::platform::app_dir().join("Library");
        let staged = churchshow::library::stage_media(&root, path)?;
        self.with_library(|library| library.commit_media(staged))
    }

    /// Writes a presentation whose media is already in the library.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_save_office(&self, doc: churchshow::doc::Doc) -> anyhow::Result<PathBuf> {
        self.write_new_presentation(doc)
    }

    /// One Church Show presentation (.bcog) copied into the library.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_import_path(&self, path: &str) -> Result<PathBuf, String> {
        self.pres_import(path).map_err(|e| e.to_string())
    }
    /// Export Presentation… (asks where). Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_export_presentation(&self, src: &str) -> anyhow::Result<serde_json::Value> {
        self.export_presentation(src, None)
    }
    /// The presentation files a presentation's own list shows, in order: the presentation, and the groups its slides
    /// were moved into. Just the presentation when it has no list.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_presentation_files(&self, src: &str) -> Vec<String> {
        let own = || vec![src.to_string()];
        let Some(path) = src.strip_prefix("file:").map(Path::new) else { return own() };
        let Some(list) = self.native_presentation_list(path) else { return own() };
        let mut files: Vec<String> = Vec::new();
        for e in &list.items {
            if !files.contains(&e.src) && list.edits_in_place(&e.src) {
                files.push(e.src.clone());
            }
        }
        if files.is_empty() { own() } else { files }
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_apply(&self, pres: &str, template: &str) -> anyhow::Result<usize> {
        self.template_apply(pres, template)
    }
    /// Takes a template out of the picker (its file stays); screens that use it keep it.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_hide(&self, path: &str) -> anyhow::Result<()> {
        self.template_hide(path)
    }
    /// A new template (Settings → Templates): blank, or a copy of the template at `from`. Returns its path.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_new(&self, name: &str, from: Option<&str>) -> anyhow::Result<PathBuf> {
        let path = churchshow::themes::create(&self.templates_dir(), name, from.map(Path::new))?;
        self.sync.poke();
        Ok(path)
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_rename(&self, path: &str, name: &str) -> anyhow::Result<PathBuf> {
        let path = churchshow::themes::rename(&self.templates_dir(), path, name)?;
        self.sync.poke();
        Ok(path)
    }
    /// The names of the screens whose look uses the template at `path`.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_users(&self, path: &str) -> Vec<String> {
        self.settings.lock().unwrap().template_users(path)
    }
    /// Removes a template (Settings → Templates); screens that used it go back to Same as the slides.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_remove(&self, path: &str) -> anyhow::Result<()> {
        self.template_hide(path)?;
        // Main, the lanes and the service sections that used it go back to none.
        let same = |t: &str| crate::settings::same_file(t, path);
        let mut lanes = crate::lanelist::read_all();
        if crate::lanelist::forget_template(&mut lanes, same) {
            crate::lanelist::save(&lanes)?;
        }
        if crate::oplist::update_personal(|lists| Ok(crate::oplist::forget_template(lists, same)))? {
            self.playlists_changed();
        }
        let mut st = self.settings.lock().unwrap();
        if st.forget_template(path) {
            st.save()?;
            drop(st);
            let _ = self.proxy.send_event(Ev::Settings);
        }
        Ok(())
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_template_save(&self, src: &str, cue: &str, name: &str) -> anyhow::Result<PathBuf> {
        self.template_save(src, cue, name)
    }
    /// Remove only hides a presentation from the library (the file stays); Undo brings it back.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_remove(&self, path: &str) -> anyhow::Result<()> {
        self.pres_remove(path)
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_unremove(&self, path: &str) -> anyhow::Result<()> {
        self.pres_unremove(path)
    }
    /// A playlist change, the same as the regular workspace sends (rename, delete, move, remove, screens…).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_playlist_change(&self, what: &str, req: serde_json::Value) -> anyhow::Result<()> {
        let r: PlaylistReq = serde_json::from_value(req)?;
        self.playlist_change(what, r)?;
        self.playlists_changed();
        Ok(())
    }
    /// The last published state (what's live, on which screens, …).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_state(&self) -> serde_json::Value {
        self.state.lock().unwrap().1.clone()
    }
    /// What's on Main (its source and slide), read without copying the whole state (Listen asks often).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_live_place(&self) -> (String, usize) {
        let s = &self.state.lock().unwrap().1;
        (s["src"].as_str().unwrap_or_default().to_string(), s["index"].as_u64().unwrap_or(0) as usize)
    }
    /// "Ready to present?" for what the workspace has open (docs/readiness.md).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_readiness(&self, src: &str) -> crate::readiness::Report {
        let settings = self.settings.lock().unwrap().clone();
        let state = self.native_state();
        let displays = state["screens"].as_array().map_or(0, Vec::len);
        let ndi_ok = crate::ndi::status().is_ok();
        // The Remote is running, but on "localhost": phones on the network can't reach it.
        let remote_local_only = state["remote"]["url"].as_str().is_some_and(|u| u.contains("://localhost"));
        let sync = self.account.view().signed_in.then(|| {
            let st = self.sync.status();
            crate::readiness::SyncNow {
                error: st.error,
                downloading: st.downloads.len() + crate::sharedsync::waiting(),
                last_ok: st.last_ok,
                now: chrono::Utc::now().timestamp(),
            }
        });
        let free_bytes = churchshow::platform::free_space(&churchshow::platform::app_dir());
        let rend = std::cell::RefCell::new(self.renderer.lock().unwrap_or_else(|e| e.into_inner()));
        let mut has_font = |f: &str| rend.borrow_mut().has_font(f);
        let mut words_fit = |sc: &churchshow::scene::Scene| rend.borrow_mut().words_fit(sc);
        let mut env = crate::readiness::Env {
            settings: &settings,
            displays,
            ndi_ok,
            has_font: &mut has_font,
            words_fit: &mut words_fit,
            sync,
            free_bytes,
            remote_local_only,
            sound: churchshow::platform::sound_output().ok(),
        };
        crate::readiness::check(src, &mut env)
    }
    /// The settings as the Settings window sees them (with folder paths).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_settings(&self) -> crate::settings::Settings {
        self.settings.lock().unwrap().clone()
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_settings_save(&self, new: crate::settings::Settings) -> anyhow::Result<bool> {
        self.settings_save(new).map(|(_, r)| r).map_err(|(_, m)| anyhow::anyhow!(m))
    }
    /// Themes, then presentations, as (name, path): looks a screen or verses can use.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_styles(&self) -> Vec<(String, String)> {
        let lib = self.library_json();
        let mut out = Vec::new();
        for t in lib["themes"].as_array().into_iter().flatten() {
            out.push((format!("Template: {}", t["name"].as_str().unwrap_or_default()), t["path"].as_str().unwrap_or_default().to_string()));
        }
        for l in lib["libraries"].as_array().into_iter().flatten() {
            for p in l["presentations"].as_array().into_iter().flatten() {
                out.push((p["name"].as_str().unwrap_or_default().to_string(), p["path"].as_str().unwrap_or_default().to_string()));
            }
        }
        out
    }
    /// The Bible verse choices kept with the project ("op.sc.*", as the regular workspace stores them).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_scripture_prefs(&self) -> serde_json::Value {
        self.native_workspace_state()
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_set_scripture_prefs(&self, v: &serde_json::Value) -> anyhow::Result<()> {
        crate::project::write_json(&churchshow::platform::app_dir().join("project-workspace.json"), v)
    }
    /// The event that plays a media file (None: not media).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_media_event(&self, path: &str) -> Option<Ev> {
        let path = PathBuf::from(path);
        MediaKind::of_path(&path).map(|kind| Ev::Media { path, kind })
    }
    /// Installed Bibles: [(abbrev, name)].
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bibles(&self) -> Vec<(String, String)> {
        churchshow::bible::list().into_iter().map(|b| (b.abbrev, b.name)).collect()
    }
    /// Completions for a reference being typed ("Jo" → "John").
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_suggest(&self, abbrev: &str, q: &str) -> Vec<String> {
        self.bible(abbrev).map(|b| churchshow::bible::suggest(&b, q, 8)).unwrap_or_default()
    }
    /// A reference ("John 3:16-18") as rows of (book, chapter, verse, text), true and its label; else —
    /// like the regular workspace, when it has no numbers and is 3+ letters — a word search
    /// (hits, false, ""); else the error.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_find(&self, abbrev: &str, text: &str) -> anyhow::Result<(Vec<(String, u32, u32, String)>, bool, String)> {
        let b = self.bible(abbrev)?;
        match churchshow::bible::parse_refs(&b, text) {
            Ok(spans) => {
                let rows = churchshow::bible::verses_full(&b, &spans).into_iter().map(|(bk, c, v, t)| (b.books[bk].name.clone(), c as u32, v as u32, t.to_string())).collect();
                Ok((rows, true, churchshow::bible::label_all(&b, &spans)))
            }
            Err(e) if text.chars().any(|c| c.is_ascii_digit()) || text.chars().count() < 3 => Err(e),
            Err(_) => {
                let (hits, _) = churchshow::bible::search(&b, text, 200);
                Ok((hits.into_iter().map(|(bk, c, v, t)| (b.books[bk].name.clone(), c as u32, v as u32, t.to_string())).collect(), false, String::new()))
            }
        }
    }
    /// Saves a song (new when its id is empty); returns its id.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_song_save(&self, song: &churchshow::library::Song) -> anyhow::Result<String> {
        let id = self.with_library(|l| l.save_song(song))?;
        self.sync.poke();
        Ok(id)
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_song_delete(&self, id: &str) -> anyhow::Result<()> {
        self.with_library(|l| l.delete_song(id))?;
        self.sync.poke();
        Ok(())
    }
    /// A Bible's books and how many chapters each has.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_bible_books(&self, abbrev: &str) -> anyhow::Result<Vec<(String, usize)>> {
        Ok(self.bible(abbrev)?.books.iter().map(|b| (b.name.clone(), b.chapters.len())).collect())
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_songs(&self, q: &str) -> anyhow::Result<Vec<churchshow::library::Song>> {
        self.with_library(|l| l.songs(q, 500))
    }
    /// Every song in the Lyrics library (Listen looks for the one being sung among them).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_all_songs(&self) -> anyhow::Result<Vec<churchshow::library::Song>> {
        self.with_library(|l| l.songs("", usize::MAX >> 1))
    }
    /// A media file's thumbnail (PNG).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_media_thumb(&self, path: &Path, w: u32) -> Option<Vec<u8>> {
        self.media_thumb(path, w)
    }
    /// Changes the stored playlists and services, then the show and sync hear about it.
    #[cfg(feature = "native-workspace")]
    fn change_lists<T>(&self, f: impl FnOnce(&mut Vec<crate::oplist::List>) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let out = crate::oplist::update(f)?;
        self.playlists_changed();
        Ok(out)
    }
    /// Adds a source (verses, a song, a presentation) to a playlist or service (`key` is its
    /// id, from an `op:` source).
    #[cfg(feature = "native-workspace")]
    /// `key` can name a section ("id#3"); without one, a service puts it where it belongs.
    pub(crate) fn native_playlist_add(&self, key: &str, name: &str, src: &str) -> anyhow::Result<()> {
        self.native_playlist_add_all(key, &[(name.to_string(), src.to_string())])
    }
    /// The same for several things (name, source): all of them, or none if one can't go in.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_playlist_add_all(&self, key: &str, things: &[(String, String)]) -> anyhow::Result<()> {
        anyhow::ensure!(things.iter().all(|(_, src)| !src.is_empty() && !src.starts_with("op:")), "can't add a playlist to a playlist");
        let (id, section) = crate::oplist::split_key(key);
        // "id#section@screen": into that screen's lane in the section.
        let lane = section.and_then(|s| s.split_once('@'));
        let lane = lane.map(|(sec, id)| (sec, crate::lanelist::known(id)));
        self.change_lists(|lists| {
            let i = crate::oplist::position(lists, id)?;
            // Several passages: one item each.
            for (name, src) in things.iter().flat_map(|(name, src)| crate::deck::split_passages(name, src)) {
                match &lane {
                    Some((sec, lane)) => lists[i].lane_add(sec, lane, crate::oplist::Entry::new(&name, &src))?,
                    None => lists[i].add_in(crate::oplist::Entry::new(&name, &src), section)?,
                }
            }
            Ok(())
        })
    }
    /// Changes a service's sections (`f` gets the service).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_service_change<T>(&self, id: &str, f: impl FnOnce(&mut crate::oplist::List) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let out = self.change_lists(|lists| {
            let i = crate::oplist::position(lists, id)?;
            f(&mut lists[i])
        })?;
        crate::team_live::release_own_change(id);
        self.invalidate(&format!("op:{id}"));
        Ok(out)
    }
    /// A new service in `team`'s library (None: My Library); returns its id. One without a date is always in My Library.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_service_create(&self, name: &str, date: Option<&str>, time: Option<&str>, start: crate::oplist::Start, template: Option<&crate::teams::Template>, team: Option<String>) -> anyhow::Result<String> {
        let team = team.filter(|_| date.is_some());
        anyhow::ensure!(template.is_none_or(|selected| team.as_deref() == Some(selected.team_id.as_str())),
            "The selected template belongs to a different Team Library. Reopen New Service.");
        if let Some(team) = team {
            let mut prior = crate::teams::lists();
            prior.retain(|list| crate::teams::team_of(&list.id).as_deref() == Some(team.as_str()));
            let directory = crate::teams::template_directory(&team);
            let service = if let Some(shown) = template {
                let selected = directory.as_ref().and_then(|d| d.templates.iter().find(|template| template.id == shown.id))
                    .ok_or_else(|| anyhow::anyhow!("This service template is no longer available."))?;
                anyhow::ensure!(shown.draft == selected.draft, "This template changed. Review the updated template before creating the service.");
                crate::oplist::new_service_with_sections(&prior, name, date, time, crate::oplist::Start::Sections,
                    || selected.draft.sections.iter().map(crate::teams::TemplateSection::entry).collect())?
            } else if directory.is_some() {
                crate::oplist::new_service_with_sections(&prior, name, date, time, start,
                    || crate::oplist::DEFAULT_SECTIONS.iter().map(|(name, kind)| crate::oplist::section_of_kind(name, *kind)).collect())?
            } else {
                crate::oplist::new_service(&prior, name, date, time, start)?
            };
            let id = service.id.clone();
            crate::teams::queue_new(&team, service)?;
            if let Err(error) = crate::teams::set_active_team(Some(&team)) {
                eprintln!("Team Library selection could not be saved: {error:#}");
            }
            return Ok(id);
        }
        let id = crate::oplist::update_personal(|lists| {
            let s = crate::oplist::new_service(lists, name, date, time, start)?;
            let id = s.id.clone();
            lists.push(s);
            Ok(id)
        })?;
        // The list shows the library it went to.
        if date.is_some() && crate::teams::active_team().is_some()
            && let Err(error) = crate::teams::set_active_team(None)
        {
            eprintln!("Library selection could not be saved: {error:#}");
        }
        self.playlists_changed();
        Ok(id)
    }
    /// The same service on another day; returns the copy's id.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_service_copy(&self, key: &str, date: Option<&str>, prepare: impl FnOnce(&mut crate::oplist::List) -> anyhow::Result<()>) -> anyhow::Result<String> {
        if let Some(team) = crate::teams::team_of(key) {
            anyhow::ensure!(crate::teams::can_edit_service(key), "You need Can edit permission to copy this team service.");
            let list = crate::oplist::find(key).ok_or_else(|| anyhow::anyhow!("That service is no longer available."))?;
            let mut copy = list.copy_to(date);
            prepare(&mut copy)?;
            return crate::teams::copy_to_team(&team, &copy);
        }
        self.change_lists(|lists| {
            let mut copy = lists[crate::oplist::position(lists, key)?].copy_to(date);
            prepare(&mut copy)?;
            let id = copy.id.clone();
            lists.push(copy);
            Ok(id)
        })
    }
    /// The list with each presentation's sections, lanes and loops, for those that have one.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_presentation_lists(&self, paths: &[PathBuf]) -> Vec<Option<crate::oplist::List>> {
        let lists: Vec<_> = crate::oplist::read_personal().into_iter().filter(|l| l.presentation().is_some()).collect();
        let library = self.lib_dir();
        paths.iter().map(|path| {
            if lists.is_empty() || path.parent() != Some(library.as_path()) || crate::teams::is_cache_path(path) {
                return None;
            }
            let doc = churchshow::library::deck_facts(path).filter(|f| !f.service_clip)?.id;
            lists.iter().find(|l| l.is_for_presentation(path, &doc, |p| has_doc_id(p, &doc))).cloned()
        }).collect()
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_presentation_list(&self, path: &Path) -> Option<crate::oplist::List> {
        self.native_presentation_lists(std::slice::from_ref(&path.to_path_buf())).pop().flatten()
    }
    /// A presentation's list, made on first use: one section with all of its slides. Returns its id.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_presentation_sections(&self, path: &Path, name: &str) -> anyhow::Result<String> {
        if let Some(l) = self.native_presentation_list(path) {
            return Ok(l.id);
        }
        anyhow::ensure!(path.parent() == Some(self.lib_dir().as_path()) && !crate::teams::is_cache_path(path), "Sections work in your own presentations. Import this one first.");
        let doc = churchshow::library::deck_facts(path).filter(|f| !f.service_clip && !f.id.is_empty())
            .ok_or_else(|| anyhow::anyhow!("“{name}” can't be read right now. If it's still downloading, try again in a moment."))?.id;
        self.change_lists(|lists| {
            // Named after the presentation, so two computers that both make one end up with the same list.
            let id = Some(format!("pres-{doc}")).filter(|id| !lists.iter().any(|l| l.id == *id)).unwrap_or_else(churchshow::doc::new_id);
            lists.push(crate::oplist::List::for_presentation(id.clone(), &doc, name, path));
            Ok(id)
        })
    }
    /// A new playlist (no date); returns its id.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_playlist_create(&self, name: &str) -> anyhow::Result<String> {
        let name = name.trim().to_string();
        anyhow::ensure!(!name.is_empty() && name.len() <= 80, "give the playlist a name");
        self.change_lists(|lists| {
            let l = crate::oplist::List { id: churchshow::doc::new_id(), name, ..Default::default() };
            let id = l.id.clone();
            lists.push(l);
            Ok(id)
        })
    }
    /// Adds a picture or video slide to the end of a presentation.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_media(&self, pres: &str, media: &str) -> anyhow::Result<()> {
        self.pres_media(pres, media, None)
    }
    /// A picture or video as slide `cue`'s background (None: a new slide at the end).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_media_at(&self, pres: &str, media: &str, cue: Option<&str>) -> anyhow::Result<()> {
        self.pres_media(pres, media, cue)
    }
    /// Verses or a song after slide `after` (None: at the end); returns the slides added.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_add_after(&self, path: &str, src: &str, after: Option<&str>) -> anyhow::Result<usize> {
        self.pres_add_source(path, src, after)
    }
    /// Adds verses or a song to the end of a presentation; returns the slides added.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_add(&self, path: &str, src: &str) -> anyhow::Result<usize> {
        self.pres_add_source(path, src, None)
    }
    /// Dragging slides: moves them as a block before/after slide `target` (returns the old order, None if unchanged).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_move_slides(&self, pres: &str, moved: &[String], target: &str, after: bool) -> anyhow::Result<Option<Vec<String>>> {
        self.pres_move_slides(pres, moved, target, after)
    }
    /// Puts a presentation's slides back in an order (Undo).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_set_order(&self, pres: &str, order: &[String]) -> anyhow::Result<()> {
        self.pres_set_order(pres, order)
    }
    /// Copies slides to the end of another presentation; returns the new slides' ids.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_copy_slides(&self, pres: &str, from: &str, cues: &[String]) -> anyhow::Result<Vec<String>> {
        self.pres_copy_slides(pres, from, cues)
    }
    /// Changes slides on disk; see `pres_change`.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_change<R>(&self, pres: &str, change: impl FnOnce(&mut churchshow::doc::Doc) -> anyhow::Result<R>) -> anyhow::Result<(churchshow::doc::Doc, churchshow::doc::Doc, R)> {
        self.pres_change(pres, change)
    }
    /// Puts a presentation back as one of the two `native_pres_change` returned (Undo, Redo), if the file is still the other one.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_replace(&self, pres: &str, doc: &churchshow::doc::Doc, expect: &churchshow::doc::Doc) -> anyhow::Result<()> {
        self.pres_replace(pres, doc, expect)
    }
    /// Takes slides out of a presentation (Undo).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_delete_slides(&self, pres: &str, ids: &[String]) -> anyhow::Result<()> {
        self.pres_delete_slides(pres, ids)
    }
    /// A slide for each picture or video at the end of a presentation; returns their ids.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_pres_media_slides(&self, pres: &str, media: &[String]) -> anyhow::Result<Vec<String>> {
        self.pres_media_slides(pres, media)
    }
    /// Saves verses or a song as a new presentation; returns its source.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_new_presentation(&self, src: &str, name: &str) -> anyhow::Result<String> {
        let path = crate::deck::generated_doc(src).and_then(|d| self.save_generated(d, Some(name)))?;
        Ok(format!("file:{}", path.display()))
    }
    /// What the last files dropped on the window became (one entry per file).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_last_import(&self) -> Vec<serde_json::Value> {
        self.last_import.lock().unwrap().as_array().cloned().unwrap_or_default()
    }
    /// Opens a project file (a .finn dropped on the window). Not on the main thread.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_open_project_path(&self, path: &Path) -> anyhow::Result<serde_json::Value> {
        self.project_open(path, false)
    }
    /// Another screen's latest picture: (version, picture).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_channel_preview(&self, id: &str) -> Option<(u64, Arc<Image>)> {
        self.chan_previews.lock().unwrap().get(id).cloned()
    }
    /// The latest live picture and its version.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_preview(&self) -> (u64, Option<Arc<Image>>) {
        self.preview.lock().unwrap().clone()
    }

    /// Forget every cached slide and picture (the Remote's address changed: lyrics QR codes are drawn again).
    pub fn forget_decks(&self) {
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        t.decks.clear();
        t.forgot += 1;
        t.pngs.clear();
    }

    /// Forget cached slides for a file (after it was edited), and for the
    /// playlists, which may hold it.
    pub fn invalidate(&self, src: &str) {
        crate::trail::mark("before forgetting pictures");
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        crate::trail::mark("waiting for the pictures");
        t.decks.remove(src);
        t.forgot += 1;
        t.decks.retain(|k, _| !k.starts_with("op:"));
        t.forgot += 1;
        t.pngs.retain(|k, _| k.0 != src && !k.0.starts_with("op:"));
        crate::trail::mark("forgetting pictures");
    }

    /// After a presentation was saved in place: the show, the pictures and sync hear about it.
    fn presentation_saved(&self, src: String) {
        self.invalidate(&src);
        self.sync.poke();
        crate::trail::mark("telling sync");
        let _ = self.proxy.send_event(Ev::Reload(src));
        crate::trail::mark("telling the screens");
    }

    fn deck(&self, src: &str) -> anyhow::Result<(String, Vec<String>, Arc<Vec<Slide>>)> {
        anyhow::ensure!(
            deck::source_path(src).as_deref().is_none_or(crate::teams::can_read_file),
            "This team item is no longer available."
        );
        crate::trail::mark("checking the team");
        let stamp = file_stamp(src);
        crate::trail::mark("looking up the file");
        {
            let waiting = std::time::Instant::now();
            let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
            crate::slow("slides: waiting for the pictures", waiting);
            crate::trail::mark("waiting for the slides");
            match t.decks.get(src) {
                Some(d) if d.stamp == stamp => {
                    anyhow::ensure!(
                        d.team_service.as_deref().is_none_or(|id| crate::teams::team_of(id).is_some()),
                        "This team service is no longer available."
                    );
                    return Ok((d.title.clone(), d.items.clone(), d.slides.clone()));
                }
                Some(_) => {
                    t.decks.remove(src);
                    t.forgot += 1;
                    t.pngs.retain(|k, _| k.0 != src);
                }
                None => {}
            }
        }
        let team_service = src.strip_prefix("op:")
            .or_else(|| src.strip_prefix("lane:").and_then(|lane| lane.split_once('#').map(|(id, _)| id)))
            .filter(|id| crate::teams::team_of(id).is_some())
            .map(str::to_string);
        let built = std::time::Instant::now();
        let (title, items, mut slides) = deck::load(src)?;
        crate::slow("slides: read", built);
        crate::trail::mark("reading the slides");
        took(&format!("deck built {} ({} slides)", src.chars().take(60).collect::<String>(), slides.len()), built);
        if self.settings.lock().unwrap().ignore_backgrounds {
            deck::strip_backgrounds(&mut slides);
        }
        let slides = Arc::new(slides);
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        t.decks.insert(
            src.to_string(),
            DeckEntry { team_service, stamp, title: title.clone(), items: items.clone(), slides: slides.clone() },
        );
        Ok((title, items, slides))
    }

    fn deck_json(&self, src: &str) -> anyhow::Result<serde_json::Value> {
        let (title, items, slides) = self.deck(src)?;
        let rev = file_stamp(src).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
        Ok(serde_json::json!({
            "src": src,
            "rev": rev,
            "title": title,
            "items": items,
            "slides": slides.iter().enumerate().map(|(i, s)| serde_json::json!({
                "i": i,
                "item": s.item,
                "group": s.group,
                "color": s.group_color.map(churchshow::edit::hex_color),
                "text": s.text,
                "notes": s.notes,
                "has_slide": s.scene.is_some(),
                "uuid": s.uuid,
                "source": s.source,
                "effect": s.effect.map(|e| e.name()),
                "seconds": s.transition,
                "media": s.media.as_ref().filter(|m| m.path.is_some()).map(|m| serde_json::json!({
                    "kind": churchshow::doc::kind_name(m.kind),
                    "name": m.path.as_deref().map(crate::teams::media_name),
                })),
            })).collect::<Vec<_>>(),
        }))
    }

    /// A deck for the phone Remote: its title, items and slides, each with the service section it is in.
    pub(crate) fn remote_deck(&self, src: &str) -> anyhow::Result<serde_json::Value> {
        let (title, items, slides) = self.deck(src)?;
        let list = src.strip_prefix("op:").and_then(crate::oplist::find).filter(|l| l.is_service());
        let slides: Vec<serde_json::Value> = slides.iter().enumerate().map(|(i, s)| {
            let section = s.service_item.as_ref().zip(list.as_ref()).map(|(x, l)| l.section_of(x.position).to_string()).unwrap_or_default();
            serde_json::json!({ "index": i, "item": s.item, "group": s.group, "text": s.text, "notes": s.notes, "section": section })
        }).collect();
        Ok(serde_json::json!({ "title": title, "items": items, "slides": slides }))
    }

    /// A menu action, as if picked from the menu bar (it runs where the show is).
    pub(crate) fn native_menu(&self, id: &str) {
        let _ = self.proxy.send_event(Ev::Menu(id.to_string()));
    }

    /// The phone Lyrics page: every song in the service (Main's items and every lane's, in service order; each
    /// song once), with its words grouped by verse and its copyright line, plus which one is on Main now.
    /// The service is the live one, else the one Current today, else the next upcoming one.
    pub(crate) fn remote_lyrics(&self, live_src: &str, live_index: usize) -> serde_json::Value {
        let lists = crate::oplist::sorted();
        let today = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
        let list = live_src.strip_prefix("op:").and_then(|id| lists.iter().find(|l| l.id == id && l.is_service()))
            .or_else(|| crate::oplist::current_id(&lists).and_then(|id| lists.iter().find(|l| l.id == id)))
            .or_else(|| lists.iter().find(|l| l.is_service() && l.date.as_deref().is_some_and(|d| d >= today.as_str())));
        let Some(list) = list else { return serde_json::json!({ "service": null, "songs": [] }) };
        let mut entries: Vec<(String, crate::oplist::Entry)> = Vec::new();
        for s in list.sections() {
            let section = s.name.clone();
            entries.extend(list.items[s.items.clone()].iter().filter(|e| !e.is_section()).map(|e| (section.clone(), e.clone())));
            for lane in &s.lanes {
                entries.extend(lane.items.iter().map(|e| (section.clone(), e.clone())));
            }
        }
        let mut seen = std::collections::HashSet::new();
        // The words as the service has them (a team service's own copy of a song), else the song's own.
        let service = self.deck(&format!("op:{}", list.id)).map(|(_, _, s)| s).unwrap_or_default();
        let songs: Vec<serde_json::Value> = entries.into_iter()
            .filter(|(_, e)| e.src.starts_with("song:") && seen.insert(e.src.clone()))
            .filter_map(|(section, e)| {
                let spec: crate::deck::SongSpec = serde_json::from_str(e.src.strip_prefix("song:")?).ok()?;
                let first = service.iter().find(|s| s.source == e.src).map(|s| s.item);
                let slides: Vec<Slide> = match first {
                    Some(item) => service.iter().filter(|s| s.item == item).cloned().collect(),
                    None => self.deck(&e.src).ok()?.2.to_vec(),
                };
                // Verses in the order sung: slides of the same verse run together.
                let mut parts: Vec<serde_json::Value> = Vec::new();
                for (i, s) in slides.iter().enumerate() {
                    let new = parts.last().is_none_or(|p| p["label"].as_str() != Some(s.group.as_str()));
                    if new {
                        parts.push(serde_json::json!({ "label": s.group, "first": i, "lines": [] }));
                    }
                    if let Some(lines) = parts.last_mut().and_then(|p| p["lines"].as_array_mut()) {
                        lines.extend(s.text.lines().map(|l| serde_json::Value::from(l.trim())).filter(|l| l.as_str() != Some("")));
                    }
                }
                let song = &spec.song;
                let rights = [song.copyright.trim().to_string(), if song.ccli.trim().is_empty() { String::new() } else { format!("CCLI Song #{}", song.ccli.trim()) }]
                    .into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                Some(serde_json::json!({ "src": e.src, "title": if song.title.is_empty() { e.name.clone() } else { song.title.clone() }, "author": song.author, "rights": rights, "section": section, "parts": parts }))
            })
            .collect();
        // On Main now: the song whose slide is up, and which of its slides.
        let live = self.deck(live_src).ok().and_then(|(_, _, slides)| {
            let s = slides.get(live_index)?;
            let song = songs.iter().position(|x| x["src"].as_str() == Some(s.source.as_str()))?;
            let local = slides[..live_index].iter().filter(|x| x.item == s.item).count();
            Some(serde_json::json!({ "song": song, "slide": local }))
        });
        serde_json::json!({ "service": list.name, "songs": songs.iter().map(|s| { let mut s = s.clone(); s.as_object_mut().map(|o| o.remove("src")); s }).collect::<Vec<_>>(), "live": live })
    }

    fn lib_dir(&self) -> PathBuf {
        self.settings.lock().unwrap().library_dir()
    }

    /// With "Copy media" on, puts a copy of `path` in the media folder (reusing an
    /// identical copy already there) and returns where to use it from.
    /// Runs `f` with the library (opening it the first time).
    pub fn with_library<T>(&self, f: impl FnOnce(&churchshow::library::Library) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let step = std::time::Instant::now();
        let mut g = self.library.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(churchshow::library::Library::open_default()?);
        }
        crate::slow("library: opened", step);
        crate::trail::mark("waiting for the library");
        let step = std::time::Instant::now();
        let got = f(g.as_ref().unwrap());
        crate::slow("library: used", step);
        crate::trail::mark("using the library");
        got
    }

    /// A lyrics text file into the library as a song.
    fn import_song(&self, path: &Path) -> anyhow::Result<serde_json::Value> {
        let bytes = std::fs::read(path)?;
        anyhow::ensure!(bytes.len() <= 1 << 20, "that file is too big for a song");
        let text = String::from_utf8_lossy(&bytes);
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let song = churchshow::library::parse_song_text(&text, &stem);
        anyhow::ensure!(!churchshow::library::sections(&song.lyrics, 4).is_empty(), "“{stem}” has no words");
        let id = self.with_library(|l| l.save_song(&song))?;
        self.sync.poke();
        Ok(serde_json::json!({ "kind": "song", "id": id, "name": song.title }))
    }

    fn bring_media(&self, path: &Path) -> PathBuf {
        let (copy, dir) = {
            let st = self.settings.lock().unwrap();
            (st.copy_media, st.media_dir())
        };
        crate::trail::mark("reading the settings");
        let there = path.is_file();
        crate::trail::mark("looking up the picture");
        if !copy || !there || path.starts_with(&dir) {
            return path.to_path_buf();
        }
        if let Some(own) = self.with_library(|l| Ok(l.own_media(path))).ok().flatten() {
            return own;
        }
        let step = std::time::Instant::now();
        // Into the library (kept once, whatever folder it came from). The copy is
        // made first, without holding the library, so a big video doesn't hold up songs.
        let root = churchshow::platform::app_dir().join("Library");
        match churchshow::library::stage_media(&root, path).and_then(|s| self.with_library(|l| l.commit_media(s))) {
            Ok(p) => {
                crate::slow("library: copied a file in", step);
                return p;
            }
            Err(e) => eprintln!("warning: couldn't add {} to the library: {e}", path.display()),
        }
        let _ = std::fs::create_dir_all(&dir);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "media".into());
        let (stem, ext) = match name.rsplit_once('.') {
            Some((a, b)) => (a.to_string(), format!(".{b}")),
            None => (name.clone(), String::new()),
        };
        let mut dest = dir.join(&name);
        let mut n = 2;
        while dest.exists() {
            if media_files_equal(path, &dest).unwrap_or(false) {
                return dest;
            }
            dest = dir.join(format!("{stem} {n}{ext}"));
            n += 1;
        }
        match std::fs::copy(path, &dest) {
            Ok(_) => dest,
            Err(e) => {
                eprintln!("warning: couldn't copy {} to the media folder: {e}", path.display());
                path.to_path_buf()
            }
        }
    }

    /// Themes live in a Themes folder next to the presentations. The first time it's
    /// made, the built-in themes are put in (deleting them later is respected).
    fn templates_dir(&self) -> PathBuf {
        let dir = self.lib_dir().join("Themes");
        if !dir.exists() && std::fs::create_dir_all(&dir).is_ok() {
            for t in churchshow::themes::builtin() {
                let _ = t.write_to(&churchshow::doc::free_path(&dir, &t.name));
            }
        }
        dir
    }

    /// The templates the app shows (hidden ones left out): [{name, path, src}].
    fn templates_json(&self) -> Vec<serde_json::Value> {
        let removed = read_removed();
        churchshow::themes::list(&self.templates_dir(), |p| removed.contains(&path_key(p)))
            .into_iter()
            .map(|(name, f)| serde_json::json!({ "name": name, "path": f.display().to_string(), "src": format!("file:{}", f.display()) }))
            .collect()
    }

    /// The document for `src`: the open edit session's (unsaved changes included) or the file's.
    fn doc_for(&self, src: &str) -> anyhow::Result<churchshow::doc::Doc> {
        let path = Path::new(src.strip_prefix("file:").unwrap_or(src));
        anyhow::ensure!(crate::teams::can_read_file(path), "This team presentation is no longer available.");
        if let Some(e) = self.edit.lock().unwrap().as_ref().filter(|e| e.src == src) {
            return Ok(e.doc.doc.clone());
        }
        crate::deck::doc_from_path(path)
    }

    fn template_save(&self, src: &str, cue: &str, name: &str) -> anyhow::Result<PathBuf> {
        anyhow::ensure!(!name.trim().is_empty(), "give the template a name");
        let path = churchshow::themes::save_slide(&self.templates_dir(), &self.doc_for(src)?, cue, name)?;
        self.sync.poke();
        Ok(path)
    }

    /// Closes Edit when it has `src` open, so the file can change on disk. Refused while it holds unsaved changes.
    fn close_saved_edit(&self, src: &str) -> anyhow::Result<()> {
        let mut g = self.edit.lock().unwrap();
        if let Some(e) = g.as_ref().filter(|e| e.src == src) {
            anyhow::ensure!(!e.dirty, "“{}” has unsaved edits — save or revert them first", e.doc.doc.name);
            *g = None;
        }
        Ok(())
    }

    fn template_apply(&self, pres: &str, template: &str) -> anyhow::Result<usize> {
        Self::require_team_edit(Path::new(pres))?;
        anyhow::ensure!(churchshow::doc::is_native_path(Path::new(pres)), "import it into Church Show first");
        let src = format!("file:{pres}");
        self.close_saved_edit(&src)?;
        let t = churchshow::doc::Doc::load(Path::new(template))?;
        let mut f = churchshow::doc::DocFile::open(Path::new(pres))?;
        let n = churchshow::themes::apply(&mut f.doc, &t)?;
        Self::save_presentation_file(&mut f)?;
        self.presentation_saved(src);
        Ok(n)
    }

    /// Takes a template out of the app; its file stays in the Themes folder.
    fn template_hide(&self, path: &str) -> anyhow::Result<()> {
        let key = path_key(&churchshow::themes::inside(&self.templates_dir(), path)?);
        update_removed(|list| if !list.contains(&key) { list.push(key) })?;
        self.sync.poke();
        Ok(())
    }


    /// Church Show's own presentations (.bcog), in the operator's order.
    fn own_presentations(&self) -> Vec<PathBuf> {
        let dir = self.lib_dir();
        let _ = std::fs::create_dir_all(&dir);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| churchshow::doc::is_native_path(p)).collect())
            .unwrap_or_default();
        let removed = read_removed();
        files.retain(|p| !removed.contains(&path_key(p)) && !churchshow::library::is_marked_service_clip_file(p));
        files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
        crate::routes::order::apply(OWN_LIB, &mut files);
        files
    }

    fn library_list_rows(lists: Vec<crate::oplist::List>) -> serde_json::Value {
        let current = crate::oplist::current_id(&lists);
        serde_json::Value::Array(lists.iter().map(|list| serde_json::json!({
            "label": list.label(), "upcoming": crate::oplist::upcoming(list), "current": current.as_deref() == Some(list.id.as_str()),
            "date": list.date, "time": list.time, "name": list.name,
            "src": format!("op:{}", list.id), "items": list.items,
            "team": crate::teams::team_of(&list.id), "presentation": list.presentation(),
        })).collect())
    }

    fn library_json(&self) -> serde_json::Value {
        let lists = Self::library_list_rows(crate::oplist::read_personal());
        let own: Vec<_> = self
            .own_presentations()
            .iter()
            .map(|f| serde_json::json!({
                "name": f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                "src": format!("file:{}", f.display()),
                "path": f.display().to_string(),
            }))
            .collect();
        let service_clips = service_clips::library_rows(&self.lib_dir());
        let own_lib = serde_json::json!([{ "name": OWN_LIB, "presentations": own }]);
        let (mut media, mut audio) = (Vec::new(), Vec::new());
        let active = add_local_bins(&mut media, &mut audio);
        serde_json::json!({ "active_media": active, "root": null, "folder": self.lib_dir().display().to_string(),
            "service_clips": service_clips, "libraries": own_lib, "pro_libraries": [], "playlists": [], "media": media, "audio": audio,
            "op_playlists": lists,
            "themes": self.templates_json(),
            "routes": crate::routes::read() })
    }

    /// Native multi-file picker; adds the chosen files to Church Show's own bins.
    fn import(&self, audio: bool, folder: &str) -> anyhow::Result<usize> {
        let prompt = if audio { "Choose audio files to add:" } else { "Choose pictures, videos or PDFs to add:" };
        let chosen = churchshow::platform::choose_files(prompt, true);
        if chosen.is_empty() {
            return Ok(0);
        }
        let mut selected = Vec::new();
        let mut n = 0;
        for p in chosen {
            let ok = match row_kind(&p) {
                Some("audio") => audio,
                Some(_) => !audio,
                None => false,
            };
            let p = if ok { self.bring_media(&p) } else { p };
            if ok { selected.push(p); }
        }
        let _guard = BINS_LOCK.lock().unwrap();
        let mut bins = read_bins();
        let list = bins.list(audio, folder);
        let pdfs: Vec<PathBuf> = selected.iter().filter(|p| churchshow::pdfpages::is_pdf(p)).cloned().collect();
        for p in selected { if !list.contains(&p) { list.push(p); n += 1; } }
        write_bins(&bins)?;
        drop(_guard);
        // Draw the pages now, on this worker, so showing a PDF the first time is quick.
        for p in pdfs { let _ = crate::deck::pdf_pages(&p); }
        Ok(n)
    }

    fn remove_import(&self, path: &Path, folder: Option<&str>) -> anyhow::Result<()> {
        let _guard = BINS_LOCK.lock().unwrap();
        let mut bins = read_bins();
        bins.remove(path, folder);
        write_bins(&bins)
    }

    fn edit_doc_json(e: &EditSession) -> serde_json::Value {
        let d = &e.doc.doc;
        let (groups, views) = d.edit_view();
        serde_json::json!({
            "src": e.src,
            "name": d.name,
            "path": e.doc.path.display().to_string(),
            "dirty": e.dirty,
            "lossless": true,
            "version": e.version,
            "groups": groups,
            "slides": views.into_iter().map(|v| {
                let rev = d.slides.iter().find(|s| s.id == v.cue).map(slide_rev).unwrap_or(0);
                let mut j = serde_json::to_value(&v).unwrap_or_default();
                j["rev"] = rev.to_string().into();
                j
            }).collect::<Vec<_>>(),
        })
    }

    fn require_team_edit(path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(crate::teams::can_edit_file(path), "You need Can edit permission to change this team presentation.");
        Ok(())
    }

    fn save_presentation_file(file: &mut churchshow::doc::DocFile) -> anyhow::Result<()> {
        Self::require_team_edit(&file.path)?;
        let team = crate::teams::is_cache_path(&file.path);
        crate::trail::mark("checking the team");
        if team {
            crate::teams::presentation_changed(&file.path, &file.doc)?;
        } else {
            let step = std::time::Instant::now();
            file.save(&churchshow::edit::default_backup_dir())?;
            crate::slow("presentation: saved with a backup", step);
        }
        crate::trail::mark("saving the copy");
        Ok(())
    }

    /// The first use of the library and the first saves, done in the background soon after opening: they can take
    /// seconds on some computers, and the first drop waited for them.
    pub fn get_ready(&self) {
        let started = std::time::Instant::now();
        let _ = self.with_library(|_| Ok(()));
        crate::slow("getting ready: library", started);
        let library = churchshow::platform::app_dir().join("Library");
        for dir in [churchshow::library::service_clips_dir(&self.lib_dir()), churchshow::edit::default_backup_dir(), library.join("Media")] {
            let step = std::time::Instant::now();
            if let Err(e) = churchshow::safewrite::first_write(&dir) {
                eprintln!("warning: couldn't write in {}: {e}", dir.display());
            }
            crate::slow("getting ready: first save", step);
        }
        println!("ready for changes after {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
    }

    fn edit_open(&self, src: &str) -> Result<serde_json::Value, Resp> {
        let path = src.strip_prefix("file:").ok_or_else(|| error(400, "only presentations can be edited"))?;
        Self::require_team_edit(Path::new(path)).map_err(|err| error(403, err))?;
        if !churchshow::doc::is_native_path(Path::new(path)) {
            return Err(error(400, "Church Show can only edit its own presentations (.bcog)."));
        }
        let mut g = self.edit.lock().unwrap();
        if let Some(e) = g.as_ref() {
            if e.src == src {
                return Ok(Self::edit_doc_json(e));
            }
            if e.dirty {
                return Err(error(409, format!("Save or revert your changes to “{}” first.", e.doc.doc.name)));
            }
        }
        let recovery = if crate::teams::is_cache_path(Path::new(path)) {
            Path::new(path).parent().unwrap_or_else(|| Path::new(path)).join(".drafts")
        } else {
            crate::recovery::dir()
        };
        let (recovered, errors) = if crate::teams::is_cache_path(Path::new(path)) {
            // Immutable copies are never overwritten by a recovery journal.
            (None, Vec::new())
        } else {
            crate::recovery::restore_pending(&recovery, &self.lib_dir(), Some(Path::new(path)))
        };
        if let Some(notice) = crate::recovery::Notice::new(None, &errors) {
            *self.recovery_notice.lock().unwrap() = Some(notice);
        }
        let (doc, journal, dirty) = match recovered {
            Some((doc, journal)) => (doc, journal, true),
            None => (churchshow::doc::DocFile::open(Path::new(path)).map_err(|e| error(500, e))?, crate::recovery::new_journal(&recovery, Path::new(path)), false),
        };
        let base = std::fs::read(&doc.path).map_err(|e| error(500,e))?;
        let e = EditSession { src: format!("file:{}", doc.path.display()), doc, dirty, base, journal, version: 1, thumbs: HashMap::new(), steps: Default::default() };
        let v = Self::edit_doc_json(&e);
        *g = Some(e);
        Ok(v)
    }

    /// An editing change (`what`) as data: the result, or an HTTP-style status and reason.
    /// Pictures added, replaced or pasted follow the "copy media" setting.
    fn edit_prepare(&self, what: &str, r: &mut EditReq) {
        if what == "pastebox"
            && let Some(path) = r.obj.as_ref().and_then(|o| o["fill"]["path"].as_str()).filter(|_| r.obj.as_ref().is_some_and(|o| o["fill"]["type"] == "image")).map(str::to_string)
        {
            let kept = self.bring_media(Path::new(&path)).display().to_string();
            if let Some(o) = r.obj.as_mut() { o["fill"]["path"] = kept.into(); }
        }
        if what == "addpicture" || what == "picture" {
            r.text = r.text.take().map(|p| self.bring_media(Path::new(&p)).display().to_string());
        }
    }

    fn edit_change_value(&self, what: &str, r: EditReq) -> Result<serde_json::Value, (u16, String)> {
        let mut g = self.edit.lock().unwrap();
        let Some(e) = g.as_mut() else { return Err((409, "nothing open for editing".into())) };
        Self::require_team_edit(&e.doc.path).map_err(|err| (403, err.to_string()))?;
        let before = e.doc.doc.clone();
        let in_service = churchshow::library::is_service_clip(&before) || crate::teams::is_cache_path(&e.doc.path);
        let d = &mut e.doc.doc;
        let res: anyhow::Result<serde_json::Value> = match what {
            "text" => d.set_text(&r.cue, r.element, r.text.as_deref().unwrap_or("")).map(|_| serde_json::json!({})),
            "notes" => d.set_notes(&r.cue, r.text.as_deref().unwrap_or("")).map(|_| serde_json::json!({})),
            "look" => match &r.look {
                Some(l) => d.set_look(&r.cue, r.element, l).map(|_| serde_json::json!({})),
                None => Err(anyhow::anyhow!("look needed")),
            },
            "frame" => match r.frame {
                Some(f) => d.set_frame(&r.cue, r.element, f).map(|_| serde_json::json!({})),
                None => Err(anyhow::anyhow!("frame needed")),
            },
            "fill" => d.set_box_fill(&r.cue, r.element, r.color.as_deref()).map(|_| serde_json::json!({})),
            "background" => d.set_background(&r.cue, r.color.as_deref()).map(|_| serde_json::json!({})),
            "apply_all" => d.apply_to_all(&r.cue).map(|n| serde_json::json!({ "changed": n })),
            "duplicate" => d.duplicate(&r.cue).map(|c| serde_json::json!({ "cue": c })),
            "delete" => d.delete(&r.cue).map(|_| serde_json::json!({})),
            "move" => d.move_slide(&r.cue, r.delta.signum()).map(|_| serde_json::json!({})),
            // Dragging slides: every slide's id in the new order (also its Undo).
            "slideorder" => match r.obj.clone().map(serde_json::from_value::<Vec<String>>) {
                Some(Ok(order)) => d.set_order(&order).map(|_| serde_json::json!({})),
                _ => Err(anyhow::anyhow!("no order given")),
            },
            "addtext" => d.slides.iter_mut().find(|s| s.id == r.cue).ok_or_else(|| anyhow::anyhow!("no slide")).map(|s| {
                s.boxes.push(churchshow::doc::TBox::new("Text", 160.0, 340.0, 1600.0, 400.0, Default::default(), "center"));
                serde_json::json!({ "element": s.boxes.len() - 1 })
            }),
            "addpicture" => d.add_picture(&r.cue, Path::new(r.text.as_deref().unwrap_or(""))).map(|i| serde_json::json!({ "element": i })),
            "picture" => d.set_picture(&r.cue, r.element, Path::new(r.text.as_deref().unwrap_or(""))).map(|_| serde_json::json!({})),
            "picscale" => d.set_picture_scale(&r.cue, r.element, r.text.as_deref().unwrap_or("fit")).map(|_| serde_json::json!({})),
            "pastebox" => match r.obj.clone().map(serde_json::from_value::<churchshow::doc::TBox>) {
                Some(Ok(b)) => d.paste_box(&r.cue, b, r.from).map(|i| serde_json::json!({ "element": i })),
                Some(Err(e)) => Err(anyhow::anyhow!("can't paste that: {e}")),
                None => Err(anyhow::anyhow!("nothing to paste")),
            },
            "duplicatebox" => d.duplicate_box(&r.cue, r.element).map(|i| serde_json::json!({ "element": i })),
            // Bible verses into the open presentation, after this slide.
            "addscripture" => match r.obj.clone().map(serde_json::from_value::<crate::deck::ScriptureSpec>) {
                Some(Ok(spec)) => crate::deck::scripture_doc(&spec)
                    .and_then(|v| d.insert_slides_from(&v, Some(r.cue.as_str())))
                    .map(|ids| serde_json::json!({ "cue": ids.first(), "added": ids.len() })),
                Some(Err(e)) => Err(anyhow::anyhow!("can't read those verses: {e}")),
                None => Err(anyhow::anyhow!("no verses")),
            },
            // Verses or a song (r.text = its "scripture:"/"song:" source), after this slide.
            "addsource" => crate::deck::generated_doc(r.text.as_deref().unwrap_or(""))
                .and_then(|v| d.insert_slides_from(&v, Some(r.cue.as_str())))
                .map(|ids| serde_json::json!({ "cue": ids.first(), "added": ids.len() })),
            "transition" => d.set_transition(&r.cue, r.text.as_deref().unwrap_or(""), r.seconds).map(|_| serde_json::json!({})),
            "role" => d.set_role(&r.cue, r.element, r.text.as_deref().unwrap_or("")).map(|_| serde_json::json!({})),
            "order" => d.order_box(&r.cue, r.element, r.text.as_deref().unwrap_or("front")).map(|i| serde_json::json!({ "element": i })),
            "removebox" => d.slides.iter_mut().find(|s| s.id == r.cue).ok_or_else(|| anyhow::anyhow!("no slide")).and_then(|s| {
                anyhow::ensure!(r.element < s.boxes.len(), "no such box");
                s.boxes.remove(r.element);
                Ok(serde_json::json!({}))
            }),
            "newslide" => {
                let mut s = churchshow::doc::Slide::blank(d.size);
                let after = d.slides.iter().position(|x| x.id == r.cue);
                let style = after.and_then(|i| d.slides[i].boxes.first()).map(|b| (b.style.clone(), b.align.clone(), b.x, b.y, b.w, b.h));
                let (st, al, x, y, w, h) = style.unwrap_or((Default::default(), "center".into(), 160.0, 340.0, 1600.0, 400.0));
                s.group = after.and_then(|i| d.slides[i].group.clone());
                s.boxes.push(churchshow::doc::TBox::new("Text", x, y, w, h, st, &al));
                let id = s.id.clone();
                d.slides.insert(after.map_or(d.slides.len(), |i| i + 1), s);
                Ok(serde_json::json!({ "cue": id }))
            }
            "rename" => {
                let name = r.text.as_deref().unwrap_or("").trim().to_string();
                if name.is_empty() { Err(anyhow::anyhow!("give it a name")) } else { d.name = name; Ok(serde_json::json!({})) }
            }
            _ => return Err((404, "not found".into())),
        };
        match res {
            Ok(mut v) => {
                if matches!(what, "addtext" | "addpicture" | "pastebox" | "duplicatebox")
                    && let Some(i) = v["element"].as_u64()
                    && let Some(b) = e.doc.doc.slides.iter_mut().find(|s| s.id == r.cue).and_then(|s| s.boxes.get_mut(i as usize)) {
                        // In a service it stays as Edit shows it, whatever template the section or Main has.
                        b.added = in_service;
                    }
                e.steps.changed(what, &r.cue, r.element, before);
                e.dirty = true;
                e.version += 1;
                if let Err(err) = (crate::recovery::Draft { path:e.doc.path.clone(), base:e.base.clone(), doc:e.doc.doc.clone() }).store(&e.journal) {
                    return Err((500, format!("Edit is in memory, but recovery could not be written: {err}")));
                }
                v["doc"] = Self::edit_doc_json(e);
                Ok(v)
            }
            Err(err) => Err((422, err.to_string())),
        }
    }

    fn edit_change(&self, what: &str, r: EditReq) -> Resp {
        match self.edit_change_value(what, r) {
            Ok(v) => json(&v),
            Err((code, msg)) => error(code, msg),
        }
    }

    /// A song's look is open in Edit: it shows the words of the song's slide `at` (they come from the song, so this
    /// isn't a change to save).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_sample(&self, song_src: &str, at: usize) {
        let words = (|| {
            let doc = crate::deck::song_doc(&serde_json::from_str(song_src.strip_prefix("song:")?).ok()?).ok()?;
            let slide = doc.slides.get(at)?;
            Some(slide.boxes[churchshow::scripture::doc_roles(slide).0?].text())
        })();
        let mut open = self.edit.lock().unwrap();
        if let (Some(words), Some(e)) = (words, open.as_mut().filter(|e| !e.dirty))
            && let Some(slide) = e.doc.doc.slides.first()
            && let (Some(main), id) = (churchshow::scripture::doc_roles(slide).0, slide.id.clone())
            && e.doc.doc.set_text(&id, main, &words).is_ok() {
                e.version += 1;
            }
    }
    /// For the native workspace: open a presentation for editing, change it, save it.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_open(&self, src: &str) -> anyhow::Result<serde_json::Value> {
        self.edit_open(src).map_err(|_| anyhow::anyhow!("This presentation can't be edited right now. Save or close the presentation you're editing, then try again."))
    }
    /// Opens `src` for a change that is saved at once. Refused while other edits wait in it (say, recovered after a
    /// crash): they're reviewed in Edit first, not saved along with this one.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_open_saved(&self, src: &str) -> anyhow::Result<()> {
        let doc = self.native_edit_open(src)?;
        anyhow::ensure!(doc["dirty"].as_bool() != Some(true), "“{}” has unsaved edits — open it in Edit to keep or revert them first", doc["name"].as_str().unwrap_or("This presentation"));
        Ok(())
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_change(&self, what: &str, req: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let mut r: EditReq = serde_json::from_value(req)?;
        self.edit_prepare(what, &mut r);
        self.edit_change_value(what, r).map_err(|(_, m)| anyhow::anyhow!(m))
    }
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_thumb(&self, cue: &str, w: u32) -> Option<Arc<Vec<u8>>> {
        self.edit_thumb(cue, w, None)
    }
    /// The slide's picture without box `hide`'s words (it's being typed into on top).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_thumb_hiding(&self, cue: &str, w: u32, hide: usize) -> Option<Arc<Vec<u8>>> {
        self.edit_thumb(cue, w, Some(hide))
    }
    /// A box to copy: (the box, the slide size it was on).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_box(&self, cue: &str, element: usize) -> anyhow::Result<(serde_json::Value, serde_json::Value)> {
        let g = self.edit.lock().unwrap();
        let e = g.as_ref().ok_or_else(|| anyhow::anyhow!("nothing open for editing"))?;
        anyhow::ensure!(crate::teams::can_read_file(&e.doc.path), "This team presentation is no longer available.");
        let b = e.doc.doc.get_box(cue, element)?;
        Ok((serde_json::to_value(b)?, serde_json::to_value(e.doc.doc.size)?))
    }
    /// Saves the open presentation's changes as you edit (quietly; an earlier version is
    /// kept every few minutes).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_save_quietly(&self) -> anyhow::Result<()> {
        self.edit_save_now(false)
    }
    /// Saves on leaving Edit: the slides refresh and other computers get it.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_save(&self) -> anyhow::Result<()> {
        self.edit_save_now(true)
    }
    #[cfg(feature = "native-workspace")]
    fn edit_save_now(&self, reload: bool) -> anyhow::Result<()> {
        let mut g = self.edit.lock().unwrap();
        let Some(e) = g.as_mut() else { anyhow::bail!("nothing open for editing") };
        if e.dirty {
            Self::require_team_edit(&e.doc.path)?;
            if crate::teams::is_cache_path(&e.doc.path) {
                crate::teams::presentation_changed(&e.doc.path, &e.doc.doc)?;
            } else {
                crate::versions::keep(&e.doc.path, &e.doc.doc.id, false)?;
                e.doc.save_quiet()?;
            }
            e.dirty = false;
            e.base = std::fs::read(&e.doc.path).unwrap_or_default();
            if let Err(err) = crate::recovery::clear(&e.journal) { eprintln!("Recovery cleanup: {err}"); }
        }
        let src = e.src.clone();
        let path = e.doc.path.clone();
        drop(g);
        self.invalidate(&src);
        if reload {
            // The operator's own change to a team service goes to the screens at once, without Apply.
            if crate::teams::is_cache_path(&path) && let Some(service) = crate::teams::service_of_file(&path) {
                crate::team_live::release_own_change(&service);
                // (After it: "changed this item · Apply" looks again.)
                let _ = self.proxy.send_event(Ev::Reload(src));
                let _ = self.proxy.send_event(Ev::TeamChanged);
                self.sync.poke();
                return Ok(());
            }
            // Leaving Edit: other computers get it now (not after every keystroke's save).
            self.sync.poke();
            let _ = self.proxy.send_event(Ev::Reload(src));
        }
        Ok(())
    }
    /// The team service whose slides are open in Edit.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_service(&self) -> Option<String> {
        let path = self.edit.lock().unwrap().as_ref().map(|e| e.doc.path.clone()).filter(|p| crate::teams::is_cache_path(p))?;
        crate::teams::service_of_file(&path)
    }
    /// Closes the edit session once its changes are saved.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_close(&self) {
        let mut g = self.edit.lock().unwrap();
        if g.as_ref().is_some_and(|e| !e.dirty) {
            *g = None;
        }
    }
    /// The open (or shown) presentation's earlier versions: (its file, its id, versions).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_versions(&self, src: &str) -> anyhow::Result<(PathBuf, String, Vec<(PathBuf, std::time::SystemTime)>)> {
        let path = PathBuf::from(src.strip_prefix("file:").ok_or_else(|| anyhow::anyhow!("only Church Show presentations keep earlier versions"))?);
        anyhow::ensure!(churchshow::doc::is_native_path(&path), "only Church Show presentations keep earlier versions");
        let id = churchshow::doc::Doc::load(&path)?.id;
        let v = crate::versions::list(&id);
        Ok((path, id, v))
    }
    /// Puts an earlier version back.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_restore_version(&self, src: &str, version: &Path) -> anyhow::Result<()> {
        // An open edit of it would keep the old copy (and its saves would then fail).
        {
            let mut g = self.edit.lock().unwrap();
            if let Some(e) = g.as_ref().filter(|e| e.src == src) {
                anyhow::ensure!(!e.dirty, "save or finish your changes first");
                *g = None;
            }
        }
        let (path, id, _) = self.native_versions(src)?;
        anyhow::ensure!(!crate::teams::is_cache_path(&path), "Use Version History on the team service to restore a version.");
        crate::versions::restore(&path, &id, version)?;
        self.invalidate(src);
        self.sync.poke();
        let _ = self.proxy.send_event(Ev::Reload(src.to_string()));
        Ok(())
    }

    fn edit_thumb(&self, cue: &str, w: u32, hide_text: Option<usize>) -> Option<Arc<Vec<u8>>> {
        let w = w.clamp(80, 2560);
        let mut g = self.edit.lock().unwrap();
        let e = g.as_mut().filter(|e| crate::teams::can_read_file(&e.doc.path))?;
        let d = &e.doc.doc;
        let s = d.slides.iter().find(|s| s.id == cue)?;
        let hide_text = hide_text.filter(|i| *i < s.boxes.len());
        let key = (cue.to_string(), w, slide_rev(s), hide_text);
        if let Some(b) = e.thumbs.get(&key) {
            return Some(b.clone());
        }
        let mut preview = s.clone();
        if let Some(i) = hide_text && let Some(b) = preview.boxes.get_mut(i) { b.paragraphs.clear(); }
        let sc = d.scene(&preview);
        let media = s.media_ref();
        let h = ((w as f32 * d.size.h / d.size.w.max(1.0)).round() as u32).clamp(1, w.saturating_mul(4).max(1));
        let mut r = self.renderer.lock().unwrap_or_else(|e| e.into_inner());
        let pic = media.as_ref().and_then(|m| {
            let path = m.path.as_ref()?;
            match m.kind {
                MediaKind::Image => r.images.get(path),
                MediaKind::Video => r.images.poster(path, m.poster_time, 960),
                MediaKind::Audio => None,
            }
        });
        let scale = media.map(|m| m.scale).unwrap_or_default();
        let bytes = Arc::new(r.render(&sc, w, h.max(1), pic.as_deref().map(|i| (i, scale))).png_bytes().ok()?);
        // Older versions of this slide's thumbnail are never asked for again. Nor are the
        // other sizes of its big picture (the canvas is drawn at its shown size, which
        // changes as the window does); the list's small ones (up to 320 wide) stay.
        const LIST_W: u32 = 320;
        e.thumbs.retain(|k, _| !(k.0 == key.0 && k.3 == key.3 && (k.1 == key.1 || (k.1 > LIST_W && key.1 > LIST_W))));
        e.thumbs.insert(key, bytes.clone());
        Some(bytes)
    }

    fn edit_save(&self) -> Resp {
        let mut g = self.edit.lock().unwrap();
        let Some(e) = g.as_mut() else { return error(409, "nothing open for editing") };
        if crate::teams::is_cache_path(&e.doc.path) {
            return error(403, "Open this team presentation in the desktop workspace to save it.");
        }
        match e.doc.save(&churchshow::edit::default_backup_dir()) {
            Ok(backup) => {
                e.dirty = false;
                e.base = std::fs::read(&e.doc.path).unwrap_or_default();
                if let Err(err) = crate::recovery::clear(&e.journal) { eprintln!("Recovery cleanup: {err}"); }
                let src = e.src.clone();
                let v = Self::edit_doc_json(e);
                drop(g);
                self.invalidate(&src);
                let _ = self.proxy.send_event(Ev::Reload(src));
                json(&serde_json::json!({ "backup": backup.map(|b| b.display().to_string()), "doc": v }))
            }
            Err(err) => error(409, err),
        }
    }

    fn project_dialog(&self, name: Option<String>) -> anyhow::Result<Option<PathBuf>> { self.document_dialog(name, "finn") }
    fn document_dialog(&self, name: Option<String>, extension: &str) -> anyhow::Result<Option<PathBuf>> {
        #[cfg(target_os = "macos")]
        {
            let (reply, rx) = std::sync::mpsc::sync_channel(1);
            self.proxy.send_event(Ev::ProjectDialog { name, extension:extension.into(), reply }).map_err(|_| anyhow::anyhow!("Church Show is closing"))?;
            rx.recv().map_err(|_| anyhow::anyhow!("The project dialog closed unexpectedly"))?.map_err(anyhow::Error::msg)
        }
        #[cfg(not(target_os = "macos"))]
        { churchshow::platform::choose_document_file(name.as_deref(),extension) }
    }
    // Fingerprint working content, rather than a timer: recovery does not silently
    // replace the user's explicitly saved project archive.
    fn project_signature(&self) -> String { format!("v2:{}", self.signature_of(false)) }

    /// `legacy`: the fingerprint of 0.22 and earlier (it also counted the open media
    /// folder, panel sizes, Scripture window choices and the volume).
    fn signature_of(&self, legacy: bool) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        // Only real changes count. Which media folder is open, panel sizes, Scripture
        // window choices and the volume are kept when saving but don't ask to save.
        let mut library = self.library_json();
        if !legacy && let Some(o) = library.as_object_mut() { o.remove("active_media"); }
        serde_json::to_vec(&library).unwrap_or_default().hash(&mut h);
        let mut settings = crate::project::portable_settings(&serde_json::to_value(&*self.settings.lock().unwrap()).unwrap_or_default());
        if !legacy && let Some(o) = settings.as_object_mut() { o.remove("volume"); }
        let mut documents = self.own_presentations();
        documents.extend(library["service_clips"].as_array().into_iter().flatten().filter_map(|clip| clip["path"].as_str().map(PathBuf::from)));
        documents.extend(self.templates_json().iter().filter_map(|t| t["path"].as_str().map(PathBuf::from)));
        for list in crate::oplist::read_personal() { for item in list.items {
            if let Some(path) = item.src.strip_prefix("file:") { documents.push(path.into()); }
            if let Some(spec) = item.src.strip_prefix("scripture:").and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                && let Some(path) = spec.get("template").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) { documents.push(path.into()); }
        } }
        for look in std::iter::once(&settings["main_look"]).chain(settings["outputs"].as_array().into_iter().flatten().map(|o| &o["look"])) {
            if let Some(path) = look.get("template").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) { documents.push(path.into()); }
        }
        documents.sort(); documents.dedup();
        for p in documents {
            let bytes = std::fs::read(&p).ok();
            p.hash(&mut h); bytes.hash(&mut h);
            if let Some(doc) = bytes.as_deref().and_then(|b| churchshow::doc::Doc::from_bytes(b).ok())
                && let Ok(value) = serde_json::to_value(doc)
            {
                hash_assets(&value, p.parent().unwrap_or(Path::new(".")), &mut h);
            }
        }
        serde_json::to_vec(&settings).unwrap_or_default().hash(&mut h);
        if legacy {
            serde_json::to_vec(&*self.layouts.lock().unwrap()).unwrap_or_default().hash(&mut h);
            std::fs::read(churchshow::platform::app_dir().join("project-workspace.json")).ok().hash(&mut h);
        }
        if let Ok(files) = std::fs::read_dir(churchshow::bible::store_dir()) {
            let mut files: Vec<_> = files.flatten().map(|e|e.path()).collect(); files.sort();
            for p in files { p.hash(&mut h); if let Ok(m) = p.metadata() { m.len().hash(&mut h); m.modified().ok().hash(&mut h); } }
        }
        // Media edits outside the app also count as unsaved project changes.
        hash_assets(&library, Path::new("."), &mut h);
        format!("{:016x}",h.finish())
    }
    /// The same things the fingerprint covers, one hash each, so the log can say
    /// what changed when Church Show is about to ask to save.
    fn signature_parts(&self) -> std::collections::BTreeMap<String, u64> {
        use std::hash::{Hash, Hasher};
        let hash = |f: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| { let mut h = std::collections::hash_map::DefaultHasher::new(); f(&mut h); h.finish() };
        let mut parts = std::collections::BTreeMap::new();
        let mut library = self.library_json();
        if let Some(o) = library.as_object_mut() {
            o.remove("active_media");
            for (k, v) in o.iter() {
                parts.insert(format!("library {k}"), hash(&|h| serde_json::to_vec(v).unwrap_or_default().hash(h)));
                parts.insert(format!("files in library {k}"), hash(&|h| hash_assets(v, Path::new("."), h)));
            }
        }
        let mut settings = crate::project::portable_settings(&serde_json::to_value(&*self.settings.lock().unwrap()).unwrap_or_default());
        if let Some(o) = settings.as_object_mut() {
            o.remove("volume");
            for (k, v) in o.iter() { parts.insert(format!("setting {k}"), hash(&|h| serde_json::to_vec(v).unwrap_or_default().hash(h))); }
        }
        let mut documents = self.own_presentations();
        documents.extend(library["service_clips"].as_array().into_iter().flatten().filter_map(|clip| clip["path"].as_str().map(PathBuf::from)));
        documents.extend(self.templates_json().iter().filter_map(|t| t["path"].as_str().map(PathBuf::from)));
        for list in crate::oplist::read_personal() { for item in list.items {
            if let Some(path) = item.src.strip_prefix("file:") { documents.push(path.into()); }
        } }
        for look in std::iter::once(&settings["main_look"]).chain(settings["outputs"].as_array().into_iter().flatten().map(|o| &o["look"])) {
            if let Some(path) = look.get("template").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) { documents.push(path.into()); }
        }
        documents.sort(); documents.dedup();
        for p in documents {
            parts.insert(format!("file {}", p.display()), hash(&|h| {
                let bytes = std::fs::read(&p).ok();
                bytes.hash(h);
                if let Some(doc) = bytes.as_deref().and_then(|b| churchshow::doc::Doc::from_bytes(b).ok()).and_then(|d| serde_json::to_value(d).ok()) {
                    hash_assets(&doc, p.parent().unwrap_or(Path::new(".")), h);
                }
            }));
        }
        parts.insert("bibles".into(), hash(&|h| if let Ok(files) = std::fs::read_dir(churchshow::bible::store_dir()) {
            let mut files: Vec<_> = files.flatten().map(|e| e.path()).collect(); files.sort();
            for p in files { p.hash(h); if let Ok(m) = p.metadata() { m.len().hash(h); m.modified().ok().hash(h); } }
        }));
        parts
    }

    /// Writes to the log what changed since the last save (once per different answer).
    fn log_unsaved(&self, saved: Option<&std::collections::BTreeMap<String, u64>>) {
        static LAST: Mutex<String> = Mutex::new(String::new());
        let what = match saved {
            None => "no record of the saved state yet (it appears after the next Save)".to_string(),
            Some(saved) => {
                let now = self.signature_parts();
                let mut changed: Vec<String> = now.iter().filter(|(k, v)| saved.get(*k) != Some(v)).map(|(k, _)| k.clone()).collect();
                changed.extend(saved.keys().filter(|k| !now.contains_key(*k)).map(|k| format!("{k} (gone)")));
                if changed.is_empty() { "nothing in the parts (an edit is open, or only the order changed)".into() } else { changed.join(", ") }
            }
        };
        let mut last = LAST.lock().unwrap();
        if *last != what {
            eprintln!("unsaved changes: {what}");
            *last = what;
        }
    }

    fn project_status(&self) -> serde_json::Value {
        let mut p = self.project.lock().unwrap();
        // Saved by 0.22 or earlier: if nothing changed since, keep it unchanged under
        // the new fingerprint (so updating doesn't ask to save).
        if p.saved_signature.as_ref().is_some_and(|s| !s.starts_with("v2:")) {
            let was_clean = p.saved_signature.as_deref() == Some(self.signature_of(true).as_str());
            p.saved_signature = was_clean.then(|| self.project_signature());
            if let Err(e) = p.store() { eprintln!("Project signature could not be stored: {e}"); }
        }
        let active = p.workspace.is_some();
        let dirty = self.edit.lock().unwrap().as_ref().is_some_and(|e|e.dirty)
            || (active && p.saved_signature.as_ref() != Some(&self.project_signature()));
        if dirty && !p.path.as_os_str().is_empty() { self.log_unsaved(p.saved_parts.as_ref()); }
        serde_json::json!({"path":p.path.to_str().filter(|s| !s.is_empty()), "name":p.path.file_name().map(|n| n.to_string_lossy().into_owned()), "dirty":dirty, "active":active})
    }
    fn export_presentation(&self, src: &str, path: Option<PathBuf>) -> anyhow::Result<serde_json::Value> {
        let mut doc = self.doc_for(src)?;
        // Slides in sections of their own are in files of their own: the export has all of them, in order.
        #[cfg(feature = "native-workspace")]
        {
            let files = self.native_presentation_files(src);
            if files.len() > 1 || files.first().is_some_and(|f| f != src) {
                let docs = files.iter().map(|f| self.doc_for(f)).collect::<anyhow::Result<Vec<_>>>()?;
                doc.join_slides(docs);
            }
        }
        let path = match path { Some(p) => p, None => match self.document_dialog(Some(format!("{}.bcog",doc.name)), "bcog")? { Some(p)=>p, None=>return Ok(serde_json::json!({"cancelled":true})) } };
        anyhow::ensure!(churchshow::doc::is_native_path(&path), "Presentations export as .bcog files");
        // Export is a copy, never a replacement of the working presentation.
        let source = src.strip_prefix("file:").map(Path::new);
        anyhow::ensure!(!source.is_some_and(|p| p == path || std::fs::canonicalize(p).ok().zip(std::fs::canonicalize(&path).ok()).is_some_and(|(a,b)|a==b)), "Choose a different location to export a copy");
        if let (Ok(parent), Ok(library)) = (std::fs::canonicalize(path.parent().unwrap_or(Path::new("."))), std::fs::canonicalize(self.lib_dir())) {
            anyhow::ensure!(!parent.starts_with(library), "Export to a location outside this project's working library");
        }
        doc.write_to(&path)?;
        Ok(serde_json::json!({"path":path,"name":doc.name}))
    }
    fn project_save(&self, path: Option<PathBuf>, as_new: bool, workspace: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let mut session = self.project.lock().unwrap();
        anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e| e.dirty), "Save the presentation edits before saving the project");
        let new_file = as_new || session.path.as_os_str().is_empty();
        let path = match path {
            Some(p) => { anyhow::ensure!(new_file || p == session.path, "Use Save As to choose a different file"); p }
            None if !new_file => session.path.clone(),
            None => match self.project_dialog(Some(session.path.file_name().and_then(|s| s.to_str()).unwrap_or("Untitled.finn").into()))? {
                Some(p) => p, None => return Ok(serde_json::json!({"cancelled":true})),
            }
        };
        let id = if new_file { churchshow::doc::new_id() } else { session.id.clone() };
        crate::project::save(&path, &id, self.project_input(workspace.clone())?, new_file, Some(self.places()))?;
        let workspace_state = workspace;
        crate::project::write_json(&churchshow::platform::app_dir().join("project-workspace.json"), &workspace_state)?;
        session.id = id; session.path = std::fs::canonicalize(&path)?;
        session.saved_signature = Some(self.project_signature()); session.saved_parts = Some(self.signature_parts()); session.store()?;
        let _ = self.proxy.send_event(Ev::ProjectTitle(path.file_name().unwrap_or_default().to_string_lossy().into_owned()));
        Ok(serde_json::json!({"path":session.path, "name":path.file_name().unwrap_or_default().to_string_lossy()}))
    }
    fn project_presentations(&self) -> anyhow::Result<Vec<PathBuf>> {
        let mut files = self.own_presentations();
        files.extend(listed_service_clips(&self.lib_dir())?);
        Ok(files)
    }

    /// Everything a project save packs.
    fn project_input(&self, workspace: serde_json::Value) -> anyhow::Result<crate::project::Input> {
        let visible = self.library_json();
        let mut bins = { let _g = BINS_LOCK.lock().unwrap(); read_bins() };
        for bin in visible["audio"].as_array().into_iter().flatten() { for item in bin["items"].as_array().into_iter().flatten() { if let Some(p) = item["path"].as_str().map(PathBuf::from) && !bins.audio.contains(&p) { bins.audio.push(p); } } }
        let bins = serde_json::to_value(bins)?;
        let settings = serde_json::to_value(&*self.settings.lock().unwrap())?;
        let bibles = std::fs::read_dir(churchshow::bible::store_dir()).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_file() && p.to_string_lossy().ends_with(".json.gz")).collect()).unwrap_or_default();
        Ok(crate::project::Input {
            presentations: self.project_presentations()?,
            themes: self.templates_json().iter().filter_map(|t| t["path"].as_str().map(PathBuf::from)).collect(),
            playlists: serde_json::to_value(crate::oplist::read_personal())?, bins,
            routes: serde_json::to_value(crate::routes::read())?, settings,
            layouts: serde_json::to_value(&*self.layouts.lock().unwrap())?, workspace, bibles,
        })
    }

    /// The folders linked projects use here. Pictures and videos live in the media
    /// folder you chose (or Documents/Church Show Library/Media), never in a
    /// temporary project folder.
    fn places(&self) -> crate::project::Places {
        let st = self.settings.lock().unwrap();
        let managed = churchshow::platform::app_dir().join("ProjectWorkspaces");
        let own = |f: &Option<String>| f.as_ref().map(PathBuf::from).filter(|p| !p.starts_with(&managed));
        let library = own(&st.presentations_folder).unwrap_or_else(churchshow::platform::default_library);
        // Pictures, videos and audio live in the library now; older projects may
        // still link into the media folder used before it.
        let old_media = Some(own(&st.media_folder).unwrap_or_else(|| churchshow::platform::default_library().join("Media")));
        let media = churchshow::platform::app_dir().join("Library").join("Media");
        crate::project::Places { media, library, old_media }
    }

    /// Exports the whole project as one self-contained .zip (videos included).
    /// The open project and its .finn file stay as they are.
    fn project_export_bundle(&self, workspace: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e| e.dirty), "Save the presentation edits first");
        let stem = self.project.lock().unwrap().path.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Church Show Project".into());
        let chosen = match workspace.get("path").and_then(|p| p.as_str()) { Some(p) => Some(PathBuf::from(p)), None => self.document_dialog(Some(format!("{stem}.zip")), "zip")? };
        let Some(path) = chosen else { return Ok(serde_json::json!({"cancelled":true})) };
        let workspace = workspace.get("workspace").cloned().unwrap_or(workspace);
        crate::project::save(&path, &churchshow::doc::new_id(), self.project_input(workspace)?, false, None)?;
        Ok(serde_json::json!({"path":path, "name":path.file_name().unwrap_or_default().to_string_lossy()}))
    }

    /// What saving now would leave out or stop on, plus fonts this computer doesn't have.
    /// `bundle`: checking for Export Bundle (everything must be there) instead of Save.
    fn project_check(&self, workspace: serde_json::Value, bundle: bool) -> anyhow::Result<serde_json::Value> {
        let dir = self.project.lock().unwrap().path.parent().map(Path::to_path_buf).filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| self.places().library);
        let linked = (!bundle).then(|| (dir, self.places()));
        let r = crate::project::check(self.project_input(workspace)?, linked)?;
        let missing_fonts = self.missing_fonts(r.fonts.iter());
        Ok(serde_json::json!({ "blocks": r.blocks(), "report": r, "missing_fonts": missing_fonts }))
    }

    /// Fonts in `names` that aren't installed (or built in) here.
    fn missing_fonts<'a>(&self, names: impl Iterator<Item = &'a String>) -> Vec<String> {
        let mut rend = self.renderer.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<String> = names.filter(|n| !n.trim().is_empty() && !rend.has_font(n)).cloned().collect();
        v.sort(); v.dedup(); v
    }

    /// `import`: a bundle (.zip) brought in as a new, untitled project.
    fn project_open(&self, path: &Path, import: bool) -> anyhow::Result<serde_json::Value> {
        anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e| e.dirty), "Save or revert presentation edits before opening a project");
        let app_dir = churchshow::platform::app_dir();
        let workspace = app_dir.join("ProjectWorkspaces").join(churchshow::doc::new_id());
        let mut m = crate::project::extract(path, &workspace, &self.places())?;
        if import {
            m.id = churchshow::doc::new_id();
        }
        let mut session = self.project.lock().unwrap();
        self.project_activate(if import { Path::new("") } else { path }, workspace, m, &mut session)
    }

    /// Points missing linked files at copies found in `folder` (by name, any depth).
    fn project_locate(&self, folder: &Path) -> anyhow::Result<serde_json::Value> {
        let missing = self.unresolved.lock().unwrap().clone();
        let mut found: HashMap<String, String> = HashMap::new();
        for old in &missing {
            let name = churchshow::media::file_name_any(old).to_string();
            if let Some(p) = crate::project::find_in(folder, &name) { found.insert(old.clone(), p.display().to_string()); }
        }
        if !found.is_empty() {
            let swap = |v: &mut serde_json::Value| replace_strings(v, &found);
            // Presentations in the working copy.
            for p in self.project_presentations()?.into_iter().chain(self.templates_json().iter().filter_map(|t| t["path"].as_str().map(PathBuf::from))) {
                if let Ok(d) = churchshow::doc::Doc::load(&p) {
                    let mut v = serde_json::to_value(&d)?; crate::project::swap_doc_paths(&mut v, &found);
                    let d2: churchshow::doc::Doc = serde_json::from_value(v)?;
                    if d2 != d { d2.write_to(&p)?; self.invalidate(&format!("file:{}", p.display())); }
                }
            }
            {
                let _g = BINS_LOCK.lock().unwrap();
                let mut b = serde_json::to_value(read_bins())?; swap(&mut b);
                crate::project::write_json(&bins_path(), &b)?;
            }
            crate::oplist::update_personal(|lists| {
                for l in lists.iter_mut() { for e in &mut l.items { if let Some(p) = e.src.strip_prefix("media:") && let Some(n) = found.get(p) { e.src = format!("media:{n}"); } } }
                Ok(())
            })?;
            *self.thumbs.lock().unwrap_or_else(|e| e.into_inner()) = Thumbs::default();
        }
        let left: Vec<String> = missing.into_iter().filter(|m| !found.contains_key(m)).collect();
        *self.unresolved.lock().unwrap() = left.clone();
        Ok(serde_json::json!({ "found": found.len(), "unresolved": left }))
    }
    fn project_new(&self) -> anyhow::Result<serde_json::Value> {
        let mut session = self.project.lock().unwrap();
        anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e|e.dirty), "Finish working edits first");
        let workspace = churchshow::platform::app_dir().join("ProjectWorkspaces").join(churchshow::doc::new_id());
        std::fs::create_dir_all(workspace.join("Library"))?;
        let m = crate::project::empty_manifest();
        self.project_activate(Path::new(""), workspace, m, &mut session)
    }
    fn project_close(&self) -> anyhow::Result<serde_json::Value> {
        let mut session = self.project.lock().unwrap();
        if session.workspace.is_none() {
            return Ok(serde_json::json!({"closed":false}));
        }
        let app_dir = churchshow::platform::app_dir();
        let updates = personal_workspace_updates(&app_dir)?;
        anyhow::ensure!(
            !self.edit.lock().unwrap().as_ref().is_some_and(|e| e.dirty)
                && session.saved_signature.as_ref() == Some(&self.project_signature()),
            "Save the project before closing it."
        );
        let settings = updates.iter().find(|(path, _)| path.file_name().is_some_and(|name| name == "settings.json"))
            .and_then(|(_, bytes)| bytes.as_deref())
            .map(serde_json::from_slice::<crate::settings::Settings>).transpose()?.unwrap_or_default();
        let workspace = updates[0].1.as_deref().map(serde_json::from_slice::<serde_json::Value>).transpose()?
            .unwrap_or_else(|| serde_json::json!({}));
        self.sync.with_workspace_switch(|| {
            let _bins_guard = BINS_LOCK.lock().unwrap();
            let mut rollback_succeeded = true;
            write_workspace_updates(&updates, &mut rollback_succeeded)?;
            *session = crate::project::Session::default();
            *self.settings.lock().unwrap() = settings.clone();
            Ok(())
        })?;
        if let Err(e) = crate::recovery::clear(&app_dir.join(PERSONAL_WORKSPACE)) {
            eprintln!("Personal workspace snapshot cleanup failed: {e}");
        }
        self.lan.set_enabled(settings.peers_on(), settings.computer_name.clone().unwrap_or_else(crate::lan::computer_name));
        self.lan.set_manual(settings.manual_peers);
        self.workspace_switched(String::new(), Vec::new());
        Ok(serde_json::json!({"closed":true,"workspace":workspace}))
    }

    fn workspace_switched(&self, title: String, unresolved: Vec<String>) {
        *self.edit.lock().unwrap() = None;
        *self.bible.lock().unwrap() = None;
        *self.thumbs.lock().unwrap_or_else(|e| e.into_inner()) = Thumbs::default();
        *self.unresolved.lock().unwrap() = unresolved;
        let _ = self.proxy.send_event(Ev::Output(false));
        let _ = self.proxy.send_event(Ev::ProjectOpened);
        let _ = self.proxy.send_event(Ev::Settings);
        let _ = self.proxy.send_event(Ev::ProjectTitle(title));
        self.sync.poke();
    }

    fn project_activate(&self, path: &Path, workspace: PathBuf, m: crate::project::Manifest, session: &mut crate::project::Session) -> anyhow::Result<serde_json::Value> {
        let app_dir = churchshow::platform::app_dir();
        let mut committed = false;
        let mut cleanup_staging = true;
        let result = (|| -> anyhow::Result<serde_json::Value> {
            let project_path = if path.as_os_str().is_empty() { PathBuf::new() } else { std::fs::canonicalize(path)? };
            anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e| e.dirty), "Save or revert presentation edits before opening a project");
            // Validate all restored state before switching the active workspace.
            let _: Bins = serde_json::from_value(m.bins.clone())?;
            let _: Vec<crate::oplist::List> = serde_json::from_value(m.playlists.clone())?;
            let _: HashMap<String, Vec<String>> = serde_json::from_value(m.routes.clone())?;
            // Panel sizes belong to this computer: a project doesn't change them.
            let _: std::collections::BTreeMap<String, PanelLayout> = serde_json::from_value(m.layouts.clone())?;
            let mut settings = self.settings.lock().unwrap().clone();
            let mut value = serde_json::to_value(&settings)?;
            if let Some(obj) = crate::project::portable_settings(&m.settings).as_object() { for (k, v) in obj { value[k] = v.clone(); } }
            value["presentations_folder"] = workspace.join("Library").display().to_string().into();
            // Pictures and videos stay in the real media folder; the project links to them.
            value["media_folder"] = self.places().media.display().to_string().into();
            settings = serde_json::from_value(value)?; settings.validate().map_err(anyhow::Error::msg)?;
            let values = [
                // If the app exits partway through the switch, the next sync must pause.
                (app_dir.join(PROJECT_SESSION), serde_json::to_value(crate::project::Session { id:m.id.clone(), path:project_path.clone(), workspace:Some(workspace.clone()), saved_signature:None, saved_parts:None })?),
                (app_dir.join("project-workspace.json"), m.workspace.clone()),
                (app_dir.join("playlists.json"), m.playlists.clone()), (app_dir.join("routes.json"), m.routes.clone()),
                (bins_path(), m.bins.clone()),
                (crate::settings::path(), serde_json::to_value(&settings)?),
                (app_dir.join("order.json"), serde_json::json!({OWN_LIB: m.presentations.iter().filter_map(|p| p.strip_prefix("Library/").filter(|name| !name.contains('/'))).collect::<Vec<_>>()})),
            ];
            let updates = values.into_iter().map(|(file, value)| {
                Ok((file, Some(serde_json::to_vec_pretty(&value)?)))
            }).collect::<anyhow::Result<Vec<_>>>()?;
            self.sync.with_workspace_switch(|| {
                let _bins_guard = BINS_LOCK.lock().unwrap();
                if session.workspace.is_none() {
                    snapshot_personal_workspace(&app_dir)?;
                }
                let recovery = app_dir.join("PreviousWorkspace");
                std::fs::create_dir_all(&recovery)?;
                for (file, _) in &updates {
                    if file.is_file() {
                        std::fs::copy(file, recovery.join(file.file_name().unwrap()))?;
                    }
                }
                write_workspace_updates(&updates, &mut cleanup_staging)
            })?;
            // The new on-disk workspace is now committed. Everything below must
            // retain it, including failures to refresh signatures or clean caches.
            committed = true;
            *self.settings.lock().unwrap() = settings;
            let previous = session.workspace.clone();
            *session = crate::project::Session { id:m.id, path:project_path.clone(), workspace:Some(workspace.clone()), saved_signature:None, saved_parts:None };
            session.saved_signature = if project_path.as_os_str().is_empty() { None } else { Some(self.project_signature()) };
            session.saved_parts = session.saved_signature.is_some().then(|| self.signature_parts());
            if let Err(err) = session.store() { eprintln!("Project signature could not be stored: {err}"); }
            let title = if project_path.as_os_str().is_empty() {
                "Untitled Project".into()
            } else {
                path.file_name().unwrap_or_default().to_string_lossy().into_owned()
            };
            self.workspace_switched(title, m.unresolved.clone());
            // Only managed extraction caches are replaced; original libraries and
            // saved .finn files are kept. Reopening does not accumulate duplicates.
            if let Some(old) = previous.filter(|p| p != &workspace && p.starts_with(app_dir.join("ProjectWorkspaces")))
                && !crate::recovery::needs_workspace(&crate::recovery::dir(), &old)
                    && let Err(err) = std::fs::remove_dir_all(&old) { eprintln!("Previous workspace cleanup failed for {}: {err}", old.display()); }
            Ok(serde_json::json!({"path":session.path,"name":m.name,"workspace":m.workspace,"missing_fonts":self.missing_fonts(m.fonts.iter()),"unresolved":m.unresolved}))
        })();
        if result.is_err() && !committed && cleanup_staging { let _ = std::fs::remove_dir_all(&workspace); }
        result
    }

    fn edit_revert(&self) -> Resp {
        match self.edit_revert_value() {
            Ok(v) => json(&v),
            Err((code, msg)) => error(code, msg),
        }
    }
    fn edit_revert_value(&self) -> Result<serde_json::Value, (u16, String)> {
        let mut g = self.edit.lock().unwrap();
        let Some(e) = g.as_mut() else { return Err((409, "nothing open for editing".into())) };
        Self::require_team_edit(&e.doc.path).map_err(|error| (403, error.to_string()))?;
        match churchshow::doc::DocFile::open(&e.doc.path.clone()) {
            Ok(d) => {
                e.doc = d;
                e.dirty = false;
                e.base = std::fs::read(&e.doc.path).unwrap_or_default();
                if let Err(err) = crate::recovery::clear(&e.journal) { eprintln!("Recovery cleanup: {err}"); }
                e.version += 1;
                e.thumbs.clear();
                e.steps = Default::default();
                Ok(Self::edit_doc_json(e))
            }
            Err(err) => Err((500, err.to_string())),
        }
    }
    /// Back to the presentation as it was last saved.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_revert(&self) -> anyhow::Result<serde_json::Value> {
        self.edit_revert_value().map_err(|(_, m)| anyhow::anyhow!(m))
    }
    /// Undo (or Redo) in Edit: the presentation as it was before (or after) the last change, and the slide that
    /// changed. None: nothing to undo.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_step(&self, redo: bool) -> anyhow::Result<Option<(serde_json::Value, String)>> {
        let mut g = self.edit.lock().unwrap();
        let e = g.as_mut().ok_or_else(|| anyhow::anyhow!("nothing open for editing"))?;
        Self::require_team_edit(&e.doc.path)?;
        let Some(cue) = e.steps.go(&mut e.doc.doc, redo) else { return Ok(None) };
        e.dirty = true;
        e.version += 1;
        e.thumbs.clear();
        crate::recovery::Draft { path: e.doc.path.clone(), base: e.base.clone(), doc: e.doc.doc.clone() }.store(&e.journal)?;
        Ok(Some((Self::edit_doc_json(e), cue)))
    }
    /// Edit was opened: Undo starts from here.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_edit_start_undo(&self) {
        if let Some(e) = self.edit.lock().unwrap().as_mut() {
            e.steps = Default::default();
        }
    }
    /// The font families slides can use.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_fonts(&self) -> Vec<String> {
        self.renderer.lock().unwrap_or_else(|e| e.into_inner()).font_families()
    }

    /// The installed font slides use for `name`: itself, or its look-alike (Arial for Helvetica Neue on Windows).
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_font_face(&self, name: &str) -> String {
        self.renderer.lock().unwrap_or_else(|e| e.into_inner()).font_face(name).unwrap_or_else(|| name.into())
    }

    /// Imports a file from disk (dragged in from Finder): presentations into the
    /// presentations folder, pictures/videos/audio into the media lists.
    fn import_path(&self, path: &Path, folder: &str) -> anyhow::Result<serde_json::Value> {
        let lower = path.to_string_lossy().to_lowercase();
        if lower.ends_with(".finn") {
            return Ok(serde_json::json!({"kind":"project_request", "path":path}));
        }
        if churchshow::doc::is_native_path(Path::new(&lower)) {
            let dest = match self.pres_restore(path) {
                Some(p) => p,
                None => self.pres_import(&path.display().to_string())?,
            };
            return Ok(serde_json::json!({ "kind": "presentation", "src": format!("file:{}", dest.display()), "path": dest.display().to_string(), "name": dest.file_stem().map(|s| s.to_string_lossy().into_owned()) }));
        }
        if lower.ends_with(".txt") {
            return self.import_song(path);
        }
        let (kind, dest) = self.add_media_path(path, folder, false)?;
        Ok(serde_json::json!({ "folder": folder, "kind": kind, "path": dest.display().to_string() }))
    }

    /// A picture, video, PDF or audio file into the Library and onto `folder` (audio onto Audio).
    /// Returns (kind, the library's path). `strict`: a folder that's gone is an error (otherwise the
    /// Library's own folder takes the file).
    fn add_media_path(&self, path: &Path, folder: &str, strict: bool) -> anyhow::Result<(&'static str, PathBuf)> {
        let kind = row_kind(path).ok_or_else(|| anyhow::anyhow!("Church Show can't use “{}”. Use a picture, video, PDF or audio file.", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))?;
        let dest = self.bring_media(path);
        let _guard = BINS_LOCK.lock().unwrap();
        let mut bins = read_bins();
        anyhow::ensure!(!strict || kind == "audio" || folder == "media" || bins.folders.iter().any(|f| f.id == folder), "That media folder isn't there any more. Pick another folder and try again.");
        let list = bins.list(kind == "audio", folder);
        if !list.contains(&dest) {
            list.push(dest.clone());
        }
        write_bins(&bins)?;
        Ok((kind, dest))
    }

    /// Imports dropped files on a background thread and tells the page when done.
    pub fn import_dropped(self: &Arc<Self>, paths: Vec<PathBuf>) {
        let ui = self.clone();
        let folder = { let _guard = BINS_LOCK.lock().unwrap(); read_bins().active };
        std::thread::spawn(move || {
            let mut results = Vec::new();
            for p in paths.iter().take(200) {
                match ui.import_path(p, &folder) {
                    Ok(v) => results.push(v),
                    Err(e) => results.push(serde_json::json!({ "error": e.to_string() })),
                }
            }
            *ui.last_import.lock().unwrap() = serde_json::json!(results);
            let _ = ui.proxy.send_event(Ev::Menu("imported".into()));
        });
    }

    /// A file dropped onto the window (sent as bytes): .bcog is added, pictures/videos/audio go to the media folder and the Media/Audio lists.
    fn upload(&self, name: &str, folder: &str, req: &mut Request) -> anyhow::Result<serde_json::Value> {
        let name: String = media::file_name(Path::new(name));
        anyhow::ensure!(!name.is_empty() && !name.starts_with('.'), "bad file name");
        let lower = name.to_lowercase();
        let stage = std::env::temp_dir().join(format!("op-upload-{}-{}", std::process::id(), churchshow::doc::new_id()));
        // However this ends (a dropped connection, a full disk), the staged copy goes.
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
                let _ = std::fs::remove_dir_all(self.0.with_extension("d"));
            }
        }
        let _cleanup = Cleanup(stage.clone());
        {
            let mut f = std::fs::File::create(&stage)?;
            let n = std::io::copy(&mut std::io::Read::take(req.as_reader(), 8 << 30), &mut f)?;
            anyhow::ensure!(n > 0, "the file was empty");
        }
        let result = (|| -> anyhow::Result<serde_json::Value> {
            if churchshow::doc::is_native_path(Path::new(&lower)) {
                let d = churchshow::doc::Doc::load(&stage)?;
                let dest = self.save_imported(d, None)?;
                return Ok(serde_json::json!({ "kind": "presentation", "path": dest.display().to_string(), "src": format!("file:{}", dest.display()), "name": dest.file_stem().map(|s| s.to_string_lossy().into_owned()) }));
            }
            if lower.ends_with(".txt") {
                let dir = stage.with_extension("d");
                std::fs::create_dir_all(&dir)?;
                let named = dir.join(&name);
                std::fs::rename(&stage, &named)?;
                let r = self.import_song(&named);
                let _ = std::fs::rename(&named, &stage);
                let _ = std::fs::remove_dir_all(&dir);
                return r;
            }
            let kind = row_kind(Path::new(&lower)).ok_or_else(|| anyhow::anyhow!("Church Show can't use “{name}”. Drop presentations (.bcog), lyrics (.txt), pictures, videos, PDFs or audio."))?;
            let stem = name.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or_else(|| name.clone());
            // Into the library, under its own name.
            let dir = stage.with_extension("d");
            std::fs::create_dir_all(&dir)?;
            let named = dir.join(&name);
            std::fs::rename(&stage, &named)?;
            let root = churchshow::platform::app_dir().join("Library");
            let kept = churchshow::library::stage_media(&root, &named).and_then(|s| self.with_library(|l| l.commit_media(s)));
            let _ = std::fs::rename(&named, &stage);
            let _ = std::fs::remove_dir_all(&dir);
            let dest = kept?;
            let _guard = BINS_LOCK.lock().unwrap();
            let mut bins = read_bins();
            let list = bins.list(kind == "audio", folder);
            if !list.contains(&dest) {
                list.push(dest.clone());
            }
            write_bins(&bins)?;
            Ok(serde_json::json!({ "folder": folder, "kind": kind, "path": dest.display().to_string(), "name": stem }))
        })();
        let _ = std::fs::remove_file(&stage);
        result
    }

    /// Writes an imported document into the presentations folder (media copied in). `from`: the folder it came from.
    fn save_imported(&self, mut d: churchshow::doc::Doc, from: Option<&Path>) -> anyhow::Result<PathBuf> {
        let (media, library) = { let st = self.settings.lock().unwrap(); (st.media_dir(), st.library_dir()) };
        let trusted: Vec<&Path> = [media.as_path(), &library].into_iter().chain(from).collect();
        d.try_map_media_paths(|path| {
            *path = self.bring_media(&imported_media(path, from, &trusted)).display().to_string();
            Ok(())
        })?;
        self.write_new_presentation(d)
    }

    fn write_new_presentation(&self, mut d: churchshow::doc::Doc) -> anyhow::Result<PathBuf> {
        static NEW_PRESENTATION: Mutex<()> = Mutex::new(());
        let dir = self.lib_dir();
        std::fs::create_dir_all(&dir)?;
        let _guard = NEW_PRESENTATION.lock().unwrap();
        let safe_name: String = d.name.chars().take(64).map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }
        }).collect();
        let dest = loop {
            let dest = churchshow::doc::free_path(&dir, &safe_name);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&dest) {
                Ok(_) => break dest,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        };
        d.id = churchshow::doc::new_id();
        d.name = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(d.name);
        if let Err(error) = d.write_to(&dest) {
            let _ = std::fs::remove_file(&dest);
            return Err(error);
        }
        self.sync.poke();
        Ok(dest)
    }

    /// Copies a Church Show presentation into the library (the original is untouched).
    fn pres_import(&self, pro: &str) -> anyhow::Result<PathBuf> {
        self.save_imported(crate::deck::doc_from_path(Path::new(pro))?, Path::new(pro).parent())
    }

    /// A new, empty Church Show presentation with one text slide.
    fn pres_blank(&self, name: &str, theme: Option<&str>) -> anyhow::Result<PathBuf> {
        let dir = self.lib_dir();
        let dest = churchshow::doc::free_path(&dir, name);
        let mut d = churchshow::doc::Doc::new(&dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let mut s = churchshow::doc::Slide::blank(d.size);
        s.boxes.push(churchshow::doc::TBox::new("Text", 160.0, 340.0, 1600.0, 400.0, Default::default(), "center"));
        s.boxes[0].paragraphs = vec![churchshow::doc::Para { align: "center".into(), runs: vec![churchshow::doc::Run { text: "Type here".into(), style: Default::default() }] }];
        d.slides.push(s);
        if let Some(t) = theme.filter(|t| !t.is_empty()) {
            let t = churchshow::doc::Doc::load(Path::new(t))?;
            churchshow::themes::apply(&mut d, &t)?;
        }
        d.write_to(&dest)?;
        self.sync.poke();
        Ok(dest)
    }

    fn bible(&self, abbrev: &str) -> anyhow::Result<Arc<churchshow::bible::Bible>> {
        let mut g = self.bible.lock().unwrap();
        if let Some(b) = g.as_ref().filter(|b| b.abbrev.eq_ignore_ascii_case(abbrev)) {
            return Ok(b.clone());
        }
        let b = churchshow::bible::load(abbrev)?;
        *g = Some(b.clone());
        Ok(b)
    }

    fn bible_import(&self) -> anyhow::Result<Vec<String>> {
        let Some(path) = churchshow::platform::choose_files("Choose a Bible file (.json, .xml, .zip or .gz):", false).into_iter().next() else {
            return Ok(vec![]);
        };
        let bibles = churchshow::bible::import_file(&path)?;
        let mut added = Vec::new();
        for b in &bibles {
            churchshow::bible::install(b)?;
            added.push(format!("{} ({})", b.name, b.abbrev));
        }
        *self.bible.lock().unwrap() = None;
        self.sync.poke();
        Ok(added)
    }

    /// Writes a scripture passage into the library as a new presentation (never overwriting).
    /// `name`: the new presentation's name (default: the reference).
    fn scripture_save(&self, spec: &crate::deck::ScriptureSpec, _library: &str, name: Option<&str>) -> anyhow::Result<PathBuf> {
        self.save_generated(crate::deck::scripture_doc(spec)?, name)
    }

    /// Bible verses or a song as a new presentation in the presentations list.
    fn save_generated(&self, mut d: churchshow::doc::Doc, name: Option<&str>) -> anyhow::Result<PathBuf> {
        let stem = match name.map(|n| n.trim().replace(['/', '\\', ':'], "_")).filter(|n| !n.is_empty()) {
            Some(n) => n.chars().take(120).collect(),
            None => churchshow::scripture::file_stem(&d),
        };
        let dest = churchshow::doc::free_path(&self.lib_dir(), &stem);
        d.name = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(d.name);
        d.write_to(&dest)?;
        self.sync.poke();
        Ok(dest)
    }

    /// After a playlist change: the live show re-reads routes, and cached playlist slides go.
    pub(crate) fn invalidate_team_lists(&self) {
        let mut thumbs = self.thumbs.lock().unwrap_or_else(|err| err.into_inner());
        thumbs.decks.retain(|key, _| !key.starts_with("op:") && !key.starts_with("lane:"));
        thumbs.forgot += 1;
        thumbs.pngs.retain(|key, _| !key.0.starts_with("op:") && !key.0.starts_with("lane:"));
    }

    /// Leave a journaled draft on disk if the current session can no longer see its file.
    pub(crate) fn close_revoked_editor(&self) -> bool {
        let mut edit = self.edit.lock().unwrap();
        if edit.as_ref().is_some_and(|e| !crate::teams::can_read_file(&e.doc.path)) {
            *edit = None;
            return true;
        }
        false
    }

    /// After this computer saved a change to playlists or services: the show, the pictures and sync hear about it.
    fn playlists_changed(&self) {
        self.sync.poke();
        let _ = self.proxy.send_event(Ev::Routes);
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        t.decks.retain(|k, _| !k.starts_with("op:"));
        t.forgot += 1;
        t.pngs.retain(|k, _| !k.0.starts_with("op:"));
    }

    fn playlist_change(&self, what: &str, r: PlaylistReq) -> anyhow::Result<serde_json::Value> {
        use crate::oplist::{self, Entry, List};
        let name = r.name.trim().to_string();
        oplist::update(|lists| {
            // `playlist` is a list's id (or, from older pages, its name).
            let idx = |lists: &Vec<List>, key: &str| oplist::position(lists, key);
            match what {
                "create" => {
                    anyhow::ensure!(!name.is_empty() && name.len() <= 80, "give the playlist a name");
                    lists.push(List { id: churchshow::doc::new_id(), name: name.clone(), ..Default::default() });
                }
                "rename" => {
                    anyhow::ensure!(!name.is_empty() && name.len() <= 80, "give the playlist a name");
                    let i = idx(lists, &r.playlist)?;
                    lists[i].name = name;
                }
                "to_section" => {
                    let i = idx(lists, &r.playlist)?;
                    lists[i].move_to_section(r.index, &name)?;
                }
                "delete" => {
                    let i = idx(lists, &r.playlist)?;
                    lists.remove(i);
                }
                "add" => {
                    anyhow::ensure!(!r.src.is_empty() && !r.src.starts_with("op:"), "can't add a playlist to a playlist");
                    let i = idx(lists, &r.playlist)?;
                    lists[i].add(Entry::new(&name, &r.src));
                }
                "insert" => {
                    anyhow::ensure!(!r.src.is_empty() && !r.src.starts_with("op:"), "can't add a playlist to a playlist");
                    let i = idx(lists, &r.playlist)?;
                    let at = r.to.unwrap_or(usize::MAX).min(lists[i].items.len());
                    lists[i].items.insert(at, Entry::new(&name, &r.src));
                }
                "update" => {
                    anyhow::ensure!(!r.src.is_empty() && !r.src.starts_with("op:"), "can't add a playlist to a playlist");
                    let i = idx(lists, &r.playlist)?;
                    anyhow::ensure!(r.index < lists[i].items.len(), "no such item");
                    let it = &mut lists[i].items[r.index];
                    if !name.is_empty() {
                        it.name = name.clone();
                    }
                    it.src = r.src.clone();
                }
                "rename_item" => {
                    // A group's own name in this service or playlist (the library keeps its name).
                    anyhow::ensure!(!name.is_empty() && name.chars().count() <= 120, "give the group a name");
                    let i = idx(lists, &r.playlist)?;
                    anyhow::ensure!(r.index < lists[i].items.len(), "no such item");
                    lists[i].items[r.index].name = name.clone();
                }
                "screens" => {
                    let i = idx(lists, &r.playlist)?;
                    anyhow::ensure!(r.index < lists[i].items.len(), "no such item");
                    lists[i].items[r.index].screens = r.screens.clone();
                }
                "remove" => {
                    let i = idx(lists, &r.playlist)?;
                    anyhow::ensure!(r.index < lists[i].items.len(), "no such item");
                    lists[i].items.remove(r.index);
                }
                "move" if r.to.is_some() => {
                    // Drag to a position: `to` is the gap index before removal (0..=len).
                    let i = idx(lists, &r.playlist)?;
                    let n = lists[i].items.len();
                    anyhow::ensure!(r.index < n, "no such item");
                    let mut to = r.to.unwrap().min(n);
                    let item = lists[i].items.remove(r.index);
                    if to > r.index {
                        to -= 1;
                    }
                    lists[i].items.insert(to, item);
                }
                "move" => {
                    let i = idx(lists, &r.playlist)?;
                    let j = r.index as isize + r.delta.signum();
                    anyhow::ensure!(r.index < lists[i].items.len() && j >= 0 && (j as usize) < lists[i].items.len(), "can't move further");
                    lists[i].items.swap(r.index, j as usize);
                }
                _ => anyhow::bail!("not found"),
            }
            Ok(serde_json::json!({}))
        })
    }

    /// A small HTTP request to another computer's remote service (LAN only, short timeouts).
    fn peer_request(&self, id: &str, method: &str, path: &str, pin: Option<&str>) -> anyhow::Result<(u16, Vec<u8>)> {
        use std::io::{Read, Write};
        let (ip, port) = self.lan.peer_remote(id).ok_or_else(|| anyhow::anyhow!("that computer isn't sharing its playlists right now"))?;
        let addr = std::net::SocketAddr::new(ip, port);
        let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let pin_h = pin.map(|p| format!("X-PIN: {}\r\n", p.replace(['\r', '\n'], ""))).unwrap_or_default();
        write!(s, "{method} {path} HTTP/1.0\r\nHost: {addr}\r\n{pin_h}Content-Length: 0\r\nConnection: close\r\n\r\n")?;
        let mut buf = Vec::new();
        s.take(8 * 1024 * 1024).read_to_end(&mut buf)?;
        let split = buf.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| anyhow::anyhow!("bad reply"))?;
        let head = String::from_utf8_lossy(&buf[..split]).to_string();
        let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(500);
        Ok((code, buf[split + 4..].to_vec()))
    }

    /// Puts a picture/video on a Church Show presentation: a new slide, or (with
    /// `cue`) as an existing slide's background. Saved right away (with a backup).
    fn pres_media(&self, pres: &str, media: &str, cue: Option<&str>) -> anyhow::Result<()> {
        Self::require_team_edit(Path::new(pres))?;
        let media_path = Path::new(media);
        let kind = MediaKind::of_path(media_path).ok_or_else(|| anyhow::anyhow!("that isn't a picture or video"))?;
        anyhow::ensure!(kind != MediaKind::Audio, "audio can't be a slide background — add it to a playlist instead");
        anyhow::ensure!(churchshow::doc::is_native_path(Path::new(pres)), "Church Show can only change its own presentations (.bcog).");
        let src = format!("file:{pres}");
        {
            let g = self.edit.lock().unwrap();
            if let Some(e) = g.as_ref().filter(|e| e.src == src && e.dirty) {
                anyhow::bail!("“{}” has unsaved edits — save or revert them first", e.doc.doc.name);
            }
        }
        crate::trail::mark("checking Edit");
        let media_path = &self.bring_media(media_path);
        crate::trail::mark("bringing the picture in");
        let mut f = churchshow::doc::DocFile::open(Path::new(pres))?;
        crate::trail::mark("opening the copy");
        match cue {
            Some(c) => f.doc.set_slide_media(c, media_path, kind)?,
            None => {
                f.doc.add_media_slide(media_path, kind);
            }
        }
        Self::save_presentation_file(&mut f)?;
        {
            let mut g = self.edit.lock().unwrap();
            if g.as_ref().is_some_and(|e| e.src == src) {
                *g = None;
            }
        }
        self.presentation_saved(src);
        Ok(())
    }

    /// Adds Bible verses (as their own slides) to the end of a presentation that
    /// isn't open in the editor.
    /// Adds Bible verses or a song (`what`, a "scripture:"/"song:" source) as their
    /// own slides to a presentation that isn't open in the editor.
    fn pres_add_source(&self, pres: &str, what: &str, after: Option<&str>) -> anyhow::Result<usize> {
        Self::require_team_edit(Path::new(pres))?;
        anyhow::ensure!(churchshow::doc::is_native_path(Path::new(pres)), "Church Show can only change its own presentations (.bcog).");
        let src = format!("file:{pres}");
        anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e| e.src == src), "that presentation is open in Edit — add it there");
        let verses = crate::deck::generated_doc(what)?;
        let mut f = churchshow::doc::DocFile::open(Path::new(pres))?;
        let n = f.doc.insert_slides_from(&verses, after.filter(|a| !a.is_empty()))?.len();
        Self::save_presentation_file(&mut f)?;
        self.presentation_saved(src);
        Ok(n)
    }

    /// Opens a Church Show presentation to change its slides straight on disk (dragging
    /// slides, dropping pictures). Refused while Edit holds unsaved changes to it.
    #[cfg(feature = "native-workspace")]
    fn pres_file(&self, pres: &str) -> anyhow::Result<churchshow::doc::DocFile> {
        Self::require_team_edit(Path::new(pres))?;
        anyhow::ensure!(churchshow::doc::is_native_path(Path::new(pres)), "Church Show can only change its own presentations (.bcog).");
        let src = format!("file:{pres}");
        if let Some(e) = self.edit.lock().unwrap().as_ref().filter(|e| e.src == src && e.dirty) {
            anyhow::bail!("“{}” has unsaved edits — save or revert them in Edit first", e.doc.doc.name);
        }
        crate::trail::mark("checking Edit");
        let file = churchshow::doc::DocFile::open(Path::new(pres));
        crate::trail::mark("opening the copy");
        file
    }

    /// Saves what `pres_file` opened (with a backup) and tells the screens and lists.
    #[cfg(feature = "native-workspace")]
    fn pres_file_saved(&self, mut f: churchshow::doc::DocFile) -> anyhow::Result<()> {
        let src = format!("file:{}", f.path.display());
        Self::save_presentation_file(&mut f)?;
        {
            let mut g = self.edit.lock().unwrap();
            if g.as_ref().is_some_and(|e| e.src == src) {
                *g = None;
            }
        }
        self.presentation_saved(src);
        Ok(())
    }

    /// An AI assistant's change to one slide's words (the first box with words, or the only box).
    /// Refused while the presentation is open in Edit, so nothing typed there is lost.
    #[cfg(feature = "native-workspace")]
    pub(crate) fn native_set_slide_text(&self, pres: &str, cue: &str, text: &str) -> anyhow::Result<()> {
        let src = format!("file:{pres}");
        anyhow::ensure!(!self.edit.lock().unwrap().as_ref().is_some_and(|e| e.src == src), "it's open in Edit in Church Show. Close Edit there, then try again");
        let mut f = self.pres_file(pres)?;
        let slide = f.doc.slides.iter().find(|s| s.id == cue).ok_or_else(|| anyhow::anyhow!("that slide isn't there any more"))?;
        let b = slide
            .boxes
            .iter()
            .position(|b| !b.text().trim().is_empty())
            .or_else(|| (slide.boxes.len() == 1).then_some(0))
            .ok_or_else(|| anyhow::anyhow!("that slide has no words to change (it's a picture or video)"))?;
        f.doc.set_text(cue, b, text)?;
        self.pres_file_saved(f)
    }

    /// Moves slides (`moved`, by id) as a block before or after slide `target`. Returns the
    /// order they were in (for Undo), or None when nothing changed.
    #[cfg(feature = "native-workspace")]
    fn pres_move_slides(&self, pres: &str, moved: &[String], target: &str, after: bool) -> anyhow::Result<Option<Vec<String>>> {
        let mut f = self.pres_file(pres)?;
        let before: Vec<String> = f.doc.slides.iter().map(|s| s.id.clone()).collect();
        let order = churchshow::doc::block_move(&before, moved, target, after)?;
        if order == before {
            return Ok(None);
        }
        f.doc.set_order(&order)?;
        self.pres_file_saved(f)?;
        Ok(Some(before))
    }

    /// Puts a presentation's slides back in `order` (Undo of a move).
    #[cfg(feature = "native-workspace")]
    fn pres_set_order(&self, pres: &str, order: &[String]) -> anyhow::Result<()> {
        let mut f = self.pres_file(pres)?;
        f.doc.set_order(order)?;
        self.pres_file_saved(f)
    }

    /// Copies slides `cues` of presentation `from` to the end of `pres`. Returns the new slides' ids.
    #[cfg(feature = "native-workspace")]
    fn pres_copy_slides(&self, pres: &str, from: &str, cues: &[String]) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(pres != from, "that's the same presentation");
        let mut sub = churchshow::doc::Doc::load(Path::new(from))?;
        sub.slides.retain(|s| cues.contains(&s.id));
        anyhow::ensure!(!sub.slides.is_empty(), "those slides are gone");
        let mut f = self.pres_file(pres)?;
        let ids = f.doc.insert_slides_from(&sub, None)?;
        self.pres_file_saved(f)?;
        Ok(ids)
    }

    /// Changes a presentation's slides straight on disk (`change` edits its description). Returns the
    /// presentation as it was and as it is now, so the change can be undone and done again with
    /// `pres_replace`, and whatever `change` returned.
    #[cfg(feature = "native-workspace")]
    fn pres_change<R>(&self, pres: &str, change: impl FnOnce(&mut churchshow::doc::Doc) -> anyhow::Result<R>) -> anyhow::Result<(churchshow::doc::Doc, churchshow::doc::Doc, R)> {
        let mut f = self.pres_file(pres)?;
        let before = f.doc.clone();
        let result = change(&mut f.doc)?;
        let after = f.doc.clone();
        self.pres_file_saved(f)?;
        Ok((before, after, result))
    }

    /// Puts a presentation back as it was (Undo or Redo of `pres_change`), but only if the file is
    /// still exactly `expect` (what that change left, or found); else `ChangedSince`, and nothing is written.
    #[cfg(feature = "native-workspace")]
    fn pres_replace(&self, pres: &str, doc: &churchshow::doc::Doc, expect: &churchshow::doc::Doc) -> anyhow::Result<()> {
        let mut f = self.pres_file(pres)?;
        put_back(&mut f.doc, doc, expect)?;
        self.pres_file_saved(f)
    }

    /// Takes slides (by id) out of a presentation (Undo of a copy or of added pictures).
    #[cfg(feature = "native-workspace")]
    fn pres_delete_slides(&self, pres: &str, ids: &[String]) -> anyhow::Result<()> {
        let mut f = self.pres_file(pres)?;
        for id in ids {
            f.doc.delete(id)?;
        }
        self.pres_file_saved(f)
    }

    /// One new slide for each picture or video, in order, at the end of a presentation.
    /// Returns the new slides' ids.
    #[cfg(feature = "native-workspace")]
    fn pres_media_slides(&self, pres: &str, media: &[String]) -> anyhow::Result<Vec<String>> {
        let mut kinds = Vec::new();
        for m in media {
            let kind = MediaKind::of_path(Path::new(m)).ok_or_else(|| anyhow::anyhow!("that isn't a picture or video"))?;
            anyhow::ensure!(kind != MediaKind::Audio, "audio can't be a slide — add it to a playlist instead");
            kinds.push(kind);
        }
        let mut f = self.pres_file(pres)?;
        let mut ids = Vec::new();
        for (m, kind) in media.iter().zip(kinds) {
            ids.push(f.doc.add_media_slide(&self.bring_media(Path::new(m)), kind));
        }
        self.pres_file_saved(f)?;
        Ok(ids)
    }

    /// A new Church Show presentation with one slide showing a picture/video,
    /// placed at `index` in the Presentations list.
    /// Slides for a file: one for a picture or video, one picture per page for a PDF.
    fn add_media_slides(&self, d: &mut churchshow::doc::Doc, media: &Path) -> anyhow::Result<()> {
        if churchshow::pdfpages::is_pdf(media) {
            for page in crate::deck::pdf_pages(media)? {
                d.add_media_slide(&self.bring_media(&page), MediaKind::Image);
            }
            return Ok(());
        }
        let kind = MediaKind::of_path(media).ok_or_else(|| anyhow::anyhow!("that isn't a picture, video or PDF"))?;
        anyhow::ensure!(kind != MediaKind::Audio, "audio can't be a slide. Add it to a playlist instead.");
        d.add_media_slide(&self.bring_media(media), kind);
        Ok(())
    }

    fn pres_from_media(&self, media: &str, _library: &str, index: Option<usize>) -> anyhow::Result<PathBuf> {
        let media_path = Path::new(media);
        let stem = media_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Media".into());
        let dir = self.lib_dir();
        let path = churchshow::doc::free_path(&dir, &stem);
        let mut d = churchshow::doc::Doc::new(&path.file_stem().unwrap().to_string_lossy());
        self.add_media_slides(&mut d, media_path)?;
        d.write_to(&path)?;
        if let Some(i) = index {
            let files = self.own_presentations();
            crate::routes::order::insert(OWN_LIB, files, &path, i)?;
        }
        self.sync.poke();
        Ok(path)
    }

    /// Takes a presentation out of the app. The file is left where it is (nothing is
    /// deleted or moved); Import or a Finder drop of it brings it back.
    fn pres_remove(&self, pres: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!crate::teams::is_cache_path(Path::new(pres)), "Remove this presentation from the service instead.");
        let src = format!("file:{pres}");
        self.close_saved_edit(&src)?;
        let key = path_key(Path::new(pres));
        update_removed(|list| if !list.contains(&key) { list.push(key) })?;
        self.sync.poke();
        self.invalidate(&src);
        let _ = self.proxy.send_event(Ev::Removed(src));
        Ok(())
    }

    /// Undo for Remove: shows the presentation in the library again.
    fn pres_unremove(&self, pres: &str) -> anyhow::Result<()> {
        let key = path_key(Path::new(pres));
        update_removed(|list| list.retain(|k| k != &key))?;
        self.sync.poke();
        self.invalidate(&format!("file:{pres}"));
        Ok(())
    }

    /// Brings back a removed presentation, or finds one that's already in the
    /// presentations folder (so importing it doesn't make a copy).
    fn pres_restore(&self, path: &Path) -> Option<PathBuf> {
        let key = path_key(path);
        let lib = std::fs::canonicalize(self.lib_dir()).ok()?;
        let in_lib = Path::new(&key).parent() == Some(lib.as_path()) && churchshow::doc::is_native_path(Path::new(&key));
        let was_removed = update_removed(|list| {
            let was = list.contains(&key);
            list.retain(|k| k != &key);
            was
        })
        .unwrap_or(false);
        if was_removed {
            self.sync.poke();
        }
        (in_lib || was_removed).then(|| path.to_path_buf()).filter(|p| p.exists())
    }


    fn send(&self, ev: Ev) -> Resp {
        if self.proxy.send_event(ev).is_ok() {
            json(&serde_json::json!({}))
        } else {
            error(503, "the show has stopped")
        }
    }

    fn handle(&self, mut req: Request) {
        let url = req.url().to_string();
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        let method = req.method().clone();
        // Fonts for the page (Noto Sans, OFL; Material Icons, Apache-2.0), built into the app.
        if let Some(name) = path.strip_prefix("/fonts/") {
            let data: Option<&'static [u8]> = match name {
                "noto-sans-latin-400.woff2" => Some(include_bytes!("web/fonts/noto-sans-latin-400.woff2")),
                "noto-sans-latin-700.woff2" => Some(include_bytes!("web/fonts/noto-sans-latin-700.woff2")),
                "noto-sans-latin-ext-400.woff2" => Some(include_bytes!("web/fonts/noto-sans-latin-ext-400.woff2")),
                "noto-sans-latin-ext-700.woff2" => Some(include_bytes!("web/fonts/noto-sans-latin-ext-700.woff2")),
                "material-icons.woff2" => Some(include_bytes!("web/fonts/material-icons.woff2")),
                _ => None,
            };
            let r = match data {
                Some(d) => Response::from_data(d.to_vec())
                    .with_header(header("Content-Type", "font/woff2"))
                    .with_header(header("Cache-Control", "max-age=31536000")),
                None => Response::from_data(Vec::new()).with_status_code(404),
            };
            let _ = req.respond(r);
            return;
        }
        if path == "/" && method == Method::Get {
            let r = Response::from_data(PAGE.as_bytes().to_vec())
                .with_header(header("Content-Type", "text/html; charset=utf-8"))
                .with_header(header("Cache-Control", "no-store"));
            let _ = req.respond(r);
            return;
        }
        let header_token = req.headers().iter().find(|h| h.field.equiv("X-Token")).map(|h| h.value.as_str().to_string());
        if header_token.or_else(|| query_param(query, "t")).as_deref() != Some(self.token.as_str()) {
            let _ = req.respond(error(403, "missing or wrong session token"));
            return;
        }
        let q = |k: &str| query_param(query, k);
        let resp: Resp = match (method, path) {
            (Method::Get, "/api/state") => {
                let since: u64 = q("since").and_then(|s| s.parse().ok()).unwrap_or(0);
                let mut st = self.state.lock().unwrap();
                if st.0 <= since {
                    st = self.state_cv.wait_timeout(st, Duration::from_secs(25)).unwrap().0;
                }
                json(&st.1)
            }
            (Method::Get, "/api/recovery") => json(&self.edit.lock().unwrap().as_ref()
                .filter(|e| crate::teams::can_read_file(&e.doc.path)).map(Self::edit_doc_json)),
            (Method::Post, "/api/pres/export") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.export_presentation(v["src"].as_str().unwrap_or(""),v["path"].as_str().map(PathBuf::from)) { Ok(v)=>json(&v), Err(e)=>error(409,e) }, Err(e)=>e,
            },
            (Method::Post, "/api/project/close") => match self.project_close() {
                Ok(v) => json(&v),
                Err(e) => error(409, e),
            },
            (Method::Post, "/api/project/new") => match self.project_new() { Ok(v)=>json(&v), Err(e)=>error(409,e) },
            (Method::Post, "/api/project/workspace") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match crate::project::write_json(&churchshow::platform::app_dir().join("project-workspace.json"), &v) { Ok(())=>json(&v), Err(e)=>error(500,e) }, Err(e)=>e,
            },
            (Method::Get, "/api/project") => {
                let mut p = self.project_status();
                p["recovery"] = self.recovery_notice.lock().unwrap().take().map(|n| n.text()).into();
                json(&p)
            }
            (Method::Post, "/api/project/save") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.project_save(v["path"].as_str().map(PathBuf::from), v["as_new"].as_bool().unwrap_or(false), v["workspace"].clone()) { Ok(v) => json(&v), Err(e) => error(409,e) },
                Err(e) => e,
            },
            (Method::Post, "/api/project/check") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.project_check(v["workspace"].clone(), v["bundle"].as_bool().unwrap_or(false)) { Ok(v) => json(&v), Err(e) => error(409,e) },
                Err(e) => e,
            },
            (Method::Post, "/api/project/export_bundle") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.project_export_bundle(if v.get("path").is_some() { v.clone() } else { v["workspace"].clone() }) { Ok(v) => json(&v), Err(e) => error(409,e) },
                Err(e) => e,
            },
            (Method::Post, "/api/project/import_bundle") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let path = match v["path"].as_str() { Some(p) => Ok(Some(PathBuf::from(p))), None => self.document_dialog(None, "zip") };
                    match path { Ok(Some(p)) => match self.project_open(&p, true) { Ok(v) => json(&v), Err(e) => error(409,e) }, Ok(None) => json(&serde_json::json!({"cancelled":true})), Err(e) => error(500,e) }
                }
                Err(e) => e,
            },
            (Method::Post, "/api/project/locate") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match v["folder"].as_str() {
                    Some(f) => match self.project_locate(Path::new(f)) { Ok(v) => json(&v), Err(e) => error(500,e) },
                    None => error(400, "no folder"),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/project/open") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let path = match v["path"].as_str() { Some(p) => Ok(Some(PathBuf::from(p))), None => self.project_dialog(None) };
                    match path { Ok(Some(p)) => match self.project_open(&p, false) { Ok(v) => json(&v), Err(e) => error(409,e) }, Ok(None) => json(&serde_json::json!({"cancelled":true})), Err(e) => error(500,e) }
                }
                Err(e) => e,
            },
            (Method::Get, "/api/library") => json(&self.library_json()),
            (Method::Get, "/api/deck") => match q("src").map(|s| self.deck_json(&s)) {
                Some(Ok(v)) => json(&v),
                Some(Err(e)) => error(404, e),
                None => error(400, "src needed"),
            },
            (Method::Get, "/thumb") => {
                let (src, i, w) = (q("src"), q("i").and_then(|s| s.parse().ok()), q("w").and_then(|s| s.parse().ok()));
                match (src, i) {
                    (Some(src), Some(i)) => match self.thumb(&src, i, w.unwrap_or(320)) {
                        Ok(b) => png((*b).clone(), true),
                        Err(e) => error(404, e),
                    },
                    _ => error(400, "src and i needed"),
                }
            }
            (Method::Get, "/media-thumb") => {
                let w = q("w").and_then(|s| s.parse().ok()).unwrap_or(240);
                match q("path").and_then(|p| self.media_thumb(Path::new(&p), w)) {
                    Some(b) => png(b, true),
                    None => error(404, "no picture"),
                }
            }
            (Method::Get, "/live") => {
                let since: u64 = q("since").and_then(|s| s.parse().ok()).unwrap_or(0);
                let mut p = self.preview.lock().unwrap();
                if p.0 <= since {
                    p = self.preview_cv.wait_timeout(p, Duration::from_secs(5)).unwrap().0;
                }
                let (v, img) = (p.0, p.1.clone());
                drop(p);
                match img.and_then(|i| i.png_bytes().ok()) {
                    Some(b) => png(b, false).with_header(header("X-Version", &v.to_string())),
                    None => Response::from_data(Vec::new()).with_status_code(204).with_header(header("X-Version", &v.to_string())),
                }
            }
            (Method::Post, "/api/cmd") => match body::<CmdReq>(&mut req) {
                Ok(r) => match crate::remote::parse_cmd_name(&r.cmd, r.n) {
                    Some(c) => self.send(Ev::Cmd(c)),
                    None => error(400, format!("unknown command {}", r.cmd)),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/open") => match body::<OpenReq>(&mut req) {
                Ok(r) => self.send(Ev::Open { src: r.src, slide: r.slide }),
                Err(e) => e,
            },
            (Method::Post, "/api/media") => match body::<MediaReq>(&mut req) {
                Ok(r) => {
                    let path = PathBuf::from(&r.path);
                    match MediaKind::of_path(&path) {
                        Some(kind) => self.send(Ev::Media { path, kind }),
                        None => error(400, "not a media file"),
                    }
                }
                Err(e) => e,
            },
            (Method::Post, "/api/quit") => match body::<serde_json::Value>(&mut req) {
                Ok(v) if v["seen"].as_bool() == Some(true) => self.send(Ev::QuitSeen),
                Ok(v) => self.send(Ev::QuitDecision(v["ok"].as_bool().unwrap_or(false))),
                Err(e) => e,
            },
            (Method::Post, "/api/output") => match body::<OnReq>(&mut req) {
                Ok(r) => self.send(Ev::Output(r.on)),
                Err(e) => e,
            },
            (Method::Post, "/api/stage") => match body::<OnReq>(&mut req) {
                Ok(r) => self.send(Ev::Stage(r.on)),
                Err(e) => e,
            },
            (Method::Post, "/api/remote") => self.send(Ev::Remote),
            // The old web workspace's update window.
            (Method::Get, "/api/update") => json(&self.updater.json(self.live())),
            (Method::Post, "/api/update/check") => {
                self.updater.check(true);
                json(&self.updater.json(self.live()))
            }
            (Method::Post, "/api/update/install") => {
                #[derive(serde::Deserialize, Default)]
                struct Req {
                    #[serde(default)]
                    when: String,
                }
                let r = body::<Req>(&mut req).unwrap_or_default();
                self.updater.install(if r.when == "quit" { crate::updates::When::OnQuit } else { crate::updates::When::Now });
                json(&self.updater.json(self.live()))
            }
            (Method::Post, "/api/update/cancel") => {
                self.updater.cancel();
                json(&self.updater.json(self.live()))
            }
            (Method::Post, "/api/update/retry") => {
                self.updater.retry();
                json(&self.updater.json(self.live()))
            }
            (Method::Post, "/api/update/skip") => {
                self.updater.skip();
                json(&self.updater.json(self.live()))
            }
            (Method::Post, "/api/update/dismiss") => {
                self.updater.dismiss();
                json(&self.updater.json(self.live()))
            }
            (Method::Get, "/api/about") => json(&serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "label": churchshow::version_label(),
                "changelog": churchshow::CHANGELOG,
            })),
            (Method::Get, "/api/layout") => json(&*self.layouts.lock().unwrap()),
            (Method::Post, "/api/layout") => match body::<PanelLayoutReq>(&mut req) {
                Ok(r) => {
                    let sizes = &r.layout;
                    let valid = matches!(r.mode.as_str(), "show" | "edit")
                        && [sizes.left, sizes.right, sizes.bottom].iter().all(|v| v.is_finite() && (100.0..=8192.0).contains(v));
                    if !valid {
                        error(422, "invalid panel sizes")
                    } else {
                        match self.set_layout(r.mode, r.layout) {
                            Ok(all) => json(&all),
                            Err(e) => error(500, e),
                        }
                    }
                }
                Err(e) => e,
            },
            (Method::Get, "/api/settings") => json(&serde_json::json!({
                "settings": *self.settings.lock().unwrap(),
                "path": crate::settings::path().display().to_string(),
                "mac_name": crate::lan::computer_name(),
                "library_dir": self.settings.lock().unwrap().library_dir().display().to_string(),
                "media_dir": self.settings.lock().unwrap().media_dir().display().to_string(),
                "store_dir": churchshow::platform::app_dir().join("Library").display().to_string(),
            })),
            (Method::Post, "/api/settings") => match body::<crate::settings::Settings>(&mut req) {
                Ok(new) => match self.settings_save(new) {
                    Ok((new, restart)) => json(&serde_json::json!({ "settings": new, "restart": restart })),
                    Err((code, msg)) => error(code, msg),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/choose_folder") => {
                let prompt = body::<serde_json::Value>(&mut req).ok().and_then(|v| v["prompt"].as_str().map(str::to_string))
                    .unwrap_or_else(|| "Choose a folder:".into());
                match churchshow::platform::choose_folder(&prompt) {
                    Some(p) => json(&serde_json::json!({ "path": p.display().to_string() })),
                    None => json(&serde_json::json!({ "path": null })),
                }
            }
            (Method::Get, "/api/bibles") => json(&churchshow::bible::list()),
            (Method::Post, "/api/bibles/import") => match self.bible_import() {
                Ok(added) => json(&serde_json::json!({ "added": added, "bibles": churchshow::bible::list() })),
                Err(e) => error(422, format!("Couldn't import that Bible: {e}")),
            },
            (Method::Post, "/api/bibles/remove") => match body::<AbbrevReq>(&mut req) {
                Ok(r) => match churchshow::bible::uninstall(&r.abbrev) {
                    Ok(()) => {
                        *self.bible.lock().unwrap() = None;
                        self.sync.poke();
                        json(&churchshow::bible::list())
                    }
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Get, "/api/bible/books") => match self.bible(&q("bible").unwrap_or_else(|| "KJV".into())) {
                Ok(b) => json(&b.books.iter().map(|bk| serde_json::json!({
                    "name": bk.name,
                    "chapters": bk.chapters.iter().map(|c| c.len()).collect::<Vec<_>>(),
                })).collect::<Vec<_>>()),
                Err(e) => error(404, e),
            },
            (Method::Get, "/api/bible/suggest") => match self.bible(&q("bible").unwrap_or_else(|| "KJV".into())) {
                Ok(b) => json(&churchshow::bible::suggest(&b, &q("q").unwrap_or_default(), 8)),
                Err(e) => error(404, e),
            },
            (Method::Get, "/api/bible/lookup") => {
                let res = self.bible(&q("bible").unwrap_or_else(|| "KJV".into())).and_then(|b| {
                    let spans = churchshow::bible::parse_refs(&b, &q("ref").unwrap_or_default())?;
                    Ok(serde_json::json!({
                        "label": churchshow::bible::label_all(&b, &spans),
                        "abbrev": b.abbrev,
                        "book": spans[0].book,
                        "spans": spans,
                        "verses": churchshow::bible::verses(&b, &spans),
                        "rows": churchshow::bible::verses_full(&b, &spans).into_iter()
                            .map(|(bk, c, v, t)| serde_json::json!([b.books[bk].name, c, v, t])).collect::<Vec<_>>(),
                    }))
                });
                match res {
                    Ok(v) => json(&v),
                    Err(e) => error(422, e),
                }
            }
            (Method::Get, "/api/bible/search") => match self.bible(&q("bible").unwrap_or_else(|| "KJV".into())) {
                Ok(b) => {
                    let (hits, total) = churchshow::bible::search(&b, &q("q").unwrap_or_default(), 200);
                    json(&serde_json::json!({
                        "total": total,
                        "hits": hits.into_iter().map(|(bk, c, v, t)| serde_json::json!([b.books[bk].name, c, v, t])).collect::<Vec<_>>(),
                    }))
                }
                Err(e) => error(404, e),
            },
            (Method::Post, "/api/scripture/save") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let library = v.get("library").and_then(|l| l.as_str()).unwrap_or("").to_string();
                    match serde_json::from_value::<crate::deck::ScriptureSpec>(v.get("spec").cloned().unwrap_or_default()) {
                        Ok(spec) => match self.scripture_save(&spec, &library, v.get("name").and_then(|n| n.as_str())) {
                            Ok(path) => json(&serde_json::json!({
                                "path": path.display().to_string(),
                                "src": format!("file:{}", path.display()),
                                "name": path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                            })),
                            Err(e) => error(422, e),
                        },
                        Err(e) => error(400, e),
                    }
                }
                Err(e) => e,
            },
            (Method::Post, p) if p.starts_with("/api/playlists/") => {
                let what = p.trim_start_matches("/api/playlists/").to_string();
                match body::<PlaylistReq>(&mut req) {
                    Ok(r) => match self.playlist_change(&what, r) {
                        Ok(v) => {
                            self.playlists_changed();
                            json(&v)
                        }
                        Err(e) => error(422, e),
                    },
                    Err(e) => e,
                }
            }
            (Method::Get, "/channel-preview") => {
                let p = q("id").and_then(|id| self.chan_previews.lock().unwrap().get(&id).cloned());
                match p.and_then(|(_, img)| img.png_bytes_rgba().ok()) {
                    Some(b) => png(b, false),
                    None => Response::from_data(Vec::new()).with_status_code(204),
                }
            }
            (Method::Post, "/api/channel/open") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    let src = v["src"].as_str().unwrap_or_default().to_string();
                    let slide = v["slide"].as_u64().unwrap_or(0) as usize;
                    self.send(Ev::ChannelOpen { id, src, slide })
                }
                Err(e) => e,
            },
            (Method::Post, "/api/channel/cmd") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    match crate::remote::parse_cmd_name(v["cmd"].as_str().unwrap_or_default(), v["n"].as_u64().map(|n| n as usize)) {
                        Some(cmd) => self.send(Ev::ChannelCmd { id, cmd }),
                        None => error(400, "unknown command"),
                    }
                }
                Err(e) => e,
            },
            // Alerts, stage messages and per-screen Show Main / Clear (the same as the workspace's buttons).
            (Method::Post, "/api/alert") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let text = v["text"].as_str().unwrap_or_default().to_string();
                    let screens = v["screens"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default();
                    self.send(Ev::Alert { text, screens, seconds: v["seconds"].as_u64().unwrap_or(0) as u32 })
                }
                Err(e) => e,
            },
            (Method::Post, "/api/alert/clear") => self.send(Ev::AlertClear),
            (Method::Post, "/api/stage-message") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => self.send(Ev::StageMessage { text: v["text"].as_str().unwrap_or_default().to_string(), seconds: v["seconds"].as_u64().unwrap_or(0) as u32 }),
                Err(e) => e,
            },
            (Method::Post, "/api/stage-message/clear") => self.send(Ev::StageMessageClear),
            (Method::Post, "/api/screen/main") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => self.send(Ev::ScreenMain(v["id"].as_str().unwrap_or_default().to_string())),
                Err(e) => e,
            },
            (Method::Post, "/api/screen/clear") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => self.send(Ev::ScreenClear(v["id"].as_str().unwrap_or_default().to_string())),
                Err(e) => e,
            },
            (Method::Post, "/api/get_ndi") => {
                // The official, free NDI Tools download page (installing needs your OK and password).
                churchshow::platform::open("https://ndi.video/tools/");
                json(&serde_json::json!({}))
            }
            (Method::Get, "/api/ndi") => json(&match crate::ndi::status() {
                Ok(path) => serde_json::json!({ "ok": true, "path": path }),
                Err(e) => serde_json::json!({ "ok": false, "error": e }),
            }),
            (Method::Get, "/api/peer/catalog") => {
                let result = (|| -> anyhow::Result<serde_json::Value> {
                    let id = q("id").ok_or_else(|| anyhow::anyhow!("id needed"))?;
                    let (code, data) = self.peer_request(&id, "GET", "/api/catalog", None)?;
                    if code == 404 {
                        let (code, data) = self.peer_request(&id, "GET", "/api/playlists", None)?;
                        anyhow::ensure!(code == 200, "that computer answered {code}");
                        return Ok(serde_json::json!({"playlists":serde_json::from_slice::<serde_json::Value>(&data)?, "presentations":[], "legacy":true}));
                    }
                    anyhow::ensure!(code == 200, "that computer answered {code}");
                    Ok(serde_json::from_slice(&data)?)
                })();
                match result { Ok(v) => json(&v), Err(e) => error(502, e) }
            },
            (Method::Get, "/api/peer/playlists") => match q("id").map(|id| self.peer_request(&id, "GET", "/api/playlists", None)) {
                Some(Ok((200, body))) => Response::from_data(body).with_header(header("Content-Type", "application/json")),
                Some(Ok((code, _))) => error(502, format!("that computer answered {code}")),
                Some(Err(e)) => error(502, e),
                None => error(400, "id needed"),
            },
            (Method::Post, "/api/peer/do") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let id = v["id"].as_str().unwrap_or_default().to_string();
                    let pin = v["pin"].as_str().map(str::to_string);
                    let path = match (v["playlist"].as_u64(), v["item"].as_u64(), v["cmd"].as_str()) {
                        (Some(p), Some(i), _) => format!("/api/play/{p}/{i}"),
                        (_, _, Some(c)) if c.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => format!("/api/cmd/{c}"),
                        _ => String::new(),
                    };
                    if path.is_empty() {
                        error(400, "nothing to do")
                    } else {
                        match self.peer_request(&id, "POST", &path, pin.as_deref()) {
                            Ok((204 | 200, _)) => json(&serde_json::json!({})),
                            Ok((401, _)) => error(401, "That computer needs its remote PIN (shown under Remote on that computer)."),
                            Ok((429, _)) => error(429, "Too many wrong PINs — try again in a little while."),
                            Ok((code, _)) => error(502, format!("that computer answered {code}")),
                            Err(e) => error(502, e),
                        }
                    }
                }
                Err(e) => e,
            },
            (Method::Post, "/api/pres/new") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.pres_from_media(
                    v["media"].as_str().unwrap_or_default(),
                    v["library"].as_str().unwrap_or_default(),
                    v["index"].as_u64().map(|i| i as usize),
                ) {
                    Ok(path) => json(&serde_json::json!({
                        "path": path.display().to_string(),
                        "src": format!("file:{}", path.display()),
                        "name": path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                    })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/pres/import") => match body::<PathReq>(&mut req) {
                Ok(r) => match self.pres_restore(Path::new(&r.path)).map(Ok).unwrap_or_else(|| self.pres_import(&r.path)) {
                    Ok(p) => json(&serde_json::json!({ "path": p.display().to_string(), "src": format!("file:{}", p.display()), "name": p.file_stem().map(|s| s.to_string_lossy().into_owned()) })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Get, "/api/last_import") => json(&*self.last_import.lock().unwrap()),
            (Method::Post, "/api/upload") => {
                let name = q("name").unwrap_or_default();
                match self.upload(&name, &q("folder").unwrap_or_else(|| "media".into()), &mut req) {
                    Ok(v) => json(&v),
                    Err(e) => error(422, e),
                }
            }
            (Method::Post, "/api/pres/choose_import") => {
                let chosen = churchshow::platform::choose_files("Choose presentations to import (.bcog):", true);
                let mut done = Vec::new();
                let mut errs = Vec::new();
                {
                    for line in chosen.iter().map(|p| p.display().to_string()) {
                        let line = line.as_str();
                        match self.pres_import(line) {
                            Ok(p) => done.push(p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()),
                            Err(e) => errs.push(format!("{}: {e}", media::file_name(Path::new(line)))),
                        }
                    }
                }
                json(&serde_json::json!({ "imported": done, "errors": errs }))
            }
            (Method::Get, "/api/themes") => json(&self.templates_json()),
            (Method::Post, "/api/themes/save") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.template_save(v["src"].as_str().unwrap_or_default(), v["cue"].as_str().unwrap_or_default(), v["name"].as_str().unwrap_or_default()) {
                    Ok(p) => json(&serde_json::json!({ "path": p.display().to_string(), "name": p.file_stem().map(|s| s.to_string_lossy().into_owned()) })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/themes/apply") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.template_apply(v["pres"].as_str().unwrap_or_default(), v["theme"].as_str().unwrap_or_default()) {
                    Ok(n) => json(&serde_json::json!({ "changed": n })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/themes/remove") => match body::<PathReq>(&mut req) {
                Ok(r) => match self.template_hide(&r.path) {
                    Ok(()) => json(&serde_json::json!({})),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/pres/blank") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.pres_blank(v["name"].as_str().unwrap_or("Untitled"), v["theme"].as_str()) {
                    Ok(p) => json(&serde_json::json!({ "path": p.display().to_string(), "src": format!("file:{}", p.display()), "name": p.file_stem().map(|s| s.to_string_lossy().into_owned()) })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/pres/remove") => match body::<PathReq>(&mut req) {
                Ok(r) => match self.pres_remove(&r.path) {
                    Ok(()) => json(&serde_json::json!({})),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/pres/add_source") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.pres_add_source(v["path"].as_str().unwrap_or_default(), v["src"].as_str().unwrap_or_default(), v["after"].as_str()) {
                    Ok(n) => json(&serde_json::json!({ "added": n })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/source/save") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match crate::deck::generated_doc(v["src"].as_str().unwrap_or_default()).and_then(|d| self.save_generated(d, v["name"].as_str())) {
                    Ok(path) => json(&serde_json::json!({
                        "path": path.display().to_string(), "src": format!("file:{}", path.display()),
                        "name": path.file_stem().map(|s| s.to_string_lossy().into_owned()),
                    })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Get, "/api/songs") => match self.with_library(|l| Ok((l.songs(&q("q").unwrap_or_default(), 500)?, l.song_count()?))) {
                Ok((songs, total)) => json(&serde_json::json!({ "total": total, "songs": songs })),
                Err(e) => error(500, e),
            },
            (Method::Post, "/api/song/save") => match body::<churchshow::library::Song>(&mut req) {
                Ok(s) => match self.with_library(|l| l.save_song(&s)) {
                    Ok(id) => json(&serde_json::json!({ "id": id })),
                    Err(e) => error(422, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/song/delete") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => match self.with_library(|l| l.delete_song(v["id"].as_str().unwrap_or_default())) {
                    Ok(()) => json(&serde_json::json!({})),
                    Err(e) => error(500, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/song/sections") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let secs = churchshow::library::sections_in_order(v["lyrics"].as_str().unwrap_or_default(), v["order"].as_str().unwrap_or_default(), v["lines"].as_u64().filter(|n| *n > 0).unwrap_or(4) as usize);
                    json(&secs.iter().map(|s| serde_json::json!({ "name": s.name, "slides": s.slides })).collect::<Vec<_>>())
                }
                Err(e) => e,
            },
            (Method::Post, "/api/pres/unremove") => match body::<PathReq>(&mut req) {
                Ok(r) => match self.pres_unremove(&r.path) {
                    Ok(()) => json(&serde_json::json!({})),
                    Err(e) => error(500, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/pres/media") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let pres = v["pres"].as_str().unwrap_or_default().to_string();
                    let media = v["media"].as_str().unwrap_or_default().to_string();
                    let cue = v["cue"].as_str().map(str::to_string);
                    match self.pres_media(&pres, &media, cue.as_deref()) {
                        Ok(()) => json(&serde_json::json!({})),
                        Err(e) => error(422, e),
                    }
                }
                Err(e) => e,
            },
            (Method::Post, "/api/routes") => match body::<serde_json::Value>(&mut req) {
                Ok(v) => {
                    let src = v["src"].as_str().unwrap_or_default().to_string();
                    let screens: Option<Vec<String>> = serde_json::from_value(v["screens"].clone()).ok().flatten();
                    match crate::routes::set(&src, screens) {
                        Ok(()) => {
                            let _ = self.proxy.send_event(Ev::Routes);
                            json(&serde_json::json!({}))
                        }
                        Err(e) => error(500, e),
                    }
                }
                Err(e) => e,
            },
            (Method::Get, "/api/network") => json(&self.lan.status()),
            (Method::Get, "/api/fonts") => json(&self.renderer.lock().unwrap_or_else(|e| e.into_inner()).font_families()),
            (Method::Get, "/api/edit/doc") => match q("src") {
                Some(src) => self.edit_open(&src).map(|v| json(&v)).unwrap_or_else(|e| e),
                None => error(400, "src needed"),
            },
            (Method::Get, "/api/edit/thumb") => {
                let w = q("w").and_then(|s| s.parse().ok()).unwrap_or(320);
                match q("cue").and_then(|c| self.edit_thumb(&c, w, q("hide_text").and_then(|s| s.parse().ok()))) {
                    Some(b) => png((*b).clone(), true),
                    None => error(404, "no slide"),
                }
            }
            (Method::Get, "/api/edit/box") => {
                let el = q("element").and_then(|s| s.parse().ok()).unwrap_or(0);
                let g = self.edit.lock().unwrap();
                match (g.as_ref(), q("cue")) {
                    (Some(e), Some(cue)) => match e.doc.doc.get_box(&cue, el) {
                        Ok(b) => json(&serde_json::json!({ "box": b, "size": e.doc.doc.size })),
                        Err(err) => error(404, err),
                    },
                    _ => error(409, "nothing open for editing"),
                }
            }
            (Method::Post, "/api/edit/save") => self.edit_save(),
            (Method::Post, "/api/edit/revert") => self.edit_revert(),
            (Method::Post, p) if p.starts_with("/api/edit/") => {
                let what = p.trim_start_matches("/api/edit/").to_string();
                match body::<EditReq>(&mut req) {
                    Ok(mut r) => {
                        // Adding or replacing a picture without a path: ask for one first
                        // (before the editor is locked, so the page keeps working meanwhile).
                        let wants_file = (what == "addpicture" || what == "picture") && r.text.is_none();
                        if wants_file {
                            r.text = churchshow::platform::choose_files("Choose a picture", false).into_iter().next().map(|p| p.display().to_string());
                        }
                        self.edit_prepare(&what, &mut r);
                        if wants_file && r.text.is_none() { json(&serde_json::json!({ "cancelled": true })) } else { self.edit_change(&what, r) }
                    }
                    Err(e) => e,
                }
            }
            (Method::Post, "/api/media/folders") => match body::<FolderReq>(&mut req) {
                Ok(r) => {
                    let result = media_folder_set(r.id, r.name);
                    match result { Ok(id) => json(&serde_json::json!({"id":id})), Err(e) => error(422, e) }
                }
                Err(e) => e,
            },
            (Method::Post, "/api/songs/import") => {
                // Lyrics text files (one song each, e.g. from SongSelect).
                let mut added = Vec::new();
                let mut errors = Vec::new();
                for p in churchshow::platform::choose_files("Choose lyrics files (.txt) to add:", true) {
                    match self.import_song(&p) {
                        Ok(v) => added.push(v),
                        Err(e) => errors.push(format!("{}: {e}", media::file_name(&p))),
                    }
                }
                json(&serde_json::json!({ "added": added, "errors": errors }))
            }
            (Method::Post, "/api/import") => match body::<KindReq>(&mut req) {
                Ok(r) => match self.import(r.kind == "audio", r.folder.as_deref().unwrap_or("media")) {
                    Ok(n) => json(&serde_json::json!({ "added": n })),
                    Err(e) => error(500, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/unimport") => match body::<UnimportReq>(&mut req) {
                Ok(r) => match self.remove_import(Path::new(&r.path), r.folder.as_deref()) {
                    Ok(()) => json(&serde_json::json!({})),
                    Err(e) => error(500, e),
                },
                Err(e) => e,
            },
            (Method::Post, "/api/reveal") => match body::<PathReq>(&mut req) {
                Ok(r) => {
                    churchshow::platform::reveal(Path::new(&r.path));
                    json(&serde_json::json!({}))
                }
                Err(e) => e,
            },
            (Method::Post, "/api/download") => match body::<PathReq>(&mut req) {
                Ok(r) => {
                    media::download_in_background(PathBuf::from(r.path));
                    json(&serde_json::json!({}))
                }
                Err(e) => e,
            },
            _ => error(404, "not found"),
        };
        let _ = req.respond(resp);
    }
}

/// Where a received presentation's picture, video or sound is. A presentation can name any path, so anything but
/// media, or a file on a computer this one doesn't know, comes back as its file name only: the slide shows it as
/// missing, and it is never opened, copied in or passed on.
fn imported_media(path: &str, from: Option<&Path>, trusted: &[&Path]) -> PathBuf {
    let usable = |p: &Path| churchshow::media::is_media_file(p) && churchshow::media::may_open(p, trusted);
    if let Some(beside) = from.map(|f| f.join(path)).filter(|p| usable(p) && p.is_file()) {
        return beside;
    }
    if usable(Path::new(path)) { path.into() } else { churchshow::media::file_name_any(path).into() }
}

#[cfg(test)]
mod tests {
    use super::Bins;
    use std::path::{Path, PathBuf};

    #[test]
    fn a_received_presentation_only_brings_media_this_computer_can_trust() {
        let dir = std::env::temp_dir().join(format!("cs-import-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["bg.png", "id_rsa", "notes.txt"] { std::fs::write(dir.join(f), "x").unwrap(); }
        let get = |p: &str| super::imported_media(p, Some(&dir), &[&dir]);
        assert_eq!(get(&dir.join("bg.png").display().to_string()), dir.join("bg.png"));
        assert_eq!(get("bg.png"), dir.join("bg.png"), "beside the presentation");
        assert_eq!(get("/gone/loop.mp4"), PathBuf::from("/gone/loop.mp4"), "missing media keeps its path");
        for f in ["id_rsa", "notes.txt"] {
            assert_eq!(get(&dir.join(f).display().to_string()), PathBuf::from(f), "not media");
        }
        assert_eq!(get(r"\\evil\s\bg2.png"), PathBuf::from("bg2.png"));
        assert_eq!(get("//evil/s/bg2.png"), PathBuf::from("bg2.png"));
        assert_eq!(super::imported_media(r"\\nas\media\bg.png", None, &[Path::new(r"\\nas\church")]), PathBuf::from(r"\\nas\media\bg.png"));
        assert_eq!(get(""), PathBuf::new());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_something_showing_counts_as_live() {
        let idle = serde_json::json!({ "shown": null, "media": null, "audio": null, "output": true, "stage": true });
        assert!(!super::is_live(&idle), "open output and stage windows showing nothing");
        let cleared = serde_json::json!({ "shown": 3, "cleared": true, "media": null, "output": true });
        assert!(!super::is_live(&cleared));
        let black = serde_json::json!({ "shown": 3, "black": true, "media": null, "output": true });
        assert!(!super::is_live(&black));
        assert!(super::is_live(&serde_json::json!({ "shown": 3, "media": null, "output": true })));
        assert!(super::is_live(&serde_json::json!({ "media": { "name": "intro.mp4" }, "output": true })));
        assert!(super::is_live(&serde_json::json!({ "media": null, "audio": "song.mp3" })));
    }

    #[test]
    fn preview_content_is_not_live_after_stopping_presentation() {
        let mut state = serde_json::json!({
            "shown": 1, "cleared": false, "black": false,
            "media": {"name":"background.mp4"}, "audio": null,
            "output": true, "stage": false,
        });
        assert!(super::is_live(&state));
        state["output"] = false.into();
        assert!(!super::is_live(&state), "retained preview must not block restarting");
        state["output"] = true.into();
        assert!(super::is_live(&state), "presenting again protects the current picture");
    }

    #[test]
    fn current_stage_audio_and_independent_screens_still_protect_updates() {
        assert!(super::is_live(&serde_json::json!({"stage":true,"stage_content":true,"shown":1,"cleared":false})));
        assert!(super::is_live(&serde_json::json!({"stage":true,"stage_content":true,"stage_message":"Wrap up"})));
        assert!(super::is_live(&serde_json::json!({"stage":true,"stage_content":true,"countdown":"Service starts in 1:00"})));
        assert!(super::is_live(&serde_json::json!({"output":false,"audio":"song.mp3"})));
        for main in [serde_json::json!({"cleared":true}), serde_json::json!({"black":true})] {
            let mut state = main;
            state["stage"] = true.into();
            state["stage_content"] = true.into();
            assert!(super::is_live(&state), "Stage NEXT words still protect the service");
            state["stage"] = false.into();
            assert!(!super::is_live(&state), "a closed Stage screen does not count");
        }
        let mut state = serde_json::json!({
            "output":true,"shown":null,"media":null,
            "outputs":[{"id":"lobby","running":true}],
            "channels":[{"id":"lobby","shown":0,"cleared":false,"media":false}],
        });
        assert!(super::is_live(&state), "independent screen is showing a slide");
        state["outputs"][0]["running"] = false.into();
        assert!(!super::is_live(&state), "disconnected screen only has a preview");
        state["outputs"][0]["running"] = true.into();
        state["output"] = false.into();
        assert!(!super::is_live(&state), "NDI standby only has a preview");
        state["output"] = true.into();
        state["channels"][0]["shown"] = serde_json::Value::Null;
        state["channels"][0]["media"] = true.into();
        assert!(super::is_live(&state), "an independent screen's media is live");
        state["channels"][0]["media"] = false.into();
        state["channels"][0]["alert"] = "Pager 5".into();
        assert!(super::is_live(&state), "an independent screen's alert is live");
    }

    fn temp_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!("op-ui-test-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&p).unwrap(); p
    }
    /// A presentation of `n` slides saved in a folder of its own.
    #[cfg(feature = "native-workspace")]
    fn saved_presentation(n: usize) -> (PathBuf, churchshow::doc::DocFile) {
        let dir = temp_dir();
        let path = dir.join("Test.bcog");
        let mut doc = churchshow::doc::Doc::new("Test");
        for _ in 0..n {
            doc.slides.push(churchshow::doc::Slide::blank(doc.size));
        }
        doc.write_to(&path).unwrap();
        (dir, churchshow::doc::DocFile::open(&path).unwrap())
    }

    /// What `pres_change`, Undo and Redo do to a file: change it, then put back through the guard.
    #[cfg(feature = "native-workspace")]
    #[test]
    fn undo_and_redo_of_a_whole_presentation_refuse_once_the_file_changed_since() {
        let (dir, mut f) = saved_presentation(2);
        let before = f.doc.clone();
        let first = f.doc.slides[0].id.clone();
        f.doc.duplicate(&first).unwrap();
        let after = f.doc.clone();
        f.save_quiet().unwrap();
        let load = || churchshow::doc::Doc::load(&f.path).unwrap();
        // What was saved is what comes back: the guard's comparison holds across a save.
        assert_eq!(load(), after);
        // Undo while the file is as the change left it.
        let mut f2 = churchshow::doc::DocFile::open(&f.path).unwrap();
        super::put_back(&mut f2.doc, &before, &after).unwrap();
        f2.save_quiet().unwrap();
        assert_eq!(load(), before);
        // Redo while it is as the change found it.
        let mut f3 = churchshow::doc::DocFile::open(&f.path).unwrap();
        super::put_back(&mut f3.doc, &after, &before).unwrap();
        f3.save_quiet().unwrap();
        assert_eq!(load(), after);
        // Someone edits a slide's text afterwards: Undo refuses and the edit is not written over.
        let mut edited = churchshow::doc::DocFile::open(&f.path).unwrap();
        edited.doc.slides[0].notes = "typed later".into();
        edited.save_quiet().unwrap();
        let on_disk = load();
        let mut f4 = churchshow::doc::DocFile::open(&f.path).unwrap();
        let refused = super::put_back(&mut f4.doc, &before, &after).unwrap_err();
        assert_eq!(refused.to_string(), "“Test” changed since");
        assert_eq!(f4.doc, on_disk, "nothing was put back");
        assert!(super::put_back(&mut f4.doc, &after, &before).is_err(), "Redo refuses too");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn media_reuse_requires_equal_bytes_including_the_last_chunk() {
        let root = temp_dir(); let a = root.join("a.bmp"); let b = root.join("b.bmp");
        let original = vec![17; 64 * 1024 + 3];
        std::fs::write(&a, &original).unwrap(); std::fs::write(&b, &original).unwrap();
        assert!(super::media_files_equal(&a, &b).unwrap());
        let mut changed = original.clone(); *changed.last_mut().unwrap() = 18;
        std::fs::write(&b, changed).unwrap(); assert!(!super::media_files_equal(&a, &b).unwrap());
        std::fs::write(&b, b"shorter").unwrap(); assert!(!super::media_files_equal(&a, &b).unwrap());
        std::fs::write(&a, []).unwrap(); std::fs::write(&b, []).unwrap();
        assert!(super::media_files_equal(&a, &b).unwrap());
        assert!(super::media_files_equal(&a, &root.join("missing")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn signature_tracks_relative_picture_and_absolute_slide_media() {
        use std::hash::Hasher;
        let root = temp_dir(); let picture = root.join("picture.png"); let video = root.join("video.mp4");
        std::fs::write(&picture, b"picture").unwrap(); std::fs::write(&video, b"video").unwrap();
        let mut doc = churchshow::doc::Doc::new("Assets");
        let mut slide = churchshow::doc::Slide::blank(doc.size);
        let mut picture_box = churchshow::doc::TBox::new("Picture", 0.0, 0.0, 100.0, 100.0, Default::default(), "center");
        picture_box.fill = Some(churchshow::doc::Fill::Image { path:"picture.png".into(), scale:"fit".into() });
        slide.boxes.push(picture_box);
        slide.media = Some(churchshow::doc::media_for(&video, churchshow::media::MediaKind::Video));
        doc.slides.push(slide);
        let value = serde_json::to_value(doc).unwrap();
        let signature = || { let mut h = std::collections::hash_map::DefaultHasher::new(); super::hash_assets(&value, &root, &mut h); h.finish() };
        let before = signature(); std::fs::write(&picture, b"changed picture").unwrap();
        let changed = signature(); assert_ne!(before, changed);
        std::fs::write(&video, b"changed video").unwrap(); assert_ne!(changed, signature());
        let changed = signature(); std::fs::remove_file(&picture).unwrap(); assert_ne!(changed, signature());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn personal_workspace_restore_recovers_existing_files_and_removes_project_only_files() {
        let root = temp_dir();
        let playlists = root.join("playlists.json");
        let routes = root.join("routes.json");
        let session = root.join(super::PROJECT_SESSION);
        let personal = b" [ { \"id\": \"personal\", \"name\": \"Personal\", \"items\": [] } ]\n";
        std::fs::write(&playlists, personal).unwrap();
        super::snapshot_personal_workspace(&root).unwrap();

        std::fs::write(&playlists, b"[]").unwrap();
        std::fs::write(&routes, b"{}").unwrap();
        std::fs::write(&session, b"{}").unwrap();
        let updates = super::personal_workspace_updates(&root).unwrap();
        assert_eq!(updates.last(), Some(&(session.clone(), None)));
        super::write_workspace_updates(&updates, &mut true).unwrap();

        assert_eq!(std::fs::read(&playlists).unwrap(), personal);
        assert!(!routes.exists());
        assert!(!session.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_backup_cannot_be_mistaken_for_my_library() {
        let root = temp_dir();
        let session = root.join(super::PROJECT_SESSION);
        let settings = root.join("settings.json");
        let marker = serde_json::to_vec(&serde_json::json!({
            "workspace": root.join("ProjectWorkspaces").join("project"),
        })).unwrap();
        std::fs::write(&session, &marker).unwrap();
        crate::project::write_json(&settings, &serde_json::json!({
            "presentations_folder": root.join("ProjectWorkspaces").join("project").join("Library"),
        })).unwrap();
        let previous = root.join("PreviousWorkspace");
        std::fs::create_dir(&previous).unwrap();
        std::fs::copy(&settings, previous.join("settings.json")).unwrap();
        assert!(super::personal_workspace_updates(&root).is_err());

        super::snapshot_personal_workspace(&root).unwrap();
        assert!(super::personal_workspace_updates(&root).is_err());
        assert_eq!(std::fs::read(&session).unwrap(), marker);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_workspace_update_rolls_back_prior_replacements() {
        let root = temp_dir(); let existing = root.join("existing.json"); let blocker = root.join("blocker");
        std::fs::write(&existing, b"original bytes").unwrap();
        let updates = vec![
            (existing.clone(), None),
            (blocker.clone(), Some(b"{}".to_vec())),
            (blocker.join("child.json"), Some(b"{}".to_vec())),
        ];
        let mut cleanup_staging = true;
        assert!(super::write_workspace_updates(&updates, &mut cleanup_staging).is_err());
        assert!(cleanup_staging); assert_eq!(std::fs::read(&existing).unwrap(), b"original bytes"); assert!(!blocker.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_imports_migrate_once_without_losing_audio() {
        let mut bins: Bins = serde_json::from_str(r#"{"media":["/old.png","/old.png"],"audio":["/song.mp3"]}"#).unwrap();
        bins.migrate(); bins.migrate();
        assert!(bins.media.is_empty());
        assert_eq!(bins.folders.len(), 1);
        assert_eq!(bins.folders[0].items, vec![PathBuf::from("/old.png")]);
        assert_eq!(bins.audio, vec![PathBuf::from("/song.mp3")]);
        assert_eq!(bins.active, "media");
    }
    #[test]
    fn folders_keep_independent_membership_and_survive_restart() {
        let mut bins = Bins::default(); bins.migrate();
        let a = bins.create("Sermon Art").unwrap();
        let b = bins.create("Announcements").unwrap();
        let path = PathBuf::from("/image.png");
        bins.list(false, &a).push(path.clone());
        bins.list(false, &b).push(path.clone());
        bins.remove(&path, Some(&a));
        let mut restored: Bins = serde_json::from_slice(&serde_json::to_vec(&bins).unwrap()).unwrap();
        restored.migrate();
        assert_eq!(restored.active, b);
        assert!(restored.list(false, &a).is_empty());
        assert_eq!(restored.list(false, &b), &vec![path]);
    }
    #[test]
    fn deleting_a_folder_keeps_its_files_in_the_library() {
        let mut bins = Bins::default(); bins.migrate();
        let art = bins.create("Sermon Art").unwrap();
        let other = bins.create("Announcements").unwrap();
        let (only, shared) = (PathBuf::from("/only-here.png"), PathBuf::from("/also-elsewhere.png"));
        bins.list(false, &art).extend([only.clone(), shared.clone()]);
        bins.list(false, &other).push(shared.clone());
        assert!(bins.delete_folder(&art));
        assert!(!bins.folders.iter().any(|f| f.id == art));
        assert_eq!(bins.list(false, "media"), &vec![only], "a file no other folder holds moves to the Library's own folder");
        assert_eq!(bins.list(false, &other), &vec![shared]);
        assert!(!bins.delete_folder("media"), "the Library's own folder stays");
        assert!(!bins.delete_folder(&art), "already gone");
    }
    #[test]
    fn folder_names_reject_empty_and_duplicate_names() {
        let mut bins = Bins::default(); bins.migrate();
        assert!(bins.create("  ").is_err());
        assert!(bins.create("MEDIA").is_err());
        assert!(bins.create(&"x".repeat(81)).is_err());
        bins.create("  Sermon Art  ").unwrap();
        assert_eq!(bins.folders.last().unwrap().name, "Sermon Art");
        assert!(bins.create("sermon art").is_err());
        // The Library's own folders already have these names.
        for built_in in ["Backgrounds", "videos", "Slide Decks", "Trivia"] {
            let e = bins.create(built_in).unwrap_err().to_string();
            assert!(e.contains("already has a"), "{built_in}: {e}");
        }
    }

    #[test]
    fn decodes_query_values() {
        assert_eq!(super::percent_decode("file%3A%2FUsers%2Fa%20b+c"), "file:/Users/a b c");
        assert_eq!(super::percent_decode("100%"), "100%");
        assert_eq!(super::percent_decode("%e2%80%93"), "–");
    }
}

