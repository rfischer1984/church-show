//! Library sync: this computer's library and the account's personal space on the sync
//! server, kept the same. Each pass compares every item with what it was when it last
//! matched the server (`sync_state` in the library database), so a pass can stop anywhere
//! and the next one picks up from what's really there:
//!
//! - pull: changes from other computers are put in, unless the item was also changed here;
//!   then this computer's version is kept as a copy ("… (conflict, Laptop)").
//! - push: new and changed items go up; items removed here are deleted there.
//!
//! Each kind of item (songs, presentations, playlists, media folders, Bibles) is a `Kind`.

pub(crate) mod planner_clips;

use crate::account::Account;
use crate::sync_client::{Client, Outcome, Record};
use anyhow::{Context, Result};
use churchshow::doc::Doc;
use churchshow::library::{Library, Song, hex, is_service_clip, is_theme, mark_service_clip, mark_theme, service_clips_dir, themes_dir};
use churchshow::media::file_name;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

/// A local item: its name, content, the fingerprint of what counts as a change, and the
/// files it needs (by SHA-256, with where they are on this computer).
pub struct Item {
    pub name: String,
    pub body: Value,
    pub hash: String,
    pub files: BTreeMap<String, PathBuf>,
}

/// One kind of library item.
pub trait Kind: Send + Sync {
    fn name(&self) -> &'static str;
    /// Every item in the library, by id.
    fn local(&self, lib: &Library) -> Result<BTreeMap<String, Item>>;
    /// The fingerprint of a body from the server (compared with `Item::hash`).
    fn hash(&self, body: &Value) -> String {
        hash(body)
    }
    /// Puts an item in (new or replacing), fetching the files it needs; returns it as it
    /// now is here.
    fn apply(&self, lib: &Library, client: &Client, id: &str, body: &Value) -> Result<Item>;
    fn remove(&self, lib: &Library, id: &str) -> Result<()>;
    /// The content of a conflict copy: a new id, and a name saying whose copy it is.
    fn copy(&self, body: &Value, id: &str, device: &str) -> Value;
    /// Whether this computer's version is kept as a copy when both changed; otherwise
    /// the server's version simply wins.
    fn keep_copies(&self) -> bool {
        true
    }
    /// Both computers changed an item: one version with both changes, when the kind can
    /// make it (then no copy is kept).
    fn merge(&self, _here: &Value, _theirs: &Value) -> Option<Value> {
        None
    }
    /// Whether `local` saw everything (a file that couldn't be read isn't a delete).
    fn complete(&self) -> bool {
        true
    }
    /// Runs at the end of each pass (downloads files that are still missing).
    fn after(&self, _lib: &Library, _client: &Client) -> Result<bool> {
        Ok(false)
    }
}

/// The content's fingerprint (what "changed" means).
pub(crate) fn hash(body: &Value) -> String {
    hex(Sha256::digest(body.to_string().as_bytes()).as_slice())
}

/// A SHA-256 as hex. Anything else from the server is refused: it builds download URLs
/// and names files here.
pub(crate) fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The most a synced item body (or a Bible) may be.
pub(crate) const MAX_BODY: u64 = 64 * 1024 * 1024;

/// A style presentation named in a synced source is used only if it's in this computer's
/// library (anything else from another computer isn't read).
pub(crate) fn safe_template(v: &mut Value, lib: Option<&std::path::Path>) {
    if let Some(t) = v.get("template").and_then(|t| t.as_str()).filter(|t| !t.starts_with("presentation:")) {
        let known = lib.is_some_and(|l| churchshow::media::may_open(Path::new(t), &[l]));
        let ok = known && std::fs::canonicalize(t).ok().zip(lib).is_some_and(|(t, l)| t.starts_with(l));
        if !ok {
            v["template"] = Value::Null;
        }
    }
}

pub(crate) fn conflict_name(name: &str, device: &str) -> String {
    format!("{name} (conflict, {device})")
}

// ------------------------------------------------------------------ songs

pub struct Songs;

fn song_item(s: Song) -> (String, Item) {
    let body = json!({ "title": s.title, "author": s.author, "copyright": s.copyright, "ccli": s.ccli, "lyrics": s.lyrics, "order": s.order });
    (s.id, Item { name: s.title, hash: hash(&body), body, files: BTreeMap::new() })
}

impl Kind for Songs {
    fn name(&self) -> &'static str {
        "song"
    }

    fn local(&self, lib: &Library) -> Result<BTreeMap<String, Item>> {
        Ok(lib.songs("", usize::MAX >> 1)?.into_iter().map(song_item).collect())
    }

    fn apply(&self, lib: &Library, _client: &Client, id: &str, body: &Value) -> Result<Item> {
        let s = |k: &str| body[k].as_str().unwrap_or_default().to_string();
        let song = Song { id: id.into(), title: s("title"), author: s("author"), copyright: s("copyright"), ccli: s("ccli"), lyrics: s("lyrics"), order: s("order") };
        lib.save_song(&song)?;
        Ok(song_item(song).1)
    }

    fn remove(&self, lib: &Library, id: &str) -> Result<()> {
        lib.delete_song(id)
    }

    fn copy(&self, body: &Value, _id: &str, device: &str) -> Value {
        let mut b = body.clone();
        b["title"] = conflict_name(b["title"].as_str().unwrap_or_default(), device).into();
        b
    }
}

// ------------------------------------------------------------------ presentations

/// Presentations in the library folder. On the server a presentation is
/// `{ doc, files }`: the presentation with each picture and video path replaced by
/// `media:<sha256>`, and the files' names. Only `doc` counts as a change, so the same
/// picture under another name on another computer doesn't bounce back and forth.
/// Clones share what they know (playlists use it to find presentations and files).
#[derive(Default, Clone)]
pub struct Presentations {
    /// Each presentation's file, from the last look at the library.
    paths: Arc<Mutex<HashMap<String, PathBuf>>>,
    /// Media fingerprints, so unchanged files aren't read again: path → (size, modified, sha).
    hashes: Arc<Mutex<HashMap<PathBuf, (u64, SystemTime, String)>>>,
    /// Files too big to send (the server's limit), from the last look; they stay on this
    /// computer and the items using them sync without them.
    skipped: Arc<Mutex<std::collections::BTreeSet<String>>>,
    /// A presentation file couldn't be read on the last look (its id is unknown).
    unreadable: Arc<std::sync::atomic::AtomicBool>,
    /// Files being downloaded now or waiting to be, by SHA-256.
    downloads: Arc<Mutex<BTreeMap<String, Download>>>,
    /// Tells the window something changed (the syncer's `changed`).
    notify: Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
}

/// A file coming from the server.
#[derive(Clone, Debug, PartialEq)]
pub struct Download {
    pub name: String,
    pub done: u64,
    /// 0 until the server says.
    pub total: u64,
    /// Not started yet.
    pub waiting: bool,
}

/// The biggest file sent: the sync server's upload limit (SYNC_MAX_UPLOAD_MB, 2 GB unless set).
pub(crate) const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

const MEDIA: &str = "media:";

/// Calls `f` on every `"path"` string in a presentation (slide media and pictures).
fn each_path(v: &mut Value, f: &mut dyn FnMut(&mut String) -> Result<()>) -> Result<()> {
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                match x {
                    Value::String(s) if k == "path" => f(s)?,
                    _ => each_path(x, f)?,
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                each_path(x, f)?;
            }
        }
        _ => {}
    }
    Ok(())
}

impl Presentations {
    pub(crate) fn sha(&self, p: &std::path::Path) -> Option<String> {
        let meta = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
        let (len, modified) = (meta.len(), meta.modified().ok()?);
        if len > MAX_FILE {
            self.skipped.lock().unwrap().insert(file_name(p));
            return None;
        }
        if let Some((l, m, sha)) = self.hashes.lock().unwrap().get(p)
            && *l == len && *m == modified
        {
            return Some(sha.clone());
        }
        let sha = churchshow::library::hash_file(p).ok()?;
        self.hashes.lock().unwrap().insert(p.to_path_buf(), (len, modified, sha.clone()));
        Some(sha)
    }

    /// A presentation as it goes to the server.
    fn item(&self, doc: &Doc) -> Result<Item> {
        let mut d = serde_json::to_value(doc)?;
        let (mut files, mut names) = (BTreeMap::new(), serde_json::Map::new());
        each_path(&mut d, &mut |s| {
            let p = PathBuf::from(s.as_str());
            if p.is_absolute()
                && let Some(sha) = self.sha(&p)
            {
                names.insert(sha.clone(), file_name(&p).into());
                *s = format!("{MEDIA}{sha}");
                files.insert(sha, p);
            }
            Ok(())
        })?;
        Ok(Item { name: doc.name.clone(), hash: hash(&d), body: json!({ "doc": d, "files": names }), files })
    }

    pub(crate) fn readiness_hash(&self, doc: &Doc) -> Result<String> {
        Ok(self.item(doc)?.hash)
    }

    /// This computer's copy of a file: the library's, any file already seen with that
    /// fingerprint, or downloaded into the library.
    pub(crate) fn fetch(&self, lib: &Library, client: &Client, sha: &str, name: &str) -> Result<PathBuf> {
        if let Some(p) = self.have(lib, sha)? {
            return Ok(p);
        }
        let tmp = self.download(lib, client, sha, name, MAX_FILE)?;
        lib.file_download(tmp, sha, name)
    }

    /// This computer's copy of a file, if it has one: the library's, or any file already
    /// seen with that fingerprint.
    pub(crate) fn have(&self, lib: &Library, sha: &str) -> Result<Option<PathBuf>> {
        if let Some(p) = lib.media_path(sha)? {
            return Ok(Some(p));
        }
        Ok(self.hashes.lock().unwrap().iter().find(|(p, (.., s))| s == sha && p.is_file()).map(|(p, _)| p.clone()))
    }

    /// Downloads a file into the library's incoming folder, showing its progress.
    pub(crate) fn download(&self, lib: &Library, client: &Client, sha: &str, name: &str, max: u64) -> Result<PathBuf> {
        anyhow::ensure!(is_sha(sha), "the server sent a damaged file reference");
        let tmp = lib.incoming()?;
        self.set_download(sha, Download { name: name.into(), done: 0, total: 0, waiting: false });
        let last = Mutex::new((std::time::Instant::now(), 0u64));
        let got = client.download(sha, &tmp, max, &|done, total| {
            // A few times a second is enough for the window.
            let mut l = last.lock().unwrap();
            if l.0.elapsed() >= Duration::from_millis(250) || (total > 0 && done == total) {
                *l = (std::time::Instant::now(), done);
                self.set_download(sha, Download { name: name.into(), done, total, waiting: false });
            }
        });
        self.downloads.lock().unwrap().remove(sha);
        self.tell();
        match got {
            Ok(()) => Ok(tmp),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                anyhow::bail!("“{name}” couldn't be downloaded: {}", e.message())
            }
        }
    }

    /// Shows a file as waiting to download.
    pub(crate) fn wait_for(&self, sha: &str, name: &str) {
        let mut d = self.downloads.lock().unwrap();
        d.entry(sha.into()).or_insert(Download { name: name.into(), done: 0, total: 0, waiting: true });
    }

    pub(crate) fn not_waiting(&self, sha: &str) {
        self.downloads.lock().unwrap().remove(sha);
    }

    fn set_download(&self, sha: &str, d: Download) {
        self.downloads.lock().unwrap().insert(sha.into(), d);
        self.tell();
    }

    pub(crate) fn tell(&self) {
        let f = self.notify.lock().unwrap().clone();
        if let Some(f) = f {
            f();
        }
    }

}

