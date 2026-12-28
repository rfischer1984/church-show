//! Portable whole-workspace .finn archives. Individual presentations stay .bcog.
use anyhow::{Context, Result, ensure};
use churchshow::media::{file_name_any, is_media_file, may_open};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs::File, io::{Read, Write}, path::{Path, PathBuf}};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

// A quiet credit beneath the archive: Church Show developer Raymond Fischer.
const FORMAT: &str = "openpresenter-finn";
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub path: PathBuf,
    pub workspace: Option<PathBuf>,
    #[serde(default)]
    pub saved_signature: Option<String>,
    /// The parts of the saved state (for the log: what changed when it asks to save).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_parts: Option<std::collections::BTreeMap<String, u64>>,
}
impl Session {
    pub fn load() -> Self { std::fs::read(churchshow::platform::app_dir().join("project-session.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn store(&self) -> Result<()> { write_json(&churchshow::platform::app_dir().join("project-session.json"), &serde_json::to_value(self)?) }
}
#[derive(Serialize, Deserialize)]
pub struct Manifest {
    format: String,
    version: u32,
    pub id: String,
    pub name: String,
    pub presentations: Vec<String>,
    pub themes: Vec<String>,
    pub playlists: Value,
    pub bins: Value,
    pub routes: Value,
    pub settings: Value,
    pub layouts: Value,
    #[serde(default)]
    pub workspace: Value,
    /// Fonts the presentations use (so another computer can say which are missing).
    #[serde(default)]
    pub fonts: Vec<String>,
    /// "linked": pictures, videos and audio stay where they are and are listed in
    /// `links` (archive paths "Linked/<n>"). Empty: a bundle with everything inside.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    /// Linked files that couldn't be found when the project was opened.
    #[serde(skip)]
    pub unresolved: Vec<String>,
}
/// Where a linked file was, in several ways, so it can be found on another computer.
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Link {
    pub name: String,
    /// Full path when saved.
    pub abs: String,
    /// Relative to the folder holding the .finn.
    #[serde(default)]
    pub rel: Option<String>,
    /// Relative to the media folder.
    #[serde(default)]
    pub media_rel: Option<String>,
    /// Relative to the presentations folder.
    #[serde(default)]
    pub lib_rel: Option<String>,
    #[serde(default)]
    pub size: u64,
}
/// The folders a linked project uses on this computer.
#[derive(Clone)]
pub struct Places {
    /// Where pictures, videos and audio live (never a temporary project folder).
    pub media: PathBuf,
    pub library: PathBuf,
    /// The media folder used before the library (older projects link into it).
    pub old_media: Option<PathBuf>,
}
impl Manifest {
    /// Validate untrusted sections before path rewriting or workspace mutation.
    pub fn validate(&self) -> Result<()> {
        let mut bins = self.bins.clone();
        bins_paths(&mut bins, &mut |p| Ok(p.into()))?;
        let _: crate::ui::Bins = serde_json::from_value(self.bins.clone()).context("Invalid project bins")?;
        let _: Vec<crate::oplist::List> = serde_json::from_value(self.playlists.clone()).context("Invalid project playlists")?;
        let _: HashMap<String, Vec<String>> = serde_json::from_value(self.routes.clone()).context("Invalid project routes")?;
        let _: std::collections::BTreeMap<String, crate::ui::PanelLayout> = serde_json::from_value(self.layouts.clone()).context("Invalid project layouts")?;
        ensure!(self.settings.is_object(), "Invalid project settings");
        let _: crate::settings::Settings = serde_json::from_value(portable_settings(&self.settings)).context("Invalid project settings")?;
        ensure!(self.workspace.is_null() || self.workspace.is_object(), "Invalid project workspace");
        Ok(())
    }
}
pub fn empty_manifest() -> Manifest {
    Manifest { format:FORMAT.into(), version:1, id:churchshow::doc::new_id(), name:"Untitled Project".into(), presentations:vec![], themes:vec![], playlists:json!([]), bins:json!({"media":[],"audio":[],"folders":[],"active":"media"}), routes:json!({}), settings:json!({}), layouts:json!({}), workspace:json!({}), fonts:vec![], mode:"linked".into(), links:vec![], unresolved:vec![] }
}
#[derive(Clone)]
pub struct Input {
    pub presentations: Vec<PathBuf>,
    pub themes: Vec<PathBuf>,
    pub playlists: Value,
    pub bins: Value,
    pub routes: Value,
    pub settings: Value,
    pub layouts: Value,
    pub workspace: Value,
    pub bibles: Vec<PathBuf>,
}
fn safe_name(path: &Path) -> String { path.file_name().map(|s| s.to_string_lossy().replace(['/', '\\', ':'], "_")).unwrap_or_else(|| "asset".into()) }
fn walk_fields(value: &mut Value, keys: &[&str], map: &mut impl FnMut(&str) -> Result<String>) -> Result<()> {
    match value {
        Value::Object(obj) => for (key, v) in obj {
            if keys.contains(&key.as_str())
                && let Some(s) = v.as_str().filter(|s| !s.is_empty()) { *v = map(s)?.into(); continue; }
            walk_fields(v, keys, map)?;
        },
        Value::Array(a) => for v in a { walk_fields(v, keys, map)?; },
        _ => {}
    }
    Ok(())
}
fn bins_paths(bins: &mut Value, map: &mut impl FnMut(&str) -> Result<String>) -> Result<()> {
    fn list(v: Option<&mut Value>, map: &mut impl FnMut(&str) -> Result<String>) -> Result<()> {
        if let Some(v) = v {
            let items = v.as_array_mut().context("Invalid project bin items")?;
            for item in items { let p = item.as_str().context("Invalid project bin path")?; *item = map(p)?.into(); }
        }
        Ok(())
    }
    let bins = bins.as_object_mut().context("Invalid project bins")?;
    list(bins.get_mut("media"), map)?; list(bins.get_mut("audio"), map)?;
    if let Some(folders) = bins.get_mut("folders") {
        for f in folders.as_array_mut().context("Invalid project folders")? {
            let f = f.as_object_mut().context("Invalid project folder")?;
            list(f.get_mut("items"), map)?;
        }
    }
    Ok(())
}
/// What a save would leave behind. Missing and cloud-only files, and items Church Show
/// can't open, stop the save; the rest is for the operator to know about.
#[derive(Default, Serialize)]
pub struct Report {
    pub missing: std::collections::BTreeSet<String>,
    pub cloud: std::collections::BTreeSet<String>,
    /// Items in a playlist that Church Show can't open (they must be removed first).
    pub unsupported: std::collections::BTreeSet<String>,
    /// Screen and look choices for things that aren't in the project.
    pub choices_left: std::collections::BTreeSet<String>,
    /// Every font the presentations use.
    pub fonts: std::collections::BTreeSet<String>,
    /// Linked files that can't be found right now (they stay linked).
    pub not_found: std::collections::BTreeSet<String>,
}
impl Report {
    pub fn blocks(&self) -> bool { !self.missing.is_empty() || !self.cloud.is_empty() || !self.unsupported.is_empty() }
}
struct Writer {
    /// None: a check only (nothing is written; problems are collected instead).
    zip: Option<ZipWriter<File>>,
    names: HashSet<String>,
    mapped: HashMap<PathBuf, String>,
    presentations: Vec<String>,
    report: Report,
    /// Some: a linked project saved into this folder (media are linked, not packed).
    linked: Option<(PathBuf, Places)>,
    links: Vec<Link>,
}
impl Writer {
    fn new(zip: Option<ZipWriter<File>>) -> Writer {
        Writer { zip, names: HashSet::new(), mapped: HashMap::new(), presentations: Vec::new(), report: Report::default(), linked: None, links: Vec::new() }
    }
    /// A picture, video or audio file kept where it is. Files in Church Show's own
    /// temporary project folders are moved into the media folder first.
    fn link(&mut self, path: &str) -> Result<String> {
        let (project_dir, places) = self.linked.clone().expect("linked");
        let mut p = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        if let Some(name) = self.mapped.get(&p) { return Ok(name.clone()); }
        let key = p.clone();
        let managed = churchshow::platform::app_dir().join("ProjectWorkspaces");
        let managed = std::fs::canonicalize(&managed).unwrap_or(managed);
        if p.is_file() && p.starts_with(&managed) && !self.checking() {
            p = copy_into(&p, &places.media)?;
        }
        if !p.is_file() { self.report.not_found.insert(p.display().to_string()); }
        let rel_to = |base: &Path| pathdiff(&p, base);
        let canon = |d: &Path| std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf());
        let (media, library) = (canon(&places.media), canon(&places.library));
        let link = Link {
            name: churchshow::media::file_name(&p),
            abs: p.display().to_string(),
            rel: rel_to(&project_dir),
            media_rel: p.strip_prefix(&media).ok().map(slashed),
            lib_rel: p.strip_prefix(&library).ok().map(slashed),
            size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
        };
        let name = format!("Linked/{}", self.links.len());
        self.links.push(link);
        self.mapped.insert(key, name.clone());
        Ok(name)
    }
    fn checking(&self) -> bool { self.zip.is_none() }
    fn name(&mut self, dir: &str, file: &str) -> String {
        let mut entry = format!("{dir}/{file}"); let mut n = 2;
        while !self.names.insert(entry.to_ascii_lowercase()) { entry = format!("{dir}/{n}-{file}"); n += 1; }
        entry
    }
    fn bytes(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        let Some(zip) = self.zip.as_mut() else { return Ok(()) };
        zip.start_file(name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated))?;
        zip.write_all(bytes)?; Ok(())
    }
    fn asset(&mut self, path: &str, dir: &str) -> Result<String> {
        // Pictures, videos and audio are linked; anything else used by a slide is packed.
        if self.linked.is_some() && dir == "Media" && is_media_file(Path::new(path)) { return self.link(path); }
        let p = Path::new(path);
        if !p.is_file() {
            ensure!(self.checking(), "Missing project file: {}", p.display());
            self.report.missing.insert(p.display().to_string()); return Ok(path.into());
        }
        if churchshow::media::is_online_only(p) {
            ensure!(self.checking(), "Download this cloud file before saving the project: {}", p.display());
            self.report.cloud.insert(p.display().to_string()); return Ok(path.into());
        }
        let p = std::fs::canonicalize(p)?;
        if let Some(name) = self.mapped.get(&p) { return Ok(name.clone()); }
        // A presentation from someone else could name any file on this computer: never pack one that isn't media.
        if dir == "Media" && !is_media_file(&p) {
            ensure!(self.checking(), "This isn't a picture, video, sound or PDF, so it can't go in a project: {}. Remove it from the slide or playlist that uses it, then save again.", p.display());
            self.report.missing.insert(format!("{} (not a picture, video, sound or PDF)", p.display())); return Ok(path.into());
        }
        if self.checking() && File::open(&p).is_err() {
            // Saving would fail opening it: say so now.
            self.report.missing.insert(format!("{} (can't be read)", p.display())); return Ok(path.into());
        }
        let name = self.name(dir, &safe_name(&p));
        if let Some(zip) = self.zip.as_mut() {
            zip.start_file(&name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored))?;
            std::io::copy(&mut File::open(&p)?, zip)?;
        }
        self.mapped.insert(p, name.clone()); Ok(name)
    }
    fn doc(&mut self, path: &str, theme: bool) -> Result<String> {
        if let Some(name) = std::fs::canonicalize(path).ok().and_then(|p| self.mapped.get(&p).cloned()) { return Ok(name); }
        // A cloud-only presentation: don't start a download just to look inside it.
        if Path::new(path).is_file() && churchshow::media::is_online_only(Path::new(path)) {
            ensure!(self.checking(), "Download this cloud file before saving the project: {path}");
            self.report.cloud.insert(path.to_string()); return Ok(path.into());
        }
        let opened = std::fs::canonicalize(path).with_context(|| format!("Cannot find presentation: {path}"))
            .and_then(|p| Ok((crate::deck::doc_from_path(&p)?, p)));
        let (mut doc, p) = match opened {
            Ok(v) => v,
            // A presentation that isn't on this computer (deleted, renamed, or made
            // elsewhere) doesn't stop the save: the playlist or look keeps pointing at
            // it, like a linked picture that can't be found right now.
            Err(_) if Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("bcog")) && !Path::new(path).exists() => {
                self.report.not_found.insert(path.to_string());
                return Ok(path.into());
            }
            Err(_) if self.checking() => { self.report.missing.insert(path.to_string()); return Ok(path.into()); }
            Err(e) => return Err(e),
        };
        let in_clip_folder = |p: &Path| p.parent().and_then(Path::file_name)
            .is_some_and(|name| name == churchshow::library::SERVICE_CLIPS_FOLDER);
        let directory = if theme {
            "Library/Themes".into()
        } else if churchshow::library::is_service_clip(&doc) || in_clip_folder(Path::new(path)) || in_clip_folder(&p) {
            churchshow::library::mark_service_clip(&mut doc);
            format!("Library/{}", churchshow::library::SERVICE_CLIPS_FOLDER)
        } else {
            "Library".into()
        };
        let base = p.parent().unwrap_or(Path::new("."));
        let mut value = serde_json::to_value(&doc)?;
        let mut fonts = Vec::new();
        walk_fields(&mut value, &["font"], &mut |f| { fonts.push(f.to_string()); Ok(f.into()) })?;
        self.report.fonts.extend(fonts);
        walk_fields(&mut value, &["path"], &mut |path| {
            let path = Path::new(path); let path = if path.is_absolute() { path.to_path_buf() } else { base.join(path) };
            self.asset(&path.display().to_string(), "Media")
        })?;
        let file = format!("{}.bcog", p.file_stem().unwrap_or_default().to_string_lossy());
        let name = self.name(&directory, &file);
        if !self.checking() {
            let doc: churchshow::doc::Doc = serde_json::from_value(value)?;
            self.bytes(&name, &doc.to_bytes()?)?;
        }
        self.mapped.insert(p, name.clone());
        if !theme { self.presentations.push(name.clone()); }
        Ok(name)
    }
    fn source(&mut self, src: &str, item: &str) -> Result<String> {
        if let Some(p) = src.strip_prefix("file:") { return Ok(format!("file:{}", self.doc(p, false)?)); }
        if let Some(p) = src.strip_prefix("media:") { return Ok(format!("media:{}", self.asset(p, "Media")?)); }
        for kind in ["scripture:", "song:", "trivia:"] {
            if let Some(s) = src.strip_prefix(kind) {
                // The words travel inside the source; only its style is a file.
                let mut spec: Value = serde_json::from_str(s)?;
                walk_fields(&mut spec, &["template"], &mut |p| self.doc(p, true))?;
                return Ok(format!("{kind}{}", serde_json::to_string(&spec)?));
            }
        }
        if src.starts_with("presentation:") {
            ensure!(self.checking(), "Wait for “{item}” to finish downloading, then save the project again.");
            self.report.not_found.insert(item.to_string());
            return Ok(src.into());
        }
        ensure!(self.checking(), "Church Show can't open “{item}”. Remove it from the playlist, then save the project again.");
        self.report.unsupported.insert(item.to_string());
        Ok(src.into())
    }
}
pub fn portable_settings(settings: &Value) -> Value {
    // Machine identity, network credentials and local folder choices stay on this PC.
    let keys = ["outputs", "main_look", "main_name", "main_color", "volume", "transition", "transition_effect", "ignore_backgrounds", "output_screen", "main_window", "copy_media", "main_template", "quick_actions"];
    let mut out = json!({});
    for key in keys { if let Some(v) = settings.get(key) { out[key] = v.clone(); } }
    out
}
/// What kind of file a project field names: a template (packed into Library/) or a picture or video.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind { Template, Media }
/// The fields of a service list that name files, besides its items' sources: section and lane templates,
/// and an item's own background. Saving packs them and opening a project points them at the copies.
const LIST_FILES: &[(&str, FileKind)] = &[("template", FileKind::Template), ("background", FileKind::Media)];
/// The settings fields that name a template (screen looks, and Main's).
const SETTINGS_TEMPLATES: &[&str] = &["template", "main_template"];
/// Rewrites every LIST_FILES field in `playlists` with `map` (a template set to None stays None).
fn map_list_files(playlists: &mut Value, mut map: impl FnMut(&str, FileKind) -> Result<String>) -> Result<()> {
    for &(key, kind) in LIST_FILES {
        walk_fields(playlists, &[key], &mut |p| if kind == FileKind::Template && p == crate::deck::NO_TEMPLATE { Ok(p.into()) } else { map(p, kind) })?;
    }
    Ok(())
}
/// Rewrites sources in Main and in screen lanes, preserving the rest of each item.
fn map_playlist_sources(playlists: &mut Value, mut map: impl FnMut(&str, &str) -> Result<String>) -> Result<()> {
    fn map_item(item: &mut Value, map: &mut impl FnMut(&str, &str) -> Result<String>) -> Result<()> {
        if let Some(src) = item["src"].as_str()
            && !["section:", "qr:", "countdown:"].iter().any(|prefix| src.starts_with(prefix))
        {
            item["src"] = map(src, item["name"].as_str().unwrap_or_default())?.into();
        }
        Ok(())
    }
    for list in playlists.as_array_mut().into_iter().flatten() {
        for item in list.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
            map_item(item, &mut map)?;
            if item["src"].as_str().is_some_and(|src| src.starts_with("section:")) {
                for lane in item.get_mut("lanes").and_then(Value::as_array_mut).into_iter().flatten() {
                    for lane_item in lane.get_mut("items").and_then(Value::as_array_mut).into_iter().flatten() {
                        map_item(lane_item, &mut map)?;
                        if let Some(item) = lane_item.as_object_mut() {
                            item.remove(crate::librarysync::LANE_SYNC_SOURCE);
                            item.remove(crate::librarysync::LANE_SYNC_LOCAL);
                            item.remove(crate::librarysync::FOREIGN_SOURCE);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Everything a save packs, in one pass (writing it, or only checking it).
fn pack(w: &mut Writer, input: Input, id: &str, name: String) -> Result<Manifest> {
    for p in input.presentations { w.doc(&p.display().to_string(), false)?; }
    let mut themes = Vec::new();
    for p in input.themes { themes.push(w.doc(&p.display().to_string(), true)?); }
    let mut playlists = input.playlists;
    map_playlist_sources(&mut playlists, |src, name| w.source(src, name))?;
    let mut bins = input.bins; bins_paths(&mut bins, &mut |p| w.asset(p, "Media"))?;
    // Section and lane templates, and an item's own background, travel with the project.
    map_list_files(&mut playlists, |p, kind| match kind {
        FileKind::Template => w.doc(p, true),
        FileKind::Media => w.asset(p, "Media"),
    })?;
    let mut settings = portable_settings(&input.settings);
    walk_fields(&mut settings, SETTINGS_TEMPLATES, &mut |p| w.doc(p, true))?;
    let mut workspace = input.workspace;
    if let Some(style) = workspace.get("op.sc.style").and_then(Value::as_str).and_then(|s| serde_json::from_str::<String>(s).ok()).filter(|s| !s.is_empty()) {
        workspace["op.sc.style"] = serde_json::to_string(&w.doc(&style, true)?)?.into();
    }
    for bible in input.bibles { w.asset(&bible.display().to_string(), "Bibles")?; }
    let mut routes = json!({});
    if let Some(obj) = input.routes.as_object() { for (src, screens) in obj {
        // Screens and look choices ("look:<src>") for presentations, and the scripture defaults.
        if matches!(src.as_str(), "scripture" | "look:scripture") { routes[src.as_str()] = screens.clone(); continue; }
        let (look, file) = match src.strip_prefix("look:") { Some(rest) => ("look:", rest), None => ("", src.as_str()) };
        let entry = file.strip_prefix("file:").and_then(|p| std::fs::canonicalize(p).ok()).and_then(|p| w.mapped.get(&p).cloned());
        match entry {
            Some(entry) => { routes[format!("{look}file:{entry}")] = screens.clone(); }
            None => {
                let what = match file.strip_prefix("file:") {
                    Some(p) => Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    None if file.starts_with("scripture:") => "a Bible passage".into(),
                    None => file.split_once(':').map(|(_, n)| n.to_string()).unwrap_or_else(|| file.to_string()),
                };
                w.report.choices_left.insert(what);
            }
        }
    } }
    let fonts = w.report.fonts.iter().cloned().collect();
    let mode = if w.linked.is_some() { "linked".to_string() } else { String::new() };
    Ok(Manifest { format: FORMAT.into(), version: 1, id: id.into(), name, presentations: w.presentations.clone(), themes, playlists, bins, routes, settings, layouts: input.layouts, workspace, fonts, mode, links: std::mem::take(&mut w.links), unresolved: vec![] })
}
/// What saving `input` would leave out or stop on, without writing anything.
/// `linked`: Some(folder the .finn goes in, places) for a linked save; None for a bundle.
pub fn check(input: Input, linked: Option<(PathBuf, Places)>) -> Result<Report> {
    let mut w = Writer::new(None);
    w.linked = linked;
    pack(&mut w, input, "check", String::new())?;
    Ok(w.report)
}
/// Writes beside the destination, then replaces it atomically; a failed save keeps
/// the previous .finn intact. Save As refuses an existing destination.
/// `places`: Some = a linked project (.finn); None = a bundle with everything inside (.zip or .finn).
pub fn save(path: &Path, id: &str, input: Input, as_new: bool, places: Option<Places>) -> Result<()> {
    let ext = path.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    ensure!(ext == "finn" || (ext == "zip" && places.is_none()), "Projects use the .finn extension; bundles .zip");
    ensure!(!as_new || !path.exists(), "That project already exists. Use Save to update it, or choose a new name.");
    let parent = path.parent().unwrap_or(Path::new(".")); std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".finn-save-{}.tmp", churchshow::doc::new_id()));
    let result = (|| -> Result<()> {
        let mut w = Writer::new(Some(ZipWriter::new(File::create(&temp)?)));
        w.linked = places.map(|pl| (std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf()), pl));
        let manifest = pack(&mut w, input, id, path.file_stem().unwrap_or_default().to_string_lossy().into_owned())?;
        w.bytes("manifest.json", &serde_json::to_vec_pretty(&manifest)?)?;
        let file = w.zip.take().expect("writing").finish()?; file.sync_all()?; drop(file);
        if as_new {
            // Reserve the new name so Save As cannot overwrite a file that appeared
            // while its media were being archived.
            let reservation = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?; drop(reservation);
            if let Err(e) = std::fs::rename(&temp, path) { let _ = std::fs::remove_file(path); return Err(e.into()); }
        } else { std::fs::rename(&temp, path)?; }
        Ok(())
    })();
    let _ = std::fs::remove_file(temp); result
}
/// A relative path written with "/" (so links made on Windows work on a Mac, and back).
fn slashed(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}
/// A path from the project file, or only its file name when it points at a computer this one doesn't know: the
/// item then shows as missing, and nothing contacts that computer.
fn known_place(p: &str, trusted: &[&Path]) -> PathBuf {
    if may_open(Path::new(p), trusted) { p.into() } else { file_name_any(p).into() }
}
/// `p` relative to `base` (with ../ steps), if both are absolute.
fn pathdiff(p: &Path, base: &Path) -> Option<String> {
    use std::path::Component;
    if !p.is_absolute() || !base.is_absolute() { return None; }
    let (a, b): (Vec<_>, Vec<_>) = (p.components().collect(), base.components().collect());
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == 0 || !matches!(a[0], Component::RootDir | Component::Prefix(_)) || common < 2 { return None; }
    let mut out: Vec<String> = b[common..].iter().map(|_| "..".to_string()).collect();
    out.extend(a[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    Some(out.join("/"))
}
/// Copies `src` into folder `dir` (same name; a matching file already there is reused,
/// a different one gets a numbered name). Returns where it is.
pub(crate) fn copy_into(src: &Path, dir: &Path) -> Result<PathBuf> {
    copy_into_new(src, dir).map(|(path, _)| path)
}
/// `copy_into`, and whether the file is new there (false: an identical one was already there).
fn copy_into_new(src: &Path, dir: &Path) -> Result<(PathBuf, bool)> {
    std::fs::create_dir_all(dir)?;
    let name = src.file_name().context("no file name")?.to_string_lossy().into_owned();
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")), _ => (name.clone(), String::new()) };
    for n in 1..10_000 {
        let dest = dir.join(if n == 1 { name.clone() } else { format!("{stem} {n}{ext}") });
        if !dest.exists() {
            let tmp = dir.join(format!(".{}.part", churchshow::doc::new_id()));
            if let Err(e) = std::fs::copy(src, &tmp).map(|_| ()).and_then(|_| std::fs::rename(&tmp, &dest)) {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.into());
            }
            return Ok((dest, true));
        }
        if same_file_bytes(src, &dest) { return Ok((dest, false)); }
    }
    anyhow::bail!("Too many files named {name}")
}
fn same_file_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
    if ma.len() != mb.len() { return false; }
    let (Ok(mut fa), Ok(mut fb)) = (File::open(a), File::open(b)) else { return false };
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let (Ok(na), Ok(nb)) = (fa.read(&mut ba), fb.read(&mut bb)) else { return false };
        if na != nb { return false; } // small files read whole; good enough for local files
        if na == 0 { return true; }
        if ba[..na] != bb[..nb] { return false; }
    }
}
fn allowed(name: &str) -> bool { ["Library/", "Media/", "Bibles/"].iter().any(|prefix| name.starts_with(prefix)) }
fn inside(root: &Path, name: &str) -> Result<PathBuf> {
    let p = Path::new(name);
    ensure!(!name.contains('\\') && !name.contains(':') && !p.is_absolute() && p.components().all(|c| matches!(c, std::path::Component::Normal(_))) && allowed(name), "Invalid file path in project");
    Ok(root.join(p))
}
fn existing(root: &Path, name: &str) -> Result<PathBuf> {
    let p = inside(root, name)?; ensure!(p.is_file(), "Missing file in project: {name}"); Ok(p)
}
/// Turns archive paths back into files on this computer: "Linked/<n>" through the
/// project's links, a bundle's "Media/…" through where its media were put.
struct Resolver<'a> { root: &'a Path, links: Vec<PathBuf>, moved: HashMap<String, PathBuf>, trusted: &'a [&'a Path] }
impl Resolver<'_> {
    fn get(&self, name: &str) -> Result<PathBuf> {
        if let Some(n) = name.strip_prefix("Linked/") {
            let i: usize = n.parse().map_err(|_| anyhow::anyhow!("Invalid link in project"))?;
            return self.links.get(i).cloned().ok_or_else(|| anyhow::anyhow!("Invalid link in project"));
        }
        if let Some(p) = self.moved.get(name) { return Ok(p.clone()); }
        // A presentation that couldn't be found when the project was saved: it stays
        // pointing where it was (nothing is read from or written to that place here).
        let p = Path::new(name);
        if (p.is_absolute() || name.contains(':') || name.contains('\\')) && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bcog")) {
            return Ok(known_place(name, self.trusted));
        }
        existing(self.root, name)
    }
}
fn unpack_route_key(r: &Resolver, key: &str) -> Result<String> {
    if matches!(key, "scripture" | "look:scripture") { return Ok(key.into()); }
    match key.strip_prefix("look:") { Some(src) => Ok(format!("look:{}", unpack_source(r, src)?)), None => unpack_source(r, key) }
}
fn unpack_source(r: &Resolver, src: &str) -> Result<String> {
    for prefix in ["file:", "media:"] { if let Some(p) = src.strip_prefix(prefix) { return Ok(format!("{prefix}{}", r.get(p)?.display())); } }
    for kind in ["scripture:", "song:", "trivia:"] {
        if let Some(s) = src.strip_prefix(kind) { let mut value: Value = serde_json::from_str(s)?; walk_fields(&mut value, &["template"], &mut |p| Ok(r.get(p)?.display().to_string()))?; return Ok(format!("{kind}{}", serde_json::to_string(&value)?)); }
    }
    anyhow::bail!("Unsupported source in project")
}
/// Finds a linked file on this computer: where it was, next to the project, in the
/// media or presentations folder, then by name (and size) inside those folders.
fn find_link(l: &Link, project_dir: &Path, places: &Places, trusted: &[&Path]) -> Option<PathBuf> {
    // Never anything but a picture, video or audio file, whatever the project says,
    // and never on a computer this one doesn't know.
    let size_ok = |p: &Path| is_media_file(p) && may_open(p, trusted) && p.is_file() && (l.size == 0 || std::fs::metadata(p).map(|m| m.len() == l.size).unwrap_or(false));
    let rel = |base: &Path, r: &Option<String>| r.as_ref().map(|r| base.join(r.replace('\\', "/")));
    let old = places.old_media.as_deref();
    let tries = [Some(PathBuf::from(&l.abs)), rel(project_dir, &l.rel), rel(&places.media, &l.media_rel), old.and_then(|o| rel(o, &l.media_rel)), rel(&places.library, &l.lib_rel)];
    if let Some(p) = tries.into_iter().flatten().find(|p| size_ok(p)) { return Some(p); }
    let name = if l.name.is_empty() { file_name_any(&l.abs) } else { l.name.as_str() };
    if name.is_empty() { return None; }
    // By name (and size): only when exactly one file matches, never a guess between several.
    [Some(places.media.as_path()), old, Some(places.library.as_path()), Some(project_dir)].into_iter().flatten().find_map(|dir| only_one(dir, name, &size_ok))
}
/// The one picture/video/audio file named `name` in `dir` (any depth); None if none or several.
pub fn find_in(dir: &Path, name: &str) -> Option<PathBuf> { only_one(dir, name, &|p: &Path| is_media_file(p) && p.is_file()) }
fn only_one(dir: &Path, name: &str, ok: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut hits = Vec::new();
    search(dir, name, ok, 8, &mut hits);
    (hits.len() == 1).then(|| hits.remove(0))
}
fn search(dir: &Path, name: &str, ok: &dyn Fn(&Path) -> bool, depth: usize, hits: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for p in rd.flatten().map(|e| e.path()) {
        if hits.len() > 1 { return; }
        let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if p.is_dir() { if depth > 0 && !hidden { search(&p, name, ok, depth - 1, hits); } }
        else if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) && ok(&p) { hits.push(p); }
    }
}
/// Swaps media paths (only "path" fields) in a presentation's JSON.
pub fn swap_doc_paths(doc: &mut Value, map: &HashMap<String, String>) {
    let _ = walk_fields(doc, &["path"], &mut |p| Ok(map.get(p).cloned().unwrap_or_else(|| p.to_string())));
}
/// Left free on the disk when a project is opened.
const KEEP_FREE: u64 = 1 << 30;
/// Fails when unpacking `need` more bytes into `dir` would fill the disk.
fn ensure_room(dir: &Path, need: u64) -> Result<()> {
    room(churchshow::platform::free_space(dir), need)
}
fn room(free: Option<u64>, need: u64) -> Result<()> {
    ensure!(free.is_none_or(|f| f >= need.saturating_add(KEEP_FREE)), "There isn't enough free space on this computer to open this project. Delete files you don't need, or empty the {}, then try again.", if cfg!(windows) { "Recycle Bin" } else { "Trash" });
    Ok(())
}
/// Unpacks one file, which has to be exactly as long as the project says it is.
fn unpack_file(from: &mut impl Read, size: u64, to: &mut impl Write) -> Result<()> {
    let copied = std::io::copy(&mut from.take(size.saturating_add(1)), to)?;
    ensure!(copied == size, "This project file is damaged: a file in it isn't the size it says it is");
    Ok(())
}
/// Validates and extracts to a new staging directory. The caller switches the
/// workspace only after every file and presentation has been checked. A bundle's
/// pictures, videos and audio go into the media folder (in a folder named after
/// the bundle), so later saves only link to them.
pub fn extract(path: &Path, root: &Path, places: &Places) -> Result<Manifest> {
    ensure!(!root.exists(), "Project staging directory already exists");
    let project_dir = std::fs::canonicalize(path).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let bundle_media = places.media.join(path.file_stem().unwrap_or_default().to_string_lossy().trim());
    let mut added = Vec::new();
    let result = (|| -> Result<Manifest> {
        let mut zip = ZipArchive::new(File::open(path)?)?;
        ensure!(zip.len() <= 100_000, "Project contains too many files");
        let mut bytes = Vec::new(); zip.by_name("manifest.json")?.take(8 << 20).read_to_end(&mut bytes)?;
        let mut m: Manifest = serde_json::from_slice(&bytes)?;
        ensure!(m.format == FORMAT && m.version == 1, "Not a supported .finn project");
        ensure!(m.mode.is_empty() || m.mode == "linked", "This project needs a newer Church Show");
        ensure!(!m.id.is_empty() && m.id.len() <= 80 && m.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "Invalid project id");
        ensure!(m.links.len() <= 100_000, "Project has too many links");
        m.validate()?;
        std::fs::create_dir_all(root)?;
        let mut seen = HashSet::new(); let mut total = 0u64;
        let mut moved = HashMap::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name()?.into_owned();
            ensure!(seen.insert(name.to_ascii_lowercase()), "Duplicate filename in project");
            if name == "manifest.json" { continue; }
            ensure!(!entry.is_symlink(), "Links are not allowed in project files");
            let dest = inside(root, &name)?;
            if entry.is_dir() { std::fs::create_dir_all(dest)?; continue; }
            total = total.checked_add(entry.size()).ok_or_else(|| anyhow::anyhow!("Project is too large"))?;
            ensure!(total <= 64 << 30, "Project is too large to open (64 GB limit)");
            std::fs::create_dir_all(dest.parent().unwrap())?;
            // A picture or video is on the disk twice for a moment: here, then in the media folder.
            let (media, size) = (name.starts_with("Media/"), entry.size());
            ensure_room(root, if media { size.saturating_mul(2) } else { size })?;
            let mut file = File::create(&dest)?; unpack_file(&mut entry, size, &mut file)?; drop(file);
            if media {
                // Into the media folder for good (an identical file there is reused).
                let (kept, new) = copy_into_new(&dest, &bundle_media)?;
                if new { added.push(kept.clone()); }
                let _ = std::fs::remove_file(&dest);
                moved.insert(name, kept);
            }
        }
        let trusted: Vec<&Path> = [project_dir.as_path(), &places.media, &places.library].into_iter().chain(places.old_media.as_deref()).collect();
        let links: Vec<PathBuf> = m.links.iter().map(|l| find_link(l, &project_dir, places, &trusted).unwrap_or_else(|| {
            let p = known_place(&l.abs, &trusted);
            m.unresolved.push(p.display().to_string());
            p
        })).collect();
        ensure!(links.iter().all(|p| is_media_file(p)), "This project links to a file that isn't a picture, video or audio file");
        let r = Resolver { root, links, moved, trusted: &trusted };
        // Document media are portable archive paths; make them absolute in the
        // working copy so rendering does not depend on the current directory.
        fn fix_docs(r: &Resolver, dir: &Path) -> Result<()> {
            if !dir.exists() { return Ok(()); }
            for e in std::fs::read_dir(dir)? { let p = e?.path(); if p.is_dir() { fix_docs(r, &p)?; } else if churchshow::doc::is_native_path(&p) {
                let d = churchshow::doc::Doc::load(&p)?; let mut value = serde_json::to_value(d)?;
                walk_fields(&mut value, &["path"], &mut |p| Ok(r.get(p)?.display().to_string()))?;
                serde_json::from_value::<churchshow::doc::Doc>(value)?.write_to(&p)?;
            } }
            Ok(())
        }
        fix_docs(&r, &root.join("Library"))?;
        for file in m.presentations.iter().chain(m.themes.iter()) { ensure!(file.ends_with(".bcog") && existing(root, file)?.is_file(), "A presentation is missing from the project"); }
        map_playlist_sources(&mut m.playlists, |src, _| unpack_source(&r, src))?;
        map_list_files(&mut m.playlists, |p, kind| {
            // Projects saved before 0.53.4 kept an item's background as a full path on that computer: kept as it is.
            if kind == FileKind::Media && Path::new(p).is_absolute() { return Ok(known_place(p, &trusted).display().to_string()); }
            Ok(r.get(p)?.display().to_string())
        })?;
        if let Some(style) = m.workspace.get("op.sc.style").and_then(Value::as_str).and_then(|s| serde_json::from_str::<String>(s).ok()).filter(|s| !s.is_empty()) {
            m.workspace["op.sc.style"] = serde_json::to_string(&r.get(&style)?.display().to_string())?.into();
        }
        bins_paths(&mut m.bins, &mut |p| Ok(r.get(p)?.display().to_string()))?;
        walk_fields(&mut m.settings, SETTINGS_TEMPLATES, &mut |p| Ok(r.get(p)?.display().to_string()))?;
        if let Some(obj) = m.routes.as_object() { m.routes = Value::Object(obj.iter().map(|(src, screens)| Ok((unpack_route_key(&r, src)?, screens.clone()))).collect::<Result<_>>()?); }
        Ok(m)
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(root);
        // A project that doesn't open leaves nothing behind in the media folder (the folder goes only if it's empty).
        for p in &added { let _ = std::fs::remove_file(p); }
        if !added.is_empty() { let _ = std::fs::remove_dir(&bundle_media); }
    }
    result
}
pub fn write_json(path: &Path, value: &Value) -> Result<()> {
    write_bytes(path, &serde_json::to_vec_pretty(value)?)
}
pub(super) fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    Ok(churchshow::safewrite::write(path, bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn places(root: &Path) -> Places { let root = std::fs::canonicalize(root).unwrap(); Places { media: root.join("MediaHome"), library: root.join("LibHome"), old_media: None } }
    fn dir() -> PathBuf { let p = std::env::temp_dir().join(format!("op-finn-test-{}", churchshow::doc::new_id())); std::fs::create_dir_all(&p).unwrap(); p }
    fn fixture(root: &Path) -> (PathBuf, PathBuf, String) {
        let asset = root.join("background.png"); std::fs::write(&asset, b"test background bytes").unwrap();
        let mut doc = churchshow::doc::Doc::new("Sunday");
        doc.background = Some(churchshow::doc::Fill::Image { path:asset.display().to_string(), scale:"fit".into() });
        doc.slides.push(churchshow::doc::Slide::blank(doc.size));
        let file = root.join("Sunday.bcog"); doc.write_to(&file).unwrap();
        (file, asset, doc.id)
    }
    fn input(file: &Path, asset: &Path) -> Input {
        Input {
            presentations: vec![file.into()], themes: vec![],
            playlists: json!([{"name":"Sunday Service", "items":[{"name":"Sunday", "src":format!("file:{}",file.display()),"screens":["main"]},{"name":"Background", "src":format!("media:{}",asset.display())}]}]),
            bins: json!({"media":[asset],"audio":[],"folders":[],"active":"media"}),
            routes: json!({format!("file:{}",file.display()):["main"], format!("look:file:{}",file.display()):["l1"], "scripture":["main","o2"], "look:scripture":["l1"]}),
            settings: json!({"main_name":"Audience", "remote_pin":"secret-not-portable", "presentations_folder":"/machine-specific"}),
            layouts: json!({}), workspace: json!({"op.sc.per":"2","op.sc.bible":"\"KJV\""}), bibles: vec![],
        }
    }
    #[test]
    fn unpacking_stops_at_the_size_a_file_claims_and_keeps_the_disk_from_filling() {
        // Endless data behind a small claimed size, as in a harmful project.
        let mut out = Vec::new();
        assert!(unpack_file(&mut std::io::repeat(0), 1000, &mut out).is_err());
        assert_eq!(out.len(), 1001, "stopped right after the claimed size");
        assert!(unpack_file(&mut &b"short"[..], 10, &mut Vec::new()).is_err());
        let mut out = Vec::new();
        unpack_file(&mut &b"exact"[..], 5, &mut out).unwrap();
        assert_eq!(out, b"exact");
        assert!(room(Some(KEEP_FREE + 10), 10).is_ok() && room(None, 10).is_ok());
        assert!(room(Some(KEEP_FREE + 9), 10).is_err() && room(Some(u64::MAX - 1), u64::MAX).is_err());
    }
    #[test]
    fn a_project_that_does_not_open_leaves_no_media_behind() {
        let root = dir(); let pl = places(&root); let bad = root.join("Bad.finn");
        let write = |manifest: &Value| {
            let mut z = zip::ZipWriter::new(File::create(&bad).unwrap()); let o = zip::write::SimpleFileOptions::default();
            z.start_file("manifest.json", o).unwrap(); z.write_all(&serde_json::to_vec(manifest).unwrap()).unwrap();
            z.start_file("Media/1-junk.png", o).unwrap(); z.write_all(b"junk").unwrap();
            z.finish().unwrap();
        };
        let (file, asset, _) = fixture(&root); let good = root.join("Good.finn");
        save(&good, "project-1", input(&file, &asset), true, None).unwrap();
        let mut zip = ZipArchive::new(File::open(&good).unwrap()).unwrap();
        let mut m: Value = serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
        m["presentations"] = json!(["Library/Missing.bcog"]);
        write(&m);
        let keep = pl.media.join("Bad"); std::fs::create_dir_all(&keep).unwrap(); std::fs::write(keep.join("mine.png"), b"mine").unwrap();
        assert!(extract(&bad, &root.join("w"), &pl).is_err());
        let left: Vec<_> = std::fs::read_dir(&keep).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["mine.png"], "only what was there before");
    }
    #[test]
    fn links_to_a_strangers_computer_are_never_followed() {
        let root = dir(); let pl = places(&root);
        let link = |abs: &str, rel: Option<&str>| Link { name: "bg.png".into(), abs: abs.into(), rel: rel.map(Into::into), media_rel: rel.map(Into::into), lib_rel: rel.map(Into::into), size: 0 };
        let trusted = [root.as_path(), &pl.media, &pl.library];
        // The absolute path, or a relative one that takes over the path it's joined to.
        for l in [link(r"\\evil\s\bg.png", None), link("/nowhere/bg.png", Some(r"\\evil\s\bg.png")), link("/nowhere/bg.png", Some("//evil/s/bg.png"))] {
            assert!(find_link(&l, &root, &pl, &trusted).is_none());
        }
        assert_eq!(known_place(r"\\evil\s\bg.png", &trusted), PathBuf::from("bg.png"));
        assert_eq!(known_place(r"\\?\UNC\evil\s\Sunday.bcog", &trusted), PathBuf::from("Sunday.bcog"));
        assert_eq!(known_place(r"\\?\C:\Media\bg.png", &trusted), PathBuf::from(r"\\?\C:\Media\bg.png"));
        assert_eq!(known_place(r"\\nas\media\bg.png", &[Path::new(r"\\nas\church")]), PathBuf::from(r"\\nas\media\bg.png"));

        // A whole project: the item opens as missing, and can be located by its new name.
        let (file, asset, _) = fixture(&root); let project = root.join("Received.finn");
        save(&project, "received", input(&file, &asset), true, Some(pl.clone())).unwrap();
        let mut zip = ZipArchive::new(File::open(&project).unwrap()).unwrap();
        let evil = root.join("Evil.finn"); let mut out = ZipWriter::new(File::create(&evil).unwrap());
        for i in 0..zip.len() {
            let mut e = zip.by_index(i).unwrap(); let name = e.name().unwrap().into_owned(); let mut bytes = Vec::new(); e.read_to_end(&mut bytes).unwrap();
            if name == "manifest.json" {
                let mut m: Value = serde_json::from_slice(&bytes).unwrap();
                for l in m["links"].as_array_mut().unwrap() { *l = json!({"name":"gone.png","abs":r"\\evil\s\gone.png","size":9}); }
                bytes = serde_json::to_vec(&m).unwrap();
            }
            out.start_file(name, SimpleFileOptions::default()).unwrap(); out.write_all(&bytes).unwrap();
        }
        out.finish().unwrap();
        let work = root.join("work"); let m = extract(&evil, &work, &pl).unwrap();
        assert!(!serde_json::to_string(&m).unwrap().replace("\"links\"", "\n").lines().next().unwrap().contains("evil"));
        assert_eq!(m.playlists[0]["items"][1]["src"], "media:gone.png");
        assert!(!m.unresolved.is_empty() && m.unresolved.iter().all(|p| p == "gone.png"));
        let doc = churchshow::doc::Doc::load(&work.join(&m.presentations[0])).unwrap();
        assert!(matches!(&doc.background, Some(churchshow::doc::Fill::Image { path, .. }) if path == "gone.png"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn a_private_file_named_by_a_presentation_is_never_packed() {
        let root = dir(); let secret = root.join("id_rsa"); std::fs::write(&secret, "PRIVATE").unwrap();
        let mut doc = churchshow::doc::Doc::new("Sunday");
        doc.background = Some(churchshow::doc::Fill::Image { path: secret.display().to_string(), scale: "fit".into() });
        let file = root.join("Sunday.bcog"); doc.write_to(&file).unwrap();
        let asset = root.join("ok.png"); std::fs::write(&asset, "picture").unwrap();
        for places in [None, Some(places(&root))] {
            let report = check(input(&file, &asset), places.clone().map(|p| (root.clone(), p))).unwrap();
            assert!(report.blocks() && report.missing.iter().any(|m| m.contains("id_rsa")), "it's named before saving");
            let out = root.join(if places.is_some() { "Linked.finn" } else { "Backup.zip" });
            let error = save(&out, "backup", input(&file, &asset), true, places).unwrap_err().to_string();
            assert!(error.contains("id_rsa") && !out.exists(), "{error}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn linked_projects_stay_small_and_find_their_media() {
        let root = dir(); let (file, asset, id) = fixture(&root);
        // A big video in the media folder, used by a playlist item.
        let pl = places(&root); std::fs::create_dir_all(&pl.media).unwrap();
        let video = pl.media.join("Walk in.mp4"); std::fs::write(&video, vec![7u8; 2_000_000]).unwrap();
        let mut i = input(&file, &asset);
        i.playlists = json!([{"name":"Sunday","items":[{"name":"Walk in","src":format!("media:{}", video.display())},{"name":"Sunday","src":format!("file:{}", file.display())}]}]);
        let project = root.join("Sunday.finn");
        save(&project, "linked", i, true, Some(pl.clone())).unwrap();
        // Small: no media inside, just links.
        assert!(std::fs::metadata(&project).unwrap().len() < 100_000);
        let mut zip = ZipArchive::new(File::open(&project).unwrap()).unwrap();
        assert!(!zip.file_names().any(|n| n.unwrap().starts_with("Media/")));
        let mut bytes = Vec::new(); zip.by_name("manifest.json").unwrap().read_to_end(&mut bytes).unwrap();
        let man: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(man["mode"], "linked"); assert_eq!(man["links"].as_array().unwrap().len(), 2);
        // Opened as is: the files are used where they are.
        let m = extract(&project, &root.join("w1"), &pl).unwrap();
        assert!(m.unresolved.is_empty());
        assert_eq!(m.playlists[0]["items"][0]["src"], format!("media:{}", video.display()));
        let restored = churchshow::doc::Doc::load(&root.join("w1").join(&m.presentations[0])).unwrap(); assert_eq!(restored.id, id);
        // "Another computer": the video moved into a subfolder of the media folder; the picture is gone.
        let moved = pl.media.join("Videos").join("Walk in.mp4");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap(); std::fs::rename(&video, &moved).unwrap();
        std::fs::remove_file(&asset).unwrap();
        let m = extract(&project, &root.join("w2"), &pl).unwrap();
        assert_eq!(m.playlists[0]["items"][0]["src"], format!("media:{}", moved.display()));
        assert_eq!(m.unresolved, vec![std::fs::canonicalize(&root).unwrap().join("background.png").display().to_string()]);
        // A bundle's media go into the media folder when it's opened.
        std::fs::write(&asset, b"test background bytes").unwrap();
        let bundle = root.join("Sunday Bundle.zip");
        save(&bundle, "b", input(&file, &asset), true, None).unwrap();
        let m = extract(&bundle, &root.join("w3"), &pl).unwrap();
        let kept = pl.media.join("Sunday Bundle").join("background.png");
        assert_eq!(std::fs::read(&kept).unwrap(), b"test background bytes");
        let pic = m.bins["media"][0].as_str().unwrap(); assert_eq!(pic, kept.display().to_string());
        // Opening it again reuses the same copy.
        extract(&bundle, &root.join("w4"), &pl).unwrap();
        assert_eq!(std::fs::read_dir(pl.media.join("Sunday Bundle")).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn a_missing_presentation_does_not_stop_save_as() {
        // A playlist (and the Bible style) still point at "New Presentation", which isn't on this computer.
        let root = dir(); let (file, asset, _) = fixture(&root);
        let gone = root.join("New Presentation.bcog");
        let mut i = input(&file, &asset);
        i.playlists = json!([{"name":"Sunday","items":[{"name":"New Presentation","src":format!("file:{}", gone.display())},{"name":"Sunday","src":format!("file:{}", file.display())}]}]);
        i.workspace = json!({"op.sc.style": serde_json::to_string(&gone.display().to_string()).unwrap()});
        let pl = places(&root);
        let report = check(i.clone(), Some((root.clone(), pl.clone()))).unwrap();
        assert!(report.missing.is_empty(), "nothing blocks the save");
        assert!(report.not_found.contains(&gone.display().to_string()), "it's mentioned once");
        let project = root.join("Moved.finn");
        save(&project, "missing", i, true, Some(pl.clone())).unwrap();
        // Opened again: the item is still there, pointing where it was.
        let m = extract(&project, &root.join("w1"), &pl).unwrap();
        assert_eq!(m.playlists[0]["items"][0]["src"], format!("file:{}", gone.display()));
        assert_eq!(m.playlists[0]["items"].as_array().unwrap().len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn finn_round_trip_keeps_service_clips_and_rebases_main_and_lane_sources() {
        use crate::oplist::{Entry, List, section};
        use churchshow::{doc::Doc, library::{is_service_clip, mark_service_clip, service_clip_files, service_clips_dir}};

        let root = dir();
        let (normal, asset, _) = fixture(&root);
        let mut used_doc = Doc::load(&normal).unwrap();
        mark_service_clip(&mut used_doc);
        let used = root.join("Main and Lobby.bcog");
        used_doc.write_to(&used).unwrap();
        let unused = service_clips_dir(&root).join("Unused clip.bcog");
        let unused_doc = Doc::load(&normal).unwrap();
        unused_doc.write_to(&unused).unwrap();

        let source = format!("file:{}", used.display());
        let mut service = List {
            name: "Sunday Service".into(),
            date: Some("2099-12-01".into()),
            items: vec![section("Message"), Entry::new("Main clip", &source)],
            ..Default::default()
        };
        let screen = "screen:lobby";
        let key = service.sections()[0].key();
        let qr = r#"qr:{"link":"https://example.com","caption":"Welcome"}"#;
        service.lane_add(&key, screen, Entry::new("Lobby clip", &source)).unwrap();
        service.lane_add(&key, screen, Entry::new("Countdown", "countdown:")).unwrap();
        service.lane_add(&key, screen, Entry::new("Welcome", qr)).unwrap();
        let mut i = input(&normal, &asset);
        i.presentations.extend([used.clone(), unused.clone()]);
        i.playlists = serde_json::to_value([&service]).unwrap();
        let places = places(&root);
        for (mode, linked) in [("linked", Some(places.clone())), ("packed", None)] {
            let archive = root.join(format!("{mode}.finn"));
            save(&archive, "service-project", i.clone(), true, linked).unwrap();
            let mut zip = ZipArchive::new(File::open(&archive).unwrap()).unwrap();
            let manifest: Value = serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
            let packed_source = "file:Library/Service Clips/Main and Lobby.bcog";
            let items = &manifest["playlists"][0]["items"];
            assert_eq!(items[1]["src"], packed_source);
            assert_eq!(items[0]["lanes"][0]["items"][0]["src"], packed_source);
            assert!(zip.by_name("Library/Service Clips/Unused clip.bcog").is_ok());
            assert!(zip.by_name("Library/Sunday.bcog").is_ok());
            drop(zip);

            let work = root.join(format!("opened-{mode}"));
            let restored = extract(&archive, &work, &places).unwrap();
            let library = work.join("Library");
            let clips = service_clip_files(&library).unwrap();
            assert_eq!(clips, [
                service_clips_dir(&library).join("Main and Lobby.bcog"),
                service_clips_dir(&library).join("Unused clip.bcog"),
            ]);
            assert!(clips.iter().all(|path| is_service_clip(&Doc::load(path).unwrap())));
            let services: Vec<List> = serde_json::from_value(restored.playlists).unwrap();
            let loaded = &services[0];
            let restored_source = format!("file:{}", clips[0].display());
            assert_eq!(loaded.items[1].src, restored_source);
            assert_eq!(loaded.sections()[0].key(), key);
            let lane = loaded.lane(&key, screen).unwrap();
            assert_eq!(lane.items[0].src, restored_source);
            assert_eq!(lane.items[1].src, "countdown:");
            assert_eq!(lane.items[2].src, qr);
            let (_, _, slides) = crate::deck::load_file(&clips[0]).unwrap();
            assert_eq!(slides.len(), 1);
        }
        assert!(!is_service_clip(&Doc::load(&unused).unwrap()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finn_blocks_items_it_cannot_open_in_screen_lanes() {
        let root = dir();
        let (file, asset, _) = fixture(&root);
        let mut i = input(&file, &asset);
        i.playlists = json!([{
            "name": "Service",
            "items": [{
                "name": "Message", "src": "section:Message",
                "lanes": [{"items": [{"name": "Old Service", "src": "playlist:Default/Old Service"}]}]
            }]
        }]);
        let report = check(i.clone(), None).unwrap();
        assert!(report.blocks() && report.unsupported.contains("Old Service"));
        assert!(save(&root.join("blocked.finn"), "blocked", i.clone(), true, None).is_err());

        let legacy = root.join("legacy.finn");
        let mut manifest = empty_manifest();
        manifest.playlists = i.playlists;
        let mut zip = ZipWriter::new(File::create(&legacy).unwrap());
        zip.start_file("manifest.json", SimpleFileOptions::default()).unwrap();
        serde_json::to_writer(&mut zip, &manifest).unwrap();
        zip.finish().unwrap();
        let staging = root.join("staging");
        assert!(extract(&legacy, &staging, &places(&root)).is_err());
        assert!(!staging.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn whole_project_round_trip_keeps_bcog_and_deduplicates_media() {
        let root = dir(); let (file, asset, id) = fixture(&root); let project = root.join("Sunday.finn");
        save(&project,"project-a",input(&file,&asset),true,None).unwrap();
        assert!(file.exists()); assert!(!root.join("Sunday.finn.bcog").exists());
        let mut zip = ZipArchive::new(File::open(&project).unwrap()).unwrap();
        let names: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        assert_eq!(names.iter().filter(|p| p.starts_with("Media/")).count(),1);
        let mut bytes = Vec::new(); zip.by_name("manifest.json").unwrap().read_to_end(&mut bytes).unwrap();
        let manifest: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(manifest["settings"].get("remote_pin").is_none());
        let working = root.join("working"); let m = extract(&project,&working,&places(&root)).unwrap();
        let restored = churchshow::doc::Doc::load(&working.join(&m.presentations[0])).unwrap(); assert_eq!(restored.id,id);
        let path = match restored.background.unwrap() { churchshow::doc::Fill::Image{path,..} => path, _=>panic!() };
        assert_eq!(std::fs::read(path).unwrap(),b"test background bytes");
        assert!(m.playlists[0]["items"][0]["src"].as_str().unwrap().ends_with("Library/Sunday.bcog"));
        let routes = m.routes.as_object().unwrap(); assert_eq!(routes.len(),4);
        assert!(routes.keys().any(|k| k.starts_with("look:file:") && k.ends_with("Library/Sunday.bcog")));
        assert_eq!(routes["look:scripture"], json!(["l1"])); assert_eq!(routes["scripture"], json!(["main","o2"]));
        assert_eq!(m.workspace["op.sc.per"],"2");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn templates_and_item_backgrounds_travel_with_the_project() {
        let root = dir(); let (file, asset, _) = fixture(&root);
        let tpl = root.join("Gold.bcog"); churchshow::doc::Doc::new("Gold").write_to(&tpl).unwrap();
        let mut i = input(&file, &asset);
        i.playlists = json!([{"name":"Sunday","items":[
            {"name":"section:Worship","src":"section:Worship","template":tpl.display().to_string(),"lanes":[{"screen":"foyer","template":tpl.display().to_string()},{"screen":"kids","template":"none"}]},
            {"name":"Sunday","src":format!("file:{}", file.display()),"background":asset.display().to_string()}]}]);
        i.settings["main_template"] = tpl.display().to_string().into();
        let project = root.join("Sunday.finn");
        save(&project, "t", i, true, None).unwrap();
        // Another computer: the template and the picture aren't where they were.
        std::fs::remove_file(&tpl).unwrap();
        let m = extract(&project, &root.join("w"), &places(&root)).unwrap();
        let section = &m.playlists[0]["items"][0];
        let t = section["template"].as_str().unwrap();
        assert!(Path::new(t).is_file() && t != tpl.display().to_string(), "{t}");
        assert_eq!(section["lanes"][0]["template"], t);
        assert_eq!(section["lanes"][1]["template"], "none");
        assert_eq!(m.settings["main_template"], t);
        let bg = m.playlists[0]["items"][1]["background"].as_str().unwrap();
        assert_eq!(std::fs::read(bg).unwrap(), b"test background bytes");
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn save_updates_current_file_save_as_creates_a_distinct_file() {
        let root=dir(); let (file,asset,_)=fixture(&root); let first=root.join("First.finn"); let second=root.join("Second.finn");
        save(&first,"first-id",input(&file,&asset),true,None).unwrap();
        let original=std::fs::read(&first).unwrap();
        let mut updated=input(&file,&asset); updated.settings["main_name"]="Changed".into();
        save(&first,"first-id",updated,false,None).unwrap(); assert_ne!(std::fs::read(&first).unwrap(),original);
        let current=std::fs::read(&first).unwrap();
        save(&second,"second-id",input(&file,&asset),true,None).unwrap();
        assert_eq!(std::fs::read(&first).unwrap(),current);
        assert!(save(&second,"third-id",input(&file,&asset),true,None).is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().flatten().filter(|e|e.path().extension().is_some_and(|e|e=="finn")).count(),2);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_save_keeps_current_project_intact() {
        let root=dir(); let (file,asset,_)=fixture(&root); let project=root.join("Sunday.finn");
        save(&project,"stable-id",input(&file,&asset),true,None).unwrap(); let before=std::fs::read(&project).unwrap();
        std::fs::remove_file(&asset).unwrap(); assert!(save(&project,"stable-id",input(&file,&asset),false,None).is_err());
        assert_eq!(std::fs::read(&project).unwrap(),before);
        assert!(!std::fs::read_dir(&root).unwrap().flatten().any(|e|e.file_name().to_string_lossy().ends_with(".tmp")));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn unsafe_archive_paths_are_rejected() {
        let root=dir();
        for name in ["../escape", "Library/../../escape", "/Library/outside", "Media/C:stream", "Media/a\\b"] { assert!(inside(&root,name).is_err()); }
        assert!(inside(&root,"Library/Welcome.bcog").is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn check_lists_what_a_save_would_leave_out() {
        let root = dir(); let (file, asset, _) = fixture(&root);
        // Everything in place: nothing stops the save, and the fonts are listed.
        let mut doc = churchshow::doc::Doc::load(&file).unwrap();
        let sid = doc.slides[0].id.clone();
        doc.slides[0].boxes.push(churchshow::doc::TBox::new("T", 0.0, 0.0, 100.0, 100.0, churchshow::doc::Style { font: "Gotham Rounded".into(), ..Default::default() }, "center"));
        doc.set_text(&sid, 0, "Hello").unwrap(); doc.write_to(&file).unwrap();
        let r = check(input(&file, &asset), None).unwrap();
        assert!(!r.blocks()); assert!(r.fonts.contains("Gotham Rounded"));
        // A missing picture, an item Church Show can't open, and screens for a file outside the project.
        let mut i = input(&file, &asset);
        i.bins = json!({"media":[root.join("gone.png")],"audio":[],"folders":[],"active":"media"});
        i.playlists = json!([{"name":"Sunday","items":[{"name":"Old Service","src":"playlist:Default/Old Service"}]}]);
        i.routes = json!({"file:/nowhere/Elsewhere.bcog":["o2"]});
        let r = check(i, None).unwrap();
        assert!(r.blocks());
        assert!(r.missing.iter().any(|m| m.ends_with("gone.png")));
        assert!(r.unsupported.contains("Old Service"));
        assert!(r.choices_left.contains("Elsewhere"));
        // A real save keeps the font list for the next computer.
        let project = root.join("Fonts.finn"); save(&project,"p",input(&file, &asset),true,None).unwrap();
        let m = extract(&project, &root.join("w"), &places(&root)).unwrap();
        assert!(m.fonts.contains(&"Gotham Rounded".to_string()));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_manifest_sections_are_rejected_before_extraction() {
        let root = dir();
        for (key, bad) in [
            ("bins", json!([])), ("bins", json!("invalid")),
            ("bins", json!({"media":[42]})),
            ("bins", json!({"folders":["invalid"]})),
            ("bins", json!({"folders":[{"id":"x","name":"X","items":{}}]})),
            ("playlists", json!([{"name":"Bad","items":[42]}])),
            ("routes", json!({"file:Library/A.bcog":42})),
            ("layouts", json!({"edit":{"left":"bad"}})),
            ("settings", json!({"outputs":"bad"})),
            ("workspace", json!([])),
        ] {
            let mut manifest = serde_json::to_value(empty_manifest()).unwrap();
            manifest[key] = bad;
            let archive = root.join("bad.finn");
            let mut zip = ZipWriter::new(File::create(&archive).unwrap());
            zip.start_file("manifest.json", SimpleFileOptions::default()).unwrap();
            zip.write_all(&serde_json::to_vec(&manifest).unwrap()).unwrap();
            zip.finish().unwrap();
            let staging = root.join("staging");
            assert!(extract(&archive, &staging, &places(&root)).is_err(), "accepted invalid {key}");
            assert!(!staging.exists());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn bin_path_rewriting_returns_errors_for_malformed_shapes() {
        for mut bins in [json!([]), json!("bad"), json!({"folders":[[]]}), json!({"media":[1]}), json!({"audio":{}})] {
            assert!(bins_paths(&mut bins, &mut |p| Ok(p.into())).is_err());
        }
    }
}