fn new_presentation_path(library: &std::path::Path, doc: &Doc) -> PathBuf {
    let directory = if is_service_clip(doc) { service_clips_dir(library) } else if is_theme(doc) { themes_dir(library) } else { library.to_path_buf() };
    churchshow::doc::free_path(&directory, &doc.name)
}

fn synced_presentation(value: &Value) -> Result<Doc> {
    let mut doc = Doc::from_bytes(&serde_json::to_vec(value)?)?;
    if value["service_clip"].as_bool() == Some(true) {
        mark_service_clip(&mut doc);
    }
    if value["theme"].as_bool() == Some(true) {
        mark_theme(&mut doc);
    }
    Ok(doc)
}

impl Kind for Presentations {
    fn name(&self) -> &'static str {
        "presentation"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        self.skipped.lock().unwrap().clear();
        let mut items = BTreeMap::new();
        let mut paths = HashMap::new();
        let lib_dir = crate::settings::Settings::load().library_dir();
        anyhow::ensure!(lib_dir.is_dir(), "the presentations folder ({}) isn't there", lib_dir.display());
        let mut unreadable = false;
        let mut files = crate::ui::shared_presentations();
        files.extend(crate::ui::listed_service_clips(&lib_dir)?.into_iter().filter(|p| p.parent() != Some(lib_dir.as_path())));
        // Themes (the Themes folder) sync too, so every computer and SuiteSpot have the same ones.
        files.extend(crate::ui::listed_themes(&lib_dir));
        let builtin: Vec<String> = churchshow::themes::builtin().into_iter().map(|t| t.name).collect();
        let mut docs = Vec::new();
        for path in files {
            match Doc::load(&path) {
                Ok(doc) => docs.push((path, doc)),
                Err(_) => unreadable = true,
            }
        }
        for (path, mut doc) in settle_ids(docs, &themes_dir(&lib_dir), &builtin)? {
            if path.parent() == Some(service_clips_dir(&lib_dir).as_path()) {
                mark_service_clip(&mut doc);
            }
            if path.parent() == Some(themes_dir(&lib_dir).as_path()) {
                mark_theme(&mut doc);
            }
            items.insert(doc.id.clone(), self.item(&doc)?);
            paths.insert(doc.id.clone(), path);
        }
        *self.paths.lock().unwrap() = paths;
        self.unreadable.store(unreadable, std::sync::atomic::Ordering::Relaxed);
        Ok(items)
    }

    fn hash(&self, body: &Value) -> String {
        // Planner can omit defaulted fields. Compare the same representation as a
        // document read from disk so a successful pull does not immediately push it back.
        let doc = &body["doc"];
        synced_presentation(doc).and_then(|doc| Ok(serde_json::to_value(doc)?))
            .map_or_else(|_| hash(doc), |canonical| hash(&canonical))
    }

    fn complete(&self) -> bool {
        !self.unreadable.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// A built-in template (one id on every computer) is never kept twice: the server's copy wins.
    fn merge(&self, _here: &Value, theirs: &Value) -> Option<Value> {
        theirs["doc"]["id"].as_str().is_some_and(|id| id.starts_with("church-show-theme-")).then(|| theirs.clone())
    }

    fn apply(&self, lib: &Library, client: &Client, id: &str, body: &Value) -> Result<Item> {
        let mut d = body["doc"].clone();
        each_path(&mut d, &mut |s| {
            match s.strip_prefix(MEDIA).map(str::to_string) {
                Some(sha) if is_sha(&sha) => {
                    let name = body["files"][&sha].as_str().unwrap_or("media").to_string();
                    *s = self.fetch(lib, client, &sha, &name)?.display().to_string();
                }
                // A path on another computer (or anything else) never points at a file here.
                _ => s.clear(),
            }
            Ok(())
        })?;
        let mut doc = synced_presentation(&d)?;
        doc.id = id.into();
        let known = self.paths.lock().unwrap().get(id).cloned();
        let library = crate::settings::Settings::load().library_dir();
        let path = known.unwrap_or_else(|| new_presentation_path(&library, &doc));
        // What was here can come back (Earlier Versions).
        crate::versions::keep(&path, id, true)?;
        doc.write_to(&path)?;
        self.paths.lock().unwrap().insert(id.into(), path);
        self.item(&doc)
    }

    /// Taken out of the app like Remove does; the file stays where it is.
    fn remove(&self, _lib: &Library, id: &str) -> Result<()> {
        match self.paths.lock().unwrap().remove(id) {
            Some(p) => crate::ui::hide_presentation(&p),
            None => Ok(()),
        }
    }

    fn copy(&self, body: &Value, id: &str, device: &str) -> Value {
        let mut b = body.clone();
        b["doc"]["id"] = id.into();
        b["doc"]["name"] = conflict_name(b["doc"]["name"].as_str().unwrap_or_default(), device).into();
        b
    }
}

/// Gives every synced presentation file its own id, writing changed ids back to the file:
/// - A file that already has a built-in theme's id keeps it. Those are read first, so an older copy
///   of that theme can't take the id and leave the real one looking like a copy (which made a
///   same-name template on every computer each time).
/// - A copied file has the same id as its original: it becomes its own presentation.
/// - A built-in theme made before they had one id everywhere takes that id, once, if no file has it.
fn settle_ids(mut docs: Vec<(PathBuf, Doc)>, themes: &Path, builtin: &[String]) -> Result<Vec<(PathBuf, Doc)>> {
    docs.sort_by_key(|(_, d)| !d.id.starts_with("church-show-theme-"));
    let mut seen = std::collections::HashSet::new();
    for (path, doc) in &mut docs {
        if seen.contains(&doc.id) {
            doc.id = churchshow::doc::new_id();
            doc.write_to(path)?;
        }
        let fixed = churchshow::themes::builtin_id(&doc.name);
        if path.parent() == Some(themes) && builtin.contains(&doc.name) && doc.id != fixed && !seen.contains(&fixed) {
            doc.id = fixed;
            doc.write_to(path)?;
        }
        seen.insert(doc.id.clone());
    }
    Ok(docs)
}

#[cfg(test)]
mod look_sync_tests {
    use super::*;
    use crate::oplist::{Entry, List};

    #[test]
    fn a_stray_copy_of_a_built_in_template_never_takes_its_id() {
        let dir = std::env::temp_dir().join(format!("cs-theme-ids-{}", churchshow::doc::new_id()));
        let themes = dir.join("Themes");
        std::fs::create_dir_all(&themes).unwrap();
        let fixed = churchshow::themes::builtin_id("Top Third");
        let builtin = vec!["Top Third".to_string()];
        let file = |name: &str, id: &str| {
            let mut d = Doc::new("Top Third");
            d.id = id.into();
            let p = themes.join(name);
            d.write_to(&p).unwrap();
            (p, d)
        };
        // The stray copy is read first, as happened on a real Mac.
        let stray = file("Top Third.bcog", "old-random-id");
        let real = file("Top Third 3.bcog", &fixed);
        let out = settle_ids(vec![stray.clone(), real.clone()], &themes, &builtin).unwrap();
        let id_of = |p: &PathBuf| out.iter().find(|(q, _)| q == p).unwrap().1.id.clone();
        assert_eq!(id_of(&real.0), fixed);
        assert_eq!(id_of(&stray.0), "old-random-id");
        assert_eq!(Doc::load(&real.0).unwrap().id, fixed, "the real one's file keeps its id");

        // Alone, an old copy still takes the fixed id once.
        let only = file("Top Third 5.bcog", "older-id");
        let out = settle_ids(vec![only.clone()], &themes, &builtin).unwrap();
        assert_eq!(out[0].1.id, fixed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn looks_travel_as_presentation_ids_and_come_back_as_files() {
        let dir = std::env::temp_dir().join(format!("cs-look-sync-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let look = dir.join("Doxology (look).bcog");
        std::fs::write(&look, b"x").unwrap();
        let look = std::fs::canonicalize(&look).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let song = format!("song:{}", json!({"song": {"id": "s1", "title": "Doxology", "author": "", "copyright": "", "ccli": "", "lyrics": "Praise", "order": ""}, "template": look.display().to_string(), "lines": 4}));
        let mut pres = Entry::new("Sermon", "presentation:sermon-id");
        pres.extra.insert("template".into(), look.display().to_string().into());
        let mut items = vec![Entry::new("Doxology", &song), pres];
        let by_path = HashMap::from([(look.clone(), "look-id".to_string())]);
        for e in &mut items {
            templates_to_wire(e, &by_path);
        }
        assert!(items[0].src.contains("\"template\":\"presentation:look-id\""));
        assert_eq!(items[1].extra["template"], "presentation:look-id");

        // Before the look arrives it stays a reference (and safe_template keeps it); afterwards it's the file.
        let mut list = List { id: "l".into(), name: "Sunday".into(), items, ..Default::default() };
        localize_playlist(&mut list, &HashMap::new(), &Foreign::new(HashSet::new(), Some(&dir), None), |_, _| panic!("no files"), |_| panic!("no clips")).unwrap();
        assert!(list.items[0].src.contains("presentation:look-id"));
        let paths = HashMap::from([("look-id".to_string(), look.clone())]);
        localize_playlist(&mut list, &paths, &Foreign::new(HashSet::new(), Some(&dir), None), |_, _| panic!("no files"), |_| panic!("no clips")).unwrap();
        let spec: Value = serde_json::from_str(list.items[0].src.strip_prefix("song:").unwrap()).unwrap();
        assert_eq!(spec["template"], look.display().to_string());
        assert_eq!(list.items[1].extra["template"], look.display().to_string());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod service_clip_tests {
    use super::*;
    use crate::oplist::{Entry, List, section};
    use std::path::Path;

    fn library() -> (PathBuf, Library) {
        let root = std::env::temp_dir().join(format!("clip-sync-{}", uuid()));
        let lib = Library::open(&root).unwrap();
        (root, lib)
    }

    #[test]
    fn themes_sync_into_the_themes_folder_and_built_ins_have_one_id_everywhere() {
        let mut theme = Doc::new("Gold on Navy");
        mark_theme(&mut theme);
        let library = Path::new("test-library");
        assert_eq!(new_presentation_path(library, &theme), themes_dir(library).join("Gold on Navy.bcog"));
        let mut web = serde_json::to_value(Doc::new("Web theme")).unwrap();
        web["theme"] = true.into();
        let from_web = synced_presentation(&web).unwrap();
        assert!(is_theme(&from_web));
        let a = churchshow::themes::builtin();
        let b = churchshow::themes::builtin();
        assert_eq!(a.iter().map(|t| &t.id).collect::<Vec<_>>(), b.iter().map(|t| &t.id).collect::<Vec<_>>());
    }

    #[test]
    fn clip_classification_survives_an_old_client_saving_and_copying_the_doc() {
        let sender = Presentations::default();
        let mut clip = Doc::new("Sunday Deck – Excerpt");
        mark_service_clip(&mut clip);
        let outgoing = sender.item(&clip).unwrap();
        assert!(outgoing.body["doc"].get("service_clip").is_none());

        // 0.41 opens and serializes the known Doc fields, changes the name on a
        // conflict copy, and assigns the record's new ID to the document.
        let mut old = Doc::from_bytes(&serde_json::to_vec(&outgoing.body["doc"]).unwrap()).unwrap();
        old.name = "Renamed on the old computer".into();
        old.id = uuid();
        let round_trip = Doc::from_bytes(&old.to_bytes().unwrap()).unwrap();
        assert!(is_service_clip(&round_trip));
        let library = Path::new("test-library");
        assert_eq!(
            new_presentation_path(library, &round_trip),
            service_clips_dir(library).join("Renamed on the old computer.bcog"),
        );
        assert_eq!(
            new_presentation_path(library, &Doc::new("Presentation")),
            library.join("Presentation.bcog"),
        );
    }

    #[test]
    fn clips_on_main_and_lanes_use_receiver_paths_even_when_downloaded_later() {
        let from = PathBuf::from("sender").join("Service Clips").join("Clip.bcog");
        let to = PathBuf::from("receiver").join("Service Clips").join("Clip.bcog");
        let src = format!("file:{}", from.display());
        let pres = Presentations::default();
        pres.paths.lock().unwrap().insert("clip-id".into(), from.clone());
        let sync = Playlists { pres, committed: Box::new(|| {}) };
        let mut service = List {
            date: Some("2099-12-01".into()),
            items: vec![section("Message"), Entry::new("Main clip", &src)],
            ..Default::default()
        };
        let section_key = service.sections()[0].key();
        let screen = "screen:lobby";
        service.lane_add(&section_key, screen, Entry::new("Lane clip", &src)).unwrap();
        service.lane_add(&section_key, screen, Entry::new("QR code", "qr:{}")).unwrap();
        let lane_settings = service.items[0].extra.get_mut("lanes").unwrap()[0].as_object_mut().unwrap();
        lane_settings.insert("futureSetting".into(), json!({"kept": true}));

        let (library_root, lib) = library();
        let outgoing = sync.item(&lib, &service).unwrap();
        assert!(!outgoing.body["list"]["items"][1].to_string().contains("sender"));
        let mut remote: List = serde_json::from_value(outgoing.body["list"].clone()).unwrap();
        assert_eq!(remote.items[1].src, "presentation:clip-id");
        let old_lane = remote.lane(&section_key, screen).unwrap();
        assert_eq!(old_lane.items[0].src, src, "0.41 plays the original wire path");
        assert_eq!(old_lane.items[0].extra[LANE_SYNC_SOURCE], "presentation:clip-id");
        assert!(old_lane.items[0].extra.get(LANE_SYNC_LOCAL).is_none());

        let paths = HashMap::from([("clip-id".into(), to.clone())]);
        let mut immediate = remote.clone();
        localize_playlist(&mut immediate, &paths, &Foreign::new(HashSet::new(), None, None), |_, _| panic!("a clip is a presentation"), |_| panic!("a native clip uses a presentation ID")).unwrap();
        localize_playlist(&mut remote, &HashMap::new(), &Foreign::new(HashSet::new(), None, None), |_, _| panic!("a clip is a presentation"), |_| panic!("a native clip uses a presentation ID")).unwrap();
        assert_eq!(remote.lane(&section_key, screen).unwrap().items[0].src, "presentation:clip-id");
        map_playlist_items(&mut remote, |mut entry, _| {
            relink_presentation(&mut entry, &paths);
            Ok(Some(entry))
        }).unwrap();

        assert_eq!(remote, immediate);
        let expected = format!("file:{}", to.display());
        assert_eq!(remote.items[1].src, expected);
        let lane = remote.lane(&section_key, screen).unwrap();
        assert_eq!(lane.items[0].src, expected);
        assert_eq!(lane.items[1].src, "qr:{}");
        assert_eq!(lane.extra["futureSetting"], json!({"kept": true}));
        *sync.pres.paths.lock().unwrap() = paths;
        let uploaded_again = sync.item(&lib, &remote).unwrap();
        assert_eq!(uploaded_again.body["list"], outgoing.body["list"]);
        assert_eq!(uploaded_again.hash, outgoing.hash);
        drop(lib);
        std::fs::remove_dir_all(library_root).unwrap();
    }

    #[test]
    fn personal_planner_clips_round_trip_only_after_their_slide_media_materializes() {
        let (root, lib) = library();
        let clip_media = b"Planner video";
        let media_sha = hex(&Sha256::digest(clip_media));
        let mut clip = Doc::new("Planner clip");
        clip.background = Some(churchshow::doc::Fill::Image { path: format!("blob:{media_sha}"), scale: "fit".into() });
        let clip_bytes = serde_json::to_vec(&clip).unwrap();
        let clip_sha = hex(&Sha256::digest(&clip_bytes));
        let source = format!("file:blob:{clip_sha}");
        let place = |data: &[u8], hash: &str, name: &str| {
            let temporary = lib.incoming().unwrap();
            std::fs::write(&temporary, data).unwrap();
            lib.file_download(temporary, hash, name).unwrap()
        };
        place(&clip_bytes, &clip_sha, "Planner clip.bcog");
        let screen = "screen:lobby";
        let mut service = List {
            id: "sunday".into(),
            date: Some("2099-12-01".into()),
            items: vec![section("Message"), Entry::new("Main clip", &source)],
            ..Default::default()
        };
        let section_key = service.sections()[0].key();
        service.lane_add(&section_key, screen, Entry::new("Lane clip", &source)).unwrap();
        let fetch = |sha: &str, _: &str| lib.media_path(sha)?.context("Missing fixture media");
        let project = |list: &mut List| localize_playlist(list, &HashMap::new(), &Foreign::new(HashSet::new(), None, None), fetch,
            |sha| planner_clips::materialize(&lib, "sunday", sha, fetch));
        assert!(project(&mut service.clone()).is_err());
        let local_media = place(clip_media, &media_sha, "welcome.mp4");
        let mut projected = service.clone();
        project(&mut projected).unwrap();
        assert!(personal_service_dependencies(&lib, &Presentations::default(), &projected, &Default::default()).is_ok());
        assert_eq!(projected.item_sources().filter(|src| src.starts_with("file:")).count(), 2);

        let sync = Playlists { pres: Presentations::default(), committed: Box::new(|| {}) };
        let encoded = sync.item(&lib, &projected).unwrap();
        service.id.clear();
        assert_eq!(encoded.body["list"], serde_json::to_value(service).unwrap());
        assert_eq!(encoded.files.keys().collect::<std::collections::BTreeSet<_>>(),
            [&clip_sha, &media_sha].into_iter().collect());

        let path = PathBuf::from(projected.items[1].src.strip_prefix("file:").unwrap());
        let mut changed = Doc::load(&path).unwrap();
        changed.name = "Edited in Church Show".into();
        changed.write_to(&path).unwrap();
        let edited = sync.item(&lib, &projected).unwrap();
        let new_source = edited.body["list"]["items"][1]["src"].as_str().unwrap();
        assert_ne!(new_source, source);
        let raw = std::fs::read(&edited.files[new_source.strip_prefix("file:blob:").unwrap()]).unwrap();
        let edited_doc: Doc = serde_json::from_slice(&raw).unwrap();
        assert_eq!(edited_doc.name, "Edited in Church Show");
        assert_eq!(edited_doc.background, clip.background);
        std::fs::remove_file(local_media).unwrap();
        assert!(personal_service_dependencies(&lib, &Presentations::default(), &projected, &Default::default()).is_err());
        drop(lib);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_native_presentation_receipt_requires_the_synced_generation_and_media() {
        let (root, lib) = library();
        let media = root.join("welcome.mp4");
        std::fs::write(&media, "fixture video").unwrap();
        let digest = churchshow::library::hash_file(&media).unwrap();
        let wire = json!({"doc": {
            "format": "bcog", "version": 1, "id": "planner-clip", "name": "Welcome",
            "size": {"w": 1920, "h": 1080}, "service_clip": true,
            "background": {"type": "image", "path": format!("media:{digest}")},
            "slides": [{"id": "opening"}],
        }});
        let pres = Presentations::default();
        let wire_hash = pres.hash(&wire);
        let mut local = synced_presentation(&wire["doc"]).unwrap();
        local.try_map_media_paths(|path| {
            *path = media.display().to_string();
            Ok(())
        }).unwrap();
        let path = root.join("Welcome.bcog");
        local.write_to(&path).unwrap();
        assert_eq!(pres.item(&local).unwrap().hash, wire_hash, "Planner omits defaults written by desktop");
        let mut entry = Entry::new("Welcome", &format!("file:{}", path.display()));
        entry.extra.insert("planner_clip_revision".into(), 3.into());
        let service = List {
            date: Some("2099-01-01".into()),
            items: vec![entry],
            ..Default::default()
        };
        let ready = |revision| HashMap::from([(&path, MaterializedPresentation {
            id: "planner-clip", revision, wire_hash: &wire_hash,
        })]);
        assert!(personal_service_dependencies(&lib, &pres, &service, &ready(2)).is_err());
        assert_eq!(personal_service_dependencies(&lib, &pres, &service, &ready(3)).unwrap(),
            BTreeMap::from([("planner-clip".into(), 3)]));

        local.name = "A different current document".into();
        local.write_to(&path).unwrap();
        assert!(personal_service_dependencies(&lib, &pres, &service, &ready(3)).is_err());
        local.name = "Welcome".into();
        local.write_to(&path).unwrap();
        std::fs::remove_file(media).unwrap();
        assert!(personal_service_dependencies(&lib, &pres, &service, &ready(3)).is_err());
        drop(lib);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_lane_path_from_another_computer_is_kept_but_never_read_or_uploaded() {
        let root = std::env::temp_dir().join(format!("lane-foreign-{}", uuid()));
        std::fs::create_dir_all(&root).unwrap();
        let secret = root.join("id_rsa");
        std::fs::write(&secret, b"PRIVATE").unwrap();
        let planted = format!("media:{}", secret.display());
        let network = r"media:\\evil\s\loop.mp4";
        let song = format!("song:{}", json!({"id": "s", "template": r"\\evil\s\Look.bcog"}));
        let screen = "screen:lobby";
        let mut wire = List { items: vec![section("Message")], ..Default::default() };
        let key = wire.sections()[0].key();
        for src in [&planted, network, &format!("file:{}", root.join("Old.bcog").display()), &song, "qr:{}"] {
            wire.lane_add(&key, screen, Entry::new("Item", src)).unwrap();
        }
        // The server can't call its own path trusted.
        wire.items[0].extra.get_mut("lanes").unwrap()[0]["items"][0][FOREIGN_SOURCE] = json!({"original": "x", "here": "y"});
        let sent: List = { let mut l = wire.clone(); l.items[0].extra.get_mut("lanes").unwrap()[0]["items"][0].as_object_mut().unwrap().remove(FOREIGN_SOURCE); l };

        let (library_root, lib) = library();
        let sync = Playlists { pres: Presentations::default(), committed: Box::new(|| {}) };
        let localize = |own: &[&str]| {
            let mut here = wire.clone();
            let own = own.iter().map(|s| s.to_string()).collect();
            localize_playlist(&mut here, &HashMap::new(), &Foreign::new(own, None, None), |_, _| panic!("no files"), |_| panic!("no clips")).unwrap();
            here
        };
        let here = localize(&[]);
        let items = here.lane(&key, screen).unwrap().items;
        assert_eq!(items.len(), 5, "nothing disappears from the playlist");
        assert_eq!(items[0].src, planted, "it still plays if the same file is here");
        assert_eq!(items[1].src, "media:loop.mp4", "a stranger's computer is never contacted");
        assert!(!items[3].src.contains("evil"));
        assert!(items[4].extra.get(FOREIGN_SOURCE).is_none());
        let out = sync.item(&lib, &here).unwrap();
        assert!(out.files.is_empty(), "nothing is uploaded");
        assert_eq!(out.body["list"], serde_json::to_value(&sent).unwrap(), "the server gets its own text back");
        assert!(!own_sources(std::slice::from_ref(&here)).contains(&planted), "coming twice doesn't make it ours");

        // A file this computer chose itself still syncs, also after the list comes back from the server.
        let mine = localize(&[&planted]);
        assert_eq!(sync.item(&lib, &mine).unwrap().files.values().collect::<Vec<_>>(), [&secret]);
        assert!(own_sources(std::slice::from_ref(&mine)).contains(&planted));
        // So does one the operator puts in that item afterwards.
        let chosen = root.join("loop.mp4");
        std::fs::write(&chosen, b"video").unwrap();
        let mut changed = here.clone();
        changed.items[0].extra.get_mut("lanes").unwrap()[0]["items"][0]["src"] = format!("media:{}", chosen.display()).into();
        let out = sync.item(&lib, &changed).unwrap();
        assert_eq!(out.files.values().collect::<Vec<_>>(), [&chosen]);
        assert!(!out.body.to_string().contains(FOREIGN_SOURCE));
        drop(lib);
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(library_root).unwrap();
    }

    #[test]
    fn screen_lane_media_keeps_legacy_source_and_stable_wire_hash() {
        let root = std::env::temp_dir().join(format!("lane-sync-{}", uuid()));
        std::fs::create_dir_all(&root).unwrap();
        let sent = root.join("from.mp4");
        let received = root.join("to.mp4");
        std::fs::write(&sent, b"fixture media").unwrap();
        std::fs::copy(&sent, &received).unwrap();
        let fallback = format!("media:{}", sent.display());
        let mut service = List { items: vec![section("Message")], ..Default::default() };
        let key = service.sections()[0].key();
        let screen = "screen:lobby";
        let mut video = Entry::new("Video", &fallback);
        video.extra.insert("future".into(), json!({"anything": "kept"}));
        service.lane_add(&key, screen, video).unwrap();
        let sync = Playlists { pres: Presentations::default(), committed: Box::new(|| {}) };
        let (library_root, lib) = library();
        let outgoing = sync.item(&lib, &service).unwrap();
        let source = &outgoing.body["list"]["items"][0]["lanes"][0]["items"][0];
        let sha = churchshow::library::hash_file(&sent).unwrap();
        assert_eq!(source["src"], fallback);
        assert_eq!(source[LANE_SYNC_SOURCE], format!("blob:{sha}"));
        assert_eq!(outgoing.files[&sha], sent);
        let mut remote: List = serde_json::from_value(outgoing.body["list"].clone()).unwrap();
        localize_playlist(&mut remote, &HashMap::new(), &Foreign::new(HashSet::new(), None, None), |digest, _| {
            assert_eq!(digest, sha);
            Ok(received.clone())
        }, |_| panic!("no Planner clip")).unwrap();
        let lane = remote.lane(&key, screen).unwrap();
        assert_eq!(lane.items[0].src, format!("media:{}", received.display()));
        assert_eq!(lane.items[0].extra["future"], json!({"anything": "kept"}));
        let resent = sync.item(&lib, &remote).unwrap();
        assert_eq!(resent.body["list"], outgoing.body["list"]);
        assert_eq!(resent.hash, outgoing.hash);
        assert_eq!(resent.files[&sha], received);
        std::fs::remove_dir_all(root).unwrap();
        drop(lib);
        std::fs::remove_dir_all(library_root).unwrap();
    }
}

// ------------------------------------------------------------------ playlists

/// Church Show's playlists (playlists.json). On the server a playlist is `{ list, files }`:
/// presentations are `presentation:<id>` and media files `blob:<sha256>`, so they find the
/// same things on another computer. Bible verses and songs are already self-contained.
/// Only `list` counts as a change. Comes after presentations, whose files it looks up.
pub struct Playlists {
    pres: Presentations,
    committed: Box<dyn Fn() + Send + Sync>,
}

/// Visits Main and the items of every lane without rewriting the lane's own settings.
fn map_playlist_items(
    list: &mut crate::oplist::List,
    mut map: impl FnMut(crate::oplist::Entry, bool) -> Result<Option<crate::oplist::Entry>>,
) -> Result<()> {
    let mut kept = Vec::with_capacity(list.items.len());
    for entry in std::mem::take(&mut list.items) {
        let Some(mut entry) = map(entry, false)? else { continue };
        if entry.is_section()
            && let Some(lanes) = entry.extra.get_mut("lanes").and_then(Value::as_array_mut)
        {
            for lane in lanes {
                let Some(items) = lane.get_mut("items").and_then(Value::as_array_mut) else { continue };
                let mut lane_items = Vec::with_capacity(items.len());
                for raw in std::mem::take(items) {
                    let Ok(item) = serde_json::from_value::<crate::oplist::Entry>(raw.clone()) else {
                        lane_items.push(raw);
                        continue;
                    };
                    if let Some(item) = map(item, true)? {
                        lane_items.push(serde_json::to_value(item)?);
                    }
                }
                *items = lane_items;
            }
        }
        kept.push(entry);
    }
    list.items = kept;
    Ok(())
}

// 0.41 keeps lane items as JSON and only reads their src. Store the portable
// reference alongside that src, and remember the wire fallback only on disk.
pub(crate) const LANE_SYNC_SOURCE: &str = "laneSyncSource";
pub(crate) const LANE_SYNC_LOCAL: &str = "laneSyncLocal";

/// On a lane item whose file path came from another computer and has no portable reference:
/// `{"original": the text the server has, "here": the src this computer uses}`. While the item keeps that src, its
/// file is never read for sync, and the server gets its own text back. Never sent. Without this, anyone who can
/// write to the account could name a file here and have it uploaded.
pub(crate) const FOREIGN_SOURCE: &str = "laneSyncForeign";

/// Decides which sources from the server name a file on another computer.
pub(crate) struct Foreign<'a> {
    /// The sources this computer already uses for files it chose itself: they stay its own.
    own: HashSet<String>,
    lib_dir: Option<&'a Path>,
    /// The folders the operator chose (a network drive among them is a computer this one knows).
    trusted: Vec<&'a Path>,
}

impl<'a> Foreign<'a> {
    pub(crate) fn new(own: HashSet<String>, lib_dir: Option<&'a Path>, media_dir: Option<&'a Path>) -> Foreign<'a> {
        Foreign { own, lib_dir, trusted: lib_dir.into_iter().chain(media_dir).collect() }
    }

    /// Marks a lane item (`fields`: everything but its src) if its src names another computer's file.
    pub(crate) fn mark(&self, src: &mut String, fields: &mut serde_json::Map<String, Value>) {
        fields.remove(FOREIGN_SOURCE);
        if self.own.contains(src.as_str()) || src.starts_with(planner_clips::SOURCE) {
            return;
        }
        let here = if let Some((kind, path)) = ["media:", "file:"].iter().find_map(|k| Some((*k, src.strip_prefix(k)?))) {
            if churchshow::media::may_open(Path::new(path), &self.trusted) {
                src.clone()
            } else {
                // Shown as missing: looking for it would contact a computer this one doesn't know.
                format!("{kind}{}", churchshow::media::file_name_any(path))
            }
        } else if let Some((kind, json)) = ["song:", "scripture:", "trivia:"].iter().find_map(|k| Some((*k, src.strip_prefix(k)?))) {
            let Ok(mut spec) = serde_json::from_str::<Value>(json) else { return };
            let before = spec.clone();
            safe_template(&mut spec, self.lib_dir);
            if spec == before {
                return;
            }
            format!("{kind}{spec}")
        } else {
            return;
        };
        fields.insert(FOREIGN_SOURCE.into(), json!({ "original": src, "here": here }));
        *src = here;
    }
}

/// Takes the mark off an item on its way to the server: the text to send in place of its src, if the item still
/// uses the source it came with.
pub(crate) fn take_foreign(src: &str, fields: &mut serde_json::Map<String, Value>) -> Option<String> {
    let mark = fields.remove(FOREIGN_SOURCE)?;
    (mark["here"].as_str() == Some(src)).then(|| mark["original"].as_str().map(str::to_string)).flatten()
}

/// Runs `f` on the src and other fields of every item in stored lanes (`[{ "items": [...] }]`).
pub(crate) fn each_lane_item(lanes: &mut Value, mut f: impl FnMut(&mut String, &mut serde_json::Map<String, Value>)) {
    let items = lanes.as_array_mut().into_iter().flatten().filter_map(|l| l.get_mut("items")?.as_array_mut()).flatten();
    for item in items.filter_map(Value::as_object_mut) {
        let Some(mut src) = item.get("src").and_then(Value::as_str).map(str::to_string) else { continue };
        f(&mut src, item);
        item.insert("src".into(), src.into());
    }
}

/// The sources this computer's playlists and starting lanes use, without the ones that came from another computer.
pub(crate) fn own_sources(lists: &[crate::oplist::List]) -> HashSet<String> {
    let mut own = HashSet::new();
    let mut add = |src: &mut String, fields: &mut serde_json::Map<String, Value>| {
        if take_foreign(src, fields).is_none() {
            own.insert(src.clone());
        }
    };
    for entry in lists.iter().flat_map(|l| &l.items) {
        let mut entry = entry.clone();
        if let Some(lanes) = entry.extra.get_mut("lanes") {
            each_lane_item(lanes, &mut add);
        }
        add(&mut entry.src, &mut entry.extra);
    }
    for lanes in crate::servicesections::stored_lanes().as_array_mut().into_iter().flatten().filter_map(|s| s.get_mut("lanes")) {
        each_lane_item(lanes, &mut add);
    }
    own
}

fn portable_lane_source(src: &str) -> bool {
    src.strip_prefix("presentation:").is_some_and(|id| !id.is_empty())
        || src.strip_prefix("blob:").is_some_and(is_sha)
}

fn encode_lane_source(entry: &mut crate::oplist::Entry, portable: Option<String>) {
    let local = entry.extra.remove(LANE_SYNC_LOCAL);
    let existing = entry.extra.get(LANE_SYNC_SOURCE)
        .and_then(Value::as_str).filter(|src| portable_lane_source(src));
    let remembered = local.as_ref().filter(|local| local["resolved"].as_str() == Some(entry.src.as_str()));
    let encoded = portable.as_deref().or_else(|| remembered.and(existing));
    if existing.is_none() && remembered.and_then(|local| local["wire"].as_str()) == encoded
        && let Some(src) = encoded
    {
        entry.src = src.to_owned();
        return;
    }
    if let Some(src) = encoded {
        if remembered.is_some() && existing == Some(src)
            && let Some(fallback) = remembered.and_then(|local| local["wire"].as_str())
        {
            entry.src = fallback.to_string();
        }
        entry.extra.insert(LANE_SYNC_SOURCE.into(), src.into());
    } else if existing.is_some() && local.is_some() {
        entry.extra.remove(LANE_SYNC_SOURCE);
    }
}

/// An item's look ("template" in a song, passage or trivia source, or on a presentation item) as it
/// goes to the server: a synced presentation (a look clip or a theme) by its record,
/// "presentation:<id>". Anything else goes as it is, and safe_template drops it on arrival.
fn templates_to_wire(entry: &mut crate::oplist::Entry, by_path: &HashMap<PathBuf, String>) {
    map_templates(entry, |t| {
        let p = std::path::Path::new(t);
        by_path.get(&std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())).map(|id| format!("presentation:{id}"))
    });
}

/// The other way: "presentation:<id>" becomes the file once that presentation is here (until then it
/// stays, and the item shows in the default look). Returns whether anything changed.
fn templates_from_wire(entry: &mut crate::oplist::Entry, paths: &HashMap<String, PathBuf>) -> bool {
    map_templates(entry, |t| t.strip_prefix("presentation:").and_then(|id| paths.get(id)).map(|p| p.display().to_string()))
}

/// Changes each look an item names with `f` (None: leave it). Section headings keep their own templates.
fn map_templates(entry: &mut crate::oplist::Entry, mut f: impl FnMut(&str) -> Option<String>) -> bool {
    let mut changed = false;
    if let Some((kind, json)) = ["song:", "scripture:", "trivia:"].iter().find_map(|k| entry.src.strip_prefix(k).map(|j| (*k, j)))
        && let Ok(mut spec) = serde_json::from_str::<Value>(json)
        && let Some(new) = spec.get("template").and_then(Value::as_str).and_then(&mut f)
    {
        spec["template"] = new.into();
        entry.src = format!("{kind}{spec}");
        changed = true;
    }
    if !entry.is_section()
        && let Some(new) = entry.extra.get("template").and_then(Value::as_str).and_then(&mut f)
    {
        entry.extra.insert("template".into(), new.into());
        changed = true;
    }
    changed
}

fn relink_presentation(entry: &mut crate::oplist::Entry, paths: &HashMap<String, PathBuf>) {
    if let Some(path) = entry.src.strip_prefix("presentation:").and_then(|id| paths.get(id)) {
        entry.src = format!("file:{}", path.display());
        if let Some(local) = entry.extra.get_mut(LANE_SYNC_LOCAL).and_then(Value::as_object_mut) {
            local.insert("resolved".into(), entry.src.clone().into());
        }
    }
}

fn localize_playlist(
    list: &mut crate::oplist::List,
    paths: &HashMap<String, PathBuf>,
    foreign: &Foreign,
    mut fetch: impl FnMut(&str, &str) -> Result<PathBuf>,
    mut fetch_clip: impl FnMut(&str) -> Result<PathBuf>,
) -> Result<()> {
    map_playlist_items(list, |mut entry, lane| {
        entry.extra.remove(FOREIGN_SOURCE);
        templates_from_wire(&mut entry, paths);
        if let Some(sha) = entry.src.strip_prefix(planner_clips::SOURCE) {
            entry.src = format!("file:{}", fetch_clip(sha)?.display());
        } else if lane {
            entry.extra.remove(LANE_SYNC_LOCAL);
            let portable = entry.extra.get(LANE_SYNC_SOURCE).and_then(Value::as_str)
                .filter(|src| portable_lane_source(src))
                .or_else(|| portable_lane_source(&entry.src).then_some(entry.src.as_str()))
                .map(str::to_owned);
            if let Some(portable) = portable {
                let fallback = std::mem::replace(&mut entry.src, portable);
                if let Some(sha) = entry.src.strip_prefix("blob:") {
                    entry.src = format!("media:{}", fetch(sha, "media")?.display());
                } else {
                    relink_presentation(&mut entry, paths);
                }
                entry.extra.insert(LANE_SYNC_LOCAL.into(), json!({"wire": fallback, "resolved": entry.src}));
            } else {
                // Kept, unlike an ordinary item: 0.41 sent only the path, and dropping it here would remove the
                // item everywhere.
                foreign.mark(&mut entry.src, &mut entry.extra);
            }
        } else if entry.src.starts_with("presentation:") {
            // Keep an unresolved presentation ID so a later pass can link it.
            relink_presentation(&mut entry, paths);
        } else if let Some(sha) = entry.src.strip_prefix("blob:") {
            if !is_sha(sha) {
                return Ok(None);
            }
            entry.src = format!("media:{}", fetch(sha, "media")?.display());
        } else if let Some((kind, json)) = ["song:", "scripture:", "trivia:"].iter()
            .find_map(|kind| entry.src.strip_prefix(kind).map(|json| (*kind, json)))
        {
            let Ok(mut value) = serde_json::from_str::<Value>(json) else { return Ok(None) };
            safe_template(&mut value, foreign.lib_dir);
            entry.src = format!("{kind}{value}");
        } else if !entry.is_section() && !entry.src.starts_with("qr:") && !entry.src.starts_with("countdown:") {
            // A file path from another computer never points to a file here.
            return Ok(None);
        }
        if let Some(background) = entry.extra.remove("background")
            && let Some(sha) = background.as_str().and_then(|s| s.strip_prefix("blob:")).filter(|sha| is_sha(sha))
        {
            let path = fetch(sha, "background")?;
            entry.extra.insert("background".into(), path.display().to_string().into());
        }
        Ok(Some(entry))
    })
}

impl Playlists {
    /// A playlist as it goes to the server.
    fn item(&self, lib: &Library, l: &crate::oplist::List) -> Result<Item> {
        // Each presentation by its file, as the file system spells it (once per playlist).
        let by_path: HashMap<PathBuf, String> = self.pres.paths.lock().unwrap().iter().map(|(id, p)| (std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()), id.clone())).collect();
        let (mut files, mut names) = (BTreeMap::new(), serde_json::Map::new());
        let mut list = l.clone();
        list.id = String::new();
        map_playlist_items(&mut list, |mut e, lane| {
            // A path from another computer: nothing is read from it here.
            let foreign = take_foreign(&e.src, &mut e.extra);
            let own = if foreign.is_some() { "" } else { e.src.as_str() };
            let clip = match own.strip_prefix("file:") {
                Some(path) => planner_clips::export(lib, &self.pres, std::path::Path::new(path), &mut files, &mut names)?,
                None => None,
            };
            let portable = if let Some(f) = own.strip_prefix("file:") {
                let f = std::path::Path::new(f);
                by_path.get(&std::fs::canonicalize(f).unwrap_or_else(|_| f.to_path_buf()))
                    .map(|id| format!("presentation:{id}"))
            } else if let Some(f) = own.strip_prefix("media:").map(PathBuf::from) {
                self.pres.sha(&f).map(|sha| {
                    names.insert(sha.clone(), file_name(&f).into());
                    let src = format!("blob:{sha}");
                    files.insert(sha, f);
                    src
                })
            } else {
                None
            };
            if let Some(src) = clip {
                e.src = src;
                e.extra.remove(LANE_SYNC_LOCAL);
                e.extra.remove(LANE_SYNC_SOURCE);
            } else if lane {
                encode_lane_source(&mut e, portable);
            } else if let Some(src) = portable {
                e.src = src;
            }
            // An item's background goes as its file too.
            if let Some(f) = e.extra.get("background").and_then(|v| v.as_str()).map(PathBuf::from) {
                match self.pres.sha(&f) {
                    Some(sha) => {
                        names.insert(sha.clone(), file_name(&f).into());
                        e.extra.insert("background".into(), format!("blob:{sha}").into());
                        files.insert(sha, f);
                    }
                    None => {
                        e.extra.remove("background");
                    }
                }
            }
            templates_to_wire(&mut e, &by_path);
            if let Some(original) = foreign {
                e.src = original;
            }
            Ok(Some(e))
        })?;
        let list = serde_json::to_value(&list)?;
        Ok(Item { name: l.name.clone(), hash: hash(&list), body: json!({ "list": list, "files": names }), files })
    }
}

impl Kind for Playlists {
    fn name(&self) -> &'static str {
        "playlist"
    }

    fn local(&self, lib: &Library) -> Result<BTreeMap<String, Item>> {
        let paths = self.pres.paths.lock().unwrap().clone();
        // Older playlists get their ids (and lose a day in their names), and items whose
        // presentation has arrived since point at its file.
        crate::oplist::tidy_stored()?;
        let mut lists = crate::oplist::read_personal();
        let can_relink = |src: &str| src.strip_prefix("presentation:").is_some_and(|id| paths.contains_key(id));
        let look_arrived = |list: &crate::oplist::List| {
            let mut copy = list.clone();
            let mut any = false;
            let _ = map_playlist_items(&mut copy, |mut entry, _| {
                any |= templates_from_wire(&mut entry, &paths);
                Ok(Some(entry))
            });
            any
        };
        if lists.iter().any(|list| list.item_sources().any(can_relink) || look_arrived(list)) {
            lists = crate::oplist::update_personal(|lists| {
                for list in lists.iter_mut() {
                    map_playlist_items(list, |mut entry, _| {
                        relink_presentation(&mut entry, &paths);
                        templates_from_wire(&mut entry, &paths);
                        Ok(Some(entry))
                    })?;
                }
                Ok(lists.clone())
            })?;
            (self.committed)();
        }
        lists.iter().map(|l| Ok((l.id.clone(), self.item(lib, l)?))).collect()
    }

    fn hash(&self, body: &Value) -> String {
        hash(&body["list"])
    }

    fn apply(&self, lib: &Library, client: &Client, id: &str, body: &Value) -> Result<Item> {
        let mut list: crate::oplist::List = serde_json::from_value(body["list"].clone())?;
        list.id = id.into();
        let paths = self.pres.paths.lock().unwrap().clone();
        let settings = crate::settings::Settings::load();
        let (lib_dir, media_dir) = (std::fs::canonicalize(settings.library_dir()).ok(), settings.media_dir());
        let foreign = Foreign::new(own_sources(&crate::oplist::read_personal()), lib_dir.as_deref(), Some(&media_dir));
        let fetch = |sha: &str, fallback: &str| {
            let name = body["files"][sha].as_str().unwrap_or(fallback);
            self.pres.fetch(lib, client, sha, name)
        };
        localize_playlist(&mut list, &paths, &foreign, fetch, |sha| {
            planner_clips::materialize(lib, id, sha, fetch)
        })?;
        // From an older Church Show, a service's day may still be in its name.
        crate::oplist::tidy(std::slice::from_mut(&mut list));
        let list = crate::oplist::update_personal(move |lists| {
            match lists.iter_mut().find(|l| l.id == list.id) {
                Some(l) => *l = list.clone(),
                None => lists.push(list.clone()),
            }
            Ok(list)
        })?;
        (self.committed)();
        self.item(lib, &list)
    }

    fn remove(&self, _lib: &Library, id: &str) -> Result<()> {
        crate::oplist::update_personal(|lists| {
            lists.retain(|l| l.id != id);
            Ok(())
        })?;
        (self.committed)();
        Ok(())
    }

    fn copy(&self, body: &Value, _id: &str, device: &str) -> Value {
        let mut b = body.clone();
        b["list"]["name"] = conflict_name(b["list"]["name"].as_str().unwrap_or_default(), device).into();
        b
    }
}

// ------------------------------------------------------------------ the syncer

/// What the Account section shows about sync.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Status {
    pub syncing: bool,
    /// When the last pass finished without a problem (Unix seconds).
    pub last_ok: Option<i64>,
    pub error: Option<String>,
    /// Files left out because they're too big to send.
    pub skipped: Vec<String>,
    /// Files coming from the server now, by SHA-256.
    pub downloads: BTreeMap<String, Download>,
    /// Sync is waiting (a project is open).
    pub paused: bool,
}

pub struct Syncer {
    account: Arc<Account>,
    pres: Presentations,
    kinds: Vec<Box<dyn Kind>>,
    status: Mutex<Status>,
    poke: (Mutex<bool>, Condvar),
    /// Something changed for the Account section.
    changed: Box<dyn Fn() + Send + Sync>,
    /// Items were put in from the server (the library needs reloading).
    applied: Box<dyn Fn() + Send + Sync>,
    /// One pass at a time.
    running: Mutex<()>,
}

impl Syncer {
    pub fn new(account: Arc<Account>, changed: impl Fn() + Send + Sync + 'static, applied: impl Fn() + Send + Sync + 'static, playlists_committed: impl Fn() + Send + Sync + 'static) -> Arc<Syncer> {
        let pres = Presentations::default();
        let changed: Arc<dyn Fn() + Send + Sync> = Arc::new(changed);
        *pres.notify.lock().unwrap() = Some(changed.clone());
        Arc::new(Syncer {
            account,
            kinds: vec![
                Box::new(Songs),
                Box::new(pres.clone()),
                Box::new(Playlists { pres: pres.clone(), committed: Box::new(playlists_committed) }),
                Box::new(crate::filesync::MediaFolders::new(pres.clone())),
                Box::new(crate::filesync::Bibles::new(pres.clone())),
                Box::new(crate::servicesections::ServiceSections),
                Box::new(crate::servicesections::ServiceLanes),
                Box::new(crate::lanelist::LaneList),
                Box::new(crate::triviastore::TriviaStore),
                Box::new(crate::triviagames::TriviaGames),
            ],
            pres,
            status: Mutex::new(Status::default()),
            poke: (Mutex::new(false), Condvar::new()),
            changed: Box::new(move || changed()),
            applied: Box::new(applied),
            running: Mutex::new(()),
        })
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.lock().unwrap().clone();
        s.downloads = self.pres.downloads.lock().unwrap().clone();
        s
    }

    /// A sync pass must see either the personal workspace or the project marker.
    pub fn with_workspace_switch<T>(&self, switch: impl FnOnce() -> Result<T>) -> Result<T> {
        let _pass = self.running.lock().unwrap();
        switch()
    }

    /// Syncs soon (after a local change, Sync Now, or signing in).
    pub fn poke(&self) {
        *self.poke.0.lock().unwrap() = true;
        self.poke.1.notify_all();
    }

    /// Syncs every 30 seconds while signed in, and right away when poked.
    pub fn start(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("library sync".into())
            .spawn(move || loop {
                let Some(me) = weak.upgrade() else { return };
                if let Some(client) = me.account.signed_in_client() {
                    me.pass(&client);
                }
                let (lock, cv) = &me.poke;
                let mut poked = lock.lock().unwrap();
                if !*poked {
                    poked = cv.wait_timeout(poked, Duration::from_secs(30)).unwrap().0;
                }
                *poked = false;
            })
            .ok();
    }

    fn set(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.status.lock().unwrap());
        (self.changed)();
    }

    /// One pass: pull, then push.
    pub fn pass(&self, client: &Client) {
        let Ok(_one) = self.running.try_lock() else { return };
        // A project has its own copy of the library: syncing it would replace (or delete)
        // what's on your other computers. Sync waits until the project is closed.
        if churchshow::bible::project_workspace().is_some() {
            self.set(|s| {
                s.syncing = false;
                s.paused = true;
            });
            return;
        }
        self.set(|s| {
            s.syncing = true;
            s.paused = false;
        });
        let result = self.pass_inner(client);
        if let Ok(true) = result {
            (self.applied)();
        }
        self.set(|s| {
            s.syncing = false;
            match result {
                Ok(_) => {
                    s.last_ok = Some(churchshow::platform::unix_now());
                    s.error = None;
                    s.skipped = self.pres.skipped.lock().unwrap().iter().cloned().collect();
                }
                Err(e) => s.error = Some(format!("{e:#}")),
            }
        });
    }

    /// Returns whether anything was put in from the server.
    fn pass_inner(&self, client: &Client) -> Result<bool> {
        let lib = Library::open_default().context("the library couldn't be opened")?;
        let spaces = client.spaces().map_err(|e| anyhow::anyhow!(e.message()))?;
        let space = spaces.spaces.iter().find(|s| s.kind == "personal").context("the server didn't list your personal folder")?.id.clone();
        // Where this computer is in the server's changes; a new server, account or
        // restored backup starts over.
        let key = client.name().sync_key(&space);
        start_over_after_another_server(&lib, &key)?;
        let saved = lib.pref(&key)?.unwrap_or(Value::Null);
        let mut since = saved["since"].as_i64().unwrap_or(0);
        // A kind this version added: changes skipped before it knew them come again (ones
        // already seen are passed over by their revision).
        let kinds: Vec<&str> = self.kinds.iter().map(|k| k.name()).collect();
        let known: Vec<&str> = saved["kinds"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        if kinds.iter().any(|k| !known.contains(k)) {
            since = 0;
        }
        if saved["epoch"].as_str() != Some(spaces.epoch.as_str()) {
            lib.clear_sync_state()?;
            since = 0;
        }
        let mut sides = Vec::new();
        for kind in &self.kinds {
            sides.push(Side { local: kind.local(&lib)?, state: lib.sync_state(kind.name())? });
        }
        let pass = Pass { lib: &lib, client, space: &space, device: self.account.device_name() };
        let mut applied = false;

        // Pull. A change that can't be put in here stops the pull at it (the push below still runs) and is tried
        // again next pass; one that fails three passes in a row is passed over (and logged), so one bad record
        // never stops syncing for good.
        let fail_key = client.name().sync_fail_key(&space);
        let mut fails: serde_json::Map<String, Value> = lib.pref(&fail_key)?.and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let mut stuck = None;
        'pull: loop {
            let page = client.changes(&space, since).map_err(|e| anyhow::anyhow!(e.message()))?;
            // The server was restored from a backup mid-pass: the next pass starts over.
            anyhow::ensure!(page.epoch == spaces.epoch, "the server was restored from a backup while syncing");
            for r in &page.changes {
                let Some(i) = self.kinds.iter().position(|k| k.name() == r.kind) else { continue };
                match pass.take_remote(self.kinds[i].as_ref(), &mut sides[i], r.clone()) {
                    Ok(got) => applied |= got,
                    Err(e) => {
                        let id = format!("{}:{}:{}", r.kind, r.id, r.rev);
                        let tries = fails.get(&id).and_then(Value::as_u64).unwrap_or(0) + 1;
                        if tries >= 3 {
                            eprintln!("warning: sync: passed over {id} after {tries} tries: {e}");
                            fails.remove(&id);
                            continue;
                        }
                        fails.insert(id, tries.into());
                        lib.set_pref(&fail_key, &Value::Object(fails.clone()))?;
                        stuck = Some(e);
                        break 'pull;
                    }
                }
            }
            anyhow::ensure!(!page.more || page.upto > since, "the sync server sent the same changes again");
            since = page.upto;
            lib.set_pref(&key, &json!({ "epoch": spaces.epoch, "since": since, "kinds": kinds }))?;
            if !page.more {
                break;
            }
        }
        if stuck.is_none() {
            lib.set_pref(&fail_key, &json!({}))?;
        }

        // Push.
        for (kind, side) in self.kinds.iter().zip(sides.iter_mut()) {
            applied |= pass.push(kind.as_ref(), side)?;
        }
        // Files still to come (big videos last, after everything else is in).
        if applied {
            (self.applied)();
        }
        let mut problem = None;
        for kind in &self.kinds {
            match kind.after(&lib, client) {
                Ok(got) => applied |= got,
                Err(e) => problem = problem.or(Some(e)),
            }
        }
        if crate::teams::planner_enabled(client) {
            self.acknowledge_planner_services(&lib, client, &spaces.epoch, &sides);
        }
        // Shared with me: other people's shared folders (a problem there doesn't stop your own sync).
        match crate::sharedsync::pass(client, &spaces) {
            Ok(true) => (self.applied)(),
            Ok(false) => {}
            Err(e) => eprintln!("warning: shared with me: {e:#}"),
        }
        if let Some(e) = stuck {
            return Err(anyhow::anyhow!("A change from the sync server couldn't be put in on this computer ({e}). Your changes were sent; it's tried again on the next sync."));
        }
        problem.map_or(Ok(applied), Err)
    }

    fn acknowledge_planner_services(&self, lib: &Library, client: &Client, epoch: &str, sides: &[Side]) {
        let Some(playlist_index) = self.kinds.iter().position(|kind| kind.name() == "playlist") else { return };
        let Some(presentation_index) = self.kinds.iter().position(|kind| kind.name() == "presentation") else { return };
        // Relink playlists whose standalone presentations arrived later in the pull.
        let Ok(local) = self.kinds[playlist_index].local(lib) else { return };
        let paths = self.pres.paths.lock().unwrap().clone();
        let presentation_side = &sides[presentation_index];
        let ready_presentations: HashMap<_, _> = presentation_side.local.iter().filter_map(|(id, item)| {
            let (revision, hash) = presentation_side.state.get(id)?;
            (*revision > 0 && *hash == item.hash).then_some((
                paths.get(id)?,
                MaterializedPresentation { id, revision: *revision, wire_hash: hash },
            ))
        }).collect();
        let services = crate::oplist::read_personal().into_iter().filter_map(|list| {
            if !list.is_dated() {
                return None;
            }
            let (revision, hash) = sides[playlist_index].state.get(&list.id)?;
            let item = local.get(&list.id)?;
            if *revision <= 0 || item.hash != *hash || !item.files.values().all(|file| file.is_file()) {
                return None;
            }
            let presentations = personal_service_dependencies(lib, &self.pres, &list, &ready_presentations).ok()?;
            Some(crate::teams::PersonalReady { service: list.id, revision: *revision, presentations })
        }).collect();
        crate::teams::planner_personal_ready(client, epoch, services);
    }
}

struct MaterializedPresentation<'a> {
    id: &'a str,
    revision: i64,
    wire_hash: &'a str,
}

/// Check the committed playback paths and collect the precise native revisions in
/// use. An unresolved presentation stays in the playlist until the file arrives.
fn personal_service_dependencies(
    lib: &Library,
    presentations: &Presentations,
    list: &crate::oplist::List,
    ready_presentations: &HashMap<&PathBuf, MaterializedPresentation<'_>>,
) -> Result<BTreeMap<String, i64>> {
    use std::path::Path;
    let mut list = list.clone();
    let mut dependencies = BTreeMap::new();
    map_playlist_items(&mut list, |entry, _| {
        if let Some(path) = entry.src.strip_prefix("file:") {
            let path = PathBuf::from(path);
            let native = ready_presentations.get(&path);
            anyhow::ensure!(native.is_some() || planner_clips::is_local(lib, &path), "The presentation is still syncing.");
            let mut clip = Doc::load(&path)?;
            clip.try_map_media_paths(|media| {
                anyhow::ensure!(Path::new(media).is_file(), "The presentation media is still syncing.");
                Ok(())
            })?;
            if let Some(native) = native {
                let needed = entry.extra.get("planner_clip_revision").and_then(Value::as_i64).unwrap_or_default();
                anyhow::ensure!(
                    native.revision >= needed && presentations.item(&clip)?.hash == native.wire_hash,
                    "The presentation revision is still syncing."
                );
                dependencies.insert(native.id.to_owned(), native.revision);
            }
        } else if let Some(path) = entry.src.strip_prefix("media:") {
            anyhow::ensure!(Path::new(path).is_file(), "The service media is still syncing.");
        } else {
            anyhow::ensure!(
                ["section:", "song:", "scripture:", "trivia:", "qr:", "countdown:"].iter().any(|kind| entry.src.starts_with(kind)),
                "The service contains an unresolved item."
            );
        }
        if let Some(background) = entry.extra.get("background").and_then(Value::as_str) {
            anyhow::ensure!(Path::new(background).is_file(), "The service background is still syncing.");
        }
        Ok(Some(entry))
    })?;
    Ok(dependencies)
}

/// One kind's items here, and what each was when it last matched the server.
struct Side {
    local: BTreeMap<String, Item>,
    state: HashMap<String, (i64, String)>,
}

struct Pass<'a> {
    lib: &'a Library,
    client: &'a Client,
    space: &'a str,
    device: String,
}

/// A body bigger than this goes to the server as a file.
const BODY_LIMIT: usize = 200 * 1024;

impl Pass<'_> {
    fn err(e: crate::sync_client::Refused) -> anyhow::Error {
        anyhow::anyhow!(e.message())
    }

    /// Takes a change from the server. If the item also changed here since it last
    /// matched, this computer's version is kept as a copy first.
    fn take_remote(&self, kind: &dyn Kind, side: &mut Side, mut r: Record) -> Result<bool> {
        let last = side.state.get(&r.id).cloned();
        if last.as_ref().is_some_and(|(rev, _)| *rev >= r.rev) {
            return Ok(false);
        }
        if let (None, Some(sha), false) = (&r.body, r.blob.clone(), r.deleted) {
            r.body = Some(self.download_body(&sha)?);
        }
        let changed_here = match (&last, side.local.get(&r.id)) {
            (Some((_, h)), Some(item)) => *h != item.hash,
            (None, Some(_)) => true,
            _ => false, // removed here: the server's version wins
        };
        let mut merged = None;
        if changed_here {
            let here = &side.local[&r.id];
            let same = r.body.as_ref().is_some_and(|b| kind.hash(b) == here.hash);
            if !same {
                merged = r.body.as_ref().and_then(|b| kind.merge(&here.body, b));
            }
            if !same && merged.is_none() && kind.keep_copies() {
                let id = uuid();
                let item = kind.apply(self.lib, self.client, &id, &kind.copy(&here.body, &id, &self.device))?;
                side.local.insert(id, item);
            }
        }
        match (&r.body, r.deleted) {
            (Some(body), false) => {
                // A merge goes back up (it differs from the server's).
                let item = kind.apply(self.lib, self.client, &r.id, merged.as_ref().unwrap_or(body))?;
                // Matched as the server has it: if putting it in changed it here (a
                // playlist renamed to not clash), that change goes back up.
                let h = kind.hash(body);
                self.lib.set_sync_state(kind.name(), &r.id, r.rev, &h)?;
                side.state.insert(r.id.clone(), (r.rev, h));
                side.local.insert(r.id.clone(), item);
            }
            _ => {
                if side.local.remove(&r.id).is_some() {
                    kind.remove(self.lib, &r.id)?;
                }
                self.lib.forget_sync_state(kind.name(), &r.id)?;
                side.state.remove(&r.id);
            }
        }
        Ok(true)
    }

    fn download_body(&self, sha: &str) -> Result<Value> {
        let tmp = self.lib.incoming()?;
        anyhow::ensure!(is_sha(sha), "the server sent a damaged file reference");
        let got = self.client.download(sha, &tmp, MAX_BODY, &|_, _| {}).map_err(Self::err).and_then(|_| Ok(std::fs::read(&tmp)?));
        let _ = std::fs::remove_file(&tmp);
        Ok(serde_json::from_slice(&got?)?)
    }

    /// The op that sends an item (a big body goes up as a file first).
    fn op(&self, kind: &dyn Kind, id: &str, base_rev: i64, item: &Item) -> Result<Value> {
        let refs: Vec<&String> = item.files.keys().collect();
        let mut op = json!({ "op_id": uuid(), "id": id, "space": self.space, "kind": kind.name(), "base_rev": base_rev, "name": item.name, "refs": refs });
        let bytes = serde_json::to_vec(&item.body)?;
        if bytes.len() > BODY_LIMIT {
            let tmp = self.lib.incoming()?;
            std::fs::write(&tmp, &bytes)?;
            let sha = hex(Sha256::digest(&bytes).as_slice());
            let sent = self.client.upload(&tmp, &sha, bytes.len() as u64, Arc::new(|_| {}));
            let _ = std::fs::remove_file(&tmp);
            sent.map_err(Self::err)?;
            op["blob"] = sha.into();
        } else {
            op["body"] = item.body.clone();
        }
        Ok(op)
    }

    /// Sends new, changed and removed items. Returns whether anything was put in (a
    /// conflict takes the server's version).
    fn push(&self, kind: &dyn Kind, side: &mut Side) -> Result<bool> {
        // (id, the hash sent or "" for a delete, op)
        let mut ops = Vec::new();
        for (id, item) in &side.local {
            match side.state.get(id) {
                Some((_, last)) if *last == item.hash => {}
                st => ops.push((id.clone(), item.hash.clone(), self.op(kind, id, st.map_or(0, |s| s.0), item)?)),
            }
        }
        let gone: Vec<(&String, &i64)> = side.state.iter().filter(|(id, _)| !side.local.contains_key(*id)).map(|(id, (rev, _))| (id, rev)).collect();
        // Something here couldn't be read: nothing is deleted on other computers this pass.
        // Nor when most of a kind vanished at once (a library folder that isn't there).
        let mass = gone.len() > 5 && gone.len() * 2 > side.state.len();
        anyhow::ensure!(!mass, "most of your {}s are missing on this computer, so nothing was deleted on your other computers. Check that the library folder is there", kind.name());
        if kind.complete() {
            for (id, rev) in gone {
                ops.push((id.clone(), String::new(), json!({ "op_id": uuid(), "id": id, "space": self.space, "kind": kind.name(), "base_rev": rev, "deleted": true })));
            }
        }
        let mut applied = false;
        let mut retried = false;
        while !ops.is_empty() {
            let mut again = Vec::new();
            for chunk in ops.chunks(100) {
                let results = self.client.push(chunk.iter().map(|(_, _, op)| op.clone()).collect()).map_err(Self::err)?;
                let mut by_op: HashMap<String, Outcome> = results.into_iter().map(|r| (r.op_id, r.outcome)).collect();
                for (id, h, op) in chunk {
                    // No answer for this one: it goes again next pass.
                    let Some(outcome) = by_op.remove(op["op_id"].as_str().unwrap_or_default()) else { continue };
                    let name = || side.local.get(id).map_or(id.clone(), |i| i.name.clone());
                    match outcome {
                        Outcome::Ok { .. } if h.is_empty() => {
                            self.lib.forget_sync_state(kind.name(), id)?;
                            side.state.remove(id);
                        }
                        Outcome::Ok { rev, .. } => {
                            self.lib.set_sync_state(kind.name(), id, rev, h)?;
                            side.state.insert(id.clone(), (rev, h.clone()));
                        }
                        // Someone else changed it first: keep ours as a copy, take theirs.
                        Outcome::Conflict { current: Some(r) } => applied |= self.take_remote(kind, side, r)?,
                        // The server doesn't have it any more: send it again as new.
                        Outcome::Conflict { current: None } => {
                            self.lib.forget_sync_state(kind.name(), id)?;
                            side.state.remove(id);
                        }
                        // The files go up, then the change again (once per pass).
                        Outcome::MissingBlobs { hashes } if !retried => {
                            let Some(item) = side.local.get(id) else { continue };
                            for sha in &hashes {
                                let Some(path) = item.files.get(sha) else { anyhow::bail!("“{}” needs a file this computer doesn't have", name()) };
                                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                                let file = file_name(path);
                                self.client.upload(path, sha, size, Arc::new(|_| {})).map_err(|e| anyhow::anyhow!("“{file}” in “{}” couldn't be sent: {}", name(), e.message()))?;
                            }
                            let mut op = op.clone();
                            op["op_id"] = uuid().into();
                            again.push((id.clone(), h.clone(), op));
                        }
                        Outcome::MissingBlobs { .. } => anyhow::bail!("the server still needs files for “{}”", name()),
                        Outcome::Denied { reason } | Outcome::Invalid { reason } => anyhow::bail!("“{}” couldn't be synced: {reason}", name()),
                    }
                }
            }
            ops = again;
            retried = true;
        }
        Ok(applied)
    }
}

/// The library preference with the server and personal space that were synced last.
const LAST: &str = "sync-last";

/// What each item was when it last matched is kept once, not for each server. So after another server or
/// account, everything is compared again: what came from that one goes up here too.
fn start_over_after_another_server(lib: &Library, key: &str) -> Result<()> {
    let same = match lib.pref(LAST)?.filter(Value::is_string) {
        Some(last) => last == key,
        // Versions before 0.91.0 didn't note it. With only this one, there was no other.
        None => lib.prefs_starting("sync:")?.iter().all(|k| k == key),
    };
    if !same {
        lib.clear_sync_state()?;
        lib.set_pref(key, &Value::Null)?;
    }
    if lib.pref(LAST)? != Some(key.into()) {
        lib.set_pref(LAST, &key.into())?;
    }
    Ok(())
}

fn uuid() -> String {
    churchshow::edit::new_uuid()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncserver::SyncServer;
    use tiny_http::{Method, Response, Server};

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    /// A stand-in server that has nothing new and takes every change. Gives its address and the requests it got.
    fn stand_in() -> (String, Arc<Mutex<Vec<String>>>) {
        let http = Server::http("127.0.0.1:0").unwrap();
        let address = format!("http://{}", http.server_addr());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut request in http.incoming_requests() {
                let (method, url) = (request.method().clone(), request.url().to_string());
                log.lock().unwrap().push(format!("{method} {url}"));
                let answer = match url.split('?').next().unwrap() {
                    "/v1/spaces" => json!({ "epoch": "e1", "spaces": [
                        { "id": "mine", "name": "Mine", "kind": "personal", "role": "owner" },
                        { "id": "pat", "name": "Pat", "kind": "shared", "role": "viewer" },
                    ] }),
                    "/v1/changes" => json!({ "epoch": "e1", "changes": [], "upto": if url.contains("space=mine") { 42 } else { 7 }, "more": false }),
                    "/v1/push" if method == Method::Post => {
                        let sent: Value = serde_json::from_reader(request.as_reader()).unwrap();
                        let done: Vec<Value> = sent["ops"].as_array().unwrap().iter().map(|op| json!({ "op_id": op["op_id"], "status": "ok", "rev": 1, "seq": 1 })).collect();
                        json!({ "results": done })
                    }
                    _ => json!({}),
                };
                let _ = request.respond(Response::from_string(answer.to_string()));
            }
        });
        (address, seen)
    }

    /// Syncing uses the settings folder, so these tests run themselves again with a home folder of their own.
    /// Gives that folder in the second run, and None in the first, once the second has passed.
    fn at_home(test: &str) -> Option<PathBuf> {
        const HOME: &str = "CHURCH_SHOW_TEST_SYNC_HOME";
        if let Some(home) = std::env::var_os(HOME).map(PathBuf::from) {
            assert!(churchshow::platform::app_dir().starts_with(&home), "never the real library");
            std::fs::create_dir_all(churchshow::platform::default_library()).unwrap();
            return Some(home);
        }
        let home = std::env::temp_dir().join(format!("church-show-sync-{}", uuid()));
        std::fs::create_dir_all(&home).unwrap();
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("librarysync::tests::{test}"), "--nocapture"])
            .envs([(HOME, &home), ("HOME", &home), ("APPDATA", &home), ("LOCALAPPDATA", &home)])
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&home);
        let said = String::from_utf8_lossy(&ran.stdout);
        assert!(ran.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&ran.stderr));
        None
    }

    /// A computer with 0.90.7's saved state carries on where it was, at whatever address the server is reached.
    #[test]
    fn a_library_synced_by_0_90_7_carries_on_at_another_address() {
        if at_home("a_library_synced_by_0_90_7_carries_on_at_another_address").is_none() {
            return;
        }
        let app = churchshow::platform::app_dir();

        // As 0.90.7 left it.
        let kinds = ["song", "presentation", "playlist", "mediafolder", "bible", "servicesections", "servicelanes", "lanelist", "trivia", "triviagame"];
        let lib = Library::open_default().unwrap();
        lib.set_pref("sync:https://sync.example.org:mine", &json!({ "epoch": "e1", "since": 42, "kinds": kinds })).unwrap();
        let file = app.join("Shared/Files").join(SHA).join("sunrise.png");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"x").unwrap();
        let shared = json!({ "account": "https://sync.example.org|mine", "people": [{ "space": "pat", "name": "Pat", "epoch": "e1", "since": 7,
            "folders": { "f1": { "name": "Easter", "items": [SHA], "files": { SHA: "sunrise.png" } } } }] });
        std::fs::write(app.join("Shared/shared.json"), shared.to_string()).unwrap();

        let account = Account::new(None, None, "Laptop".into(), crate::connection::Connection::new(app.join("servers.json"), Default::default(), Default::default()), |_| {}, || {});
        let sync = Syncer::new(account, || {}, || {}, || {});
        for _ in 0..2 {
            let (address, seen) = stand_in();
            sync.pass(&Client::to(SyncServer::reached_at("https://sync.example.org", address), Some("t")));
            assert_eq!(sync.status().error, None);
            let seen = seen.lock().unwrap();
            let asked: Vec<&String> = seen.iter().filter(|r| r.starts_with("GET ")).collect();
            assert_eq!(asked, ["GET /v1/spaces", "GET /v1/changes?space=mine&since=42&limit=500", "GET /v1/changes?space=pat&since=7&limit=500"], "nothing starts over or is downloaded");
        }
        assert!(file.is_file());
        assert_eq!(lib.pref("sync:https://sync.example.org:mine").unwrap().unwrap()["since"], 42);
        assert_eq!(lib.pref("sync-fail:https://sync.example.org:mine").unwrap(), Some(json!({})));
    }

    /// The way to the server changes in the middle of a sync, first to the internet and then back. Each
    /// change and file comes once, and nothing goes up twice.
    #[test]
    fn a_sync_that_changes_ways_repeats_nothing() {
        use crate::connection::Connection;
        use crate::standin::StandIn;
        use crate::syncserver::Asked;
        if at_home("a_sync_that_changes_ways_repeats_nothing").is_none() {
            return;
        }
        let server = Arc::new(StandIn::new());
        let mut shas = Vec::new();
        for n in 0..6 {
            let bytes = format!("picture {n}");
            let sha = hex(Sha256::digest(bytes.as_bytes()).as_slice());
            server.put("mediafolder", &uuid(), &format!("Folder {n}"), json!({ "name": format!("Folder {n}"), "items": [sha], "files": { &sha: format!("{n}.png") } }), &[(&sha, bytes.as_bytes())]);
            shas.push(sha);
        }
        let connection = Connection::new(churchshow::platform::app_dir().join("servers.json"), Default::default(), Default::default());
        let account = Account::new(None, None, "Laptop".into(), connection, |_| {}, || {});
        let idle = |a: &Account| while a.view().busy.is_some() { std::thread::sleep(Duration::from_millis(5)) };
        idle(&account);
        account.connect(server.web());
        idle(&account);
        account.sign_in("me@example.org".into(), "password".into());
        idle(&account);
        let on = |way: &str| format!("{:?}", account.view().shown.via) == way;
        while !on("Network") {
            std::thread::sleep(Duration::from_millis(5));
        }
        // Away during the third page of changes, and back during the second file.
        let door = Arc::downgrade(&server);
        let wake = account.connection.wake.clone();
        server.on_request(move |what| {
            let server = door.upgrade().unwrap();
            if what.starts_with("local GET /v1/changes") && server.count("GET /v1/changes") == 3 {
                server.close_local();
            } else if what.starts_with("web GET /v1/blobs/") && server.count("web GET /v1/blobs/") == 2 {
                server.open_local();
                wake.ask(Asked::Now);
                // Long enough for the next file to go the new way.
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        let sync = Syncer::new(account.clone(), || {}, || {}, || {});
        let start = std::time::Instant::now();
        loop {
            sync.pass(&account.staying_client().unwrap());
            if sync.status().error.is_none() && sync.status().last_ok.is_some() {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{:?}", sync.status().error);
            std::thread::sleep(Duration::from_millis(50));
        }
        sync.pass(&account.staying_client().unwrap());
        assert_eq!(sync.status().error, None);

        let seen = server.seen();
        let used = |way: &str, what: &str| seen.iter().any(|s| s.starts_with(way) && s.contains(what));
        assert!(used("local", "/v1/changes") && used("web", "/v1/changes") && used("web", "/v1/blobs/") && used("local", "/v1/blobs/"), "{seen:?}");
        for sha in &shas {
            assert_eq!(server.count(&format!("GET /v1/blobs/{sha}")), 1, "each file comes once: {seen:?}");
        }
        for since in 0..6 {
            let pages = server.count(&format!("since={since}&"));
            assert_eq!(pages, 1, "each change comes once: {seen:?}");
        }
        // This computer's own Media and Audio lists went up. A folder sent back would be a "conflict" copy.
        let mut folders = server.items("mediafolder");
        folders.sort();
        assert_eq!(folders, ["Audio", "Folder 0", "Folder 1", "Folder 2", "Folder 3", "Folder 4", "Folder 5", "Media"]);
        let pushes = server.count("POST /v1/push");
        sync.pass(&account.staying_client().unwrap());
        assert_eq!(server.count("POST /v1/push"), pushes, "nothing is left to send");
    }

    /// Two servers in turn: what came from the second goes up to the first. And a computer with one server,
    /// updated from 0.90.7, starts nothing over.
    #[test]
    fn after_another_server_everything_is_compared_again() {
        use crate::connection::Connection;
        use crate::standin::StandIn;
        if at_home("after_another_server_everything_is_compared_again").is_none() {
            return;
        }
        let (one, two) = (StandIn::new(), StandIn::new());
        let put = |server: &StandIn, name: &str| {
            let sha = hex(Sha256::digest(name.as_bytes()).as_slice());
            server.put("mediafolder", &uuid(), name, json!({ "name": name, "items": [sha], "files": { &sha: format!("{name}.png") } }), &[(&sha, name.as_bytes())]);
        };
        put(&one, "From one");
        put(&two, "From two");
        let account = Account::new(None, None, "Laptop".into(), Connection::new(churchshow::platform::app_dir().join("servers.json"), Default::default(), Default::default()), |_| {}, || {});
        let sync = Syncer::new(account, || {}, || {}, || {});
        let pass = |server: &StandIn| {
            sync.pass(&Client::to(SyncServer::reached_at(&server.web(), server.web()), None));
            assert_eq!(sync.status().error, None);
        };
        let folders = |server: &StandIn| {
            let mut all: Vec<String> = server.items("mediafolder").into_iter().filter(|n| n.contains("From")).collect();
            all.sort();
            all
        };
        pass(&one);
        pass(&one);

        // As 0.90.7 leaves it: nothing says which server was last.
        let lib = Library::open_default().unwrap();
        lib.set_pref(LAST, &Value::Null).unwrap();
        let (gets, pushes) = (one.count("GET /v1/blobs/"), one.count("POST /v1/push"));
        assert_eq!(gets, 1);
        let before = one.seen().len();
        pass(&one);
        assert!(one.seen()[before..].iter().all(|s| !s.contains("since=0&")), "{:?}", &one.seen()[before..]);
        assert_eq!((one.count("GET /v1/blobs/"), one.count("POST /v1/push")), (gets, pushes));

        pass(&two);
        assert_eq!(folders(&two), ["From one", "From two"]);
        pass(&one);
        assert_eq!(folders(&one), ["From one", "From two"], "and no conflict copies");
        assert_eq!((one.count("GET /v1/blobs/"), two.count("GET /v1/blobs/")), (1, 1), "files that are here aren't downloaded again");
        let pushes = one.count("POST /v1/push");
        pass(&one);
        assert_eq!(one.count("POST /v1/push"), pushes, "nothing is left to send");
    }
}
