//! Portable services and the immutable files used by their local projections.

use super::cache::durable_rename;
use super::wire::{self, RequestError, Service};
use crate::{deck, librarysync, oplist::List, sync_client::Client};
use anyhow::{Context, Result, ensure};
use churchshow::doc::{self, Doc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_ASSET: u64 = 4 * 1024 * 1024 * 1024;
const INLINE: [&str; 5] = ["song:", "scripture:", "trivia:", "qr:", "countdown:"];
pub const ITEM_ID: &str = "team_item_id";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Body {
    pub list: List,
    pub files: BTreeMap<String, FileInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct FileInfo {
    pub name: String,
}

impl Body {
    pub fn refs(&self) -> Vec<&str> {
        self.files.keys().map(String::as_str).collect()
    }
}

pub(super) fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn check_sha(value: &str) -> Result<&str> {
    ensure!(
        librarysync::is_sha(value) && !value.bytes().any(|b| b.is_ascii_uppercase()),
        "Invalid Team Library asset reference."
    );
    Ok(value)
}

fn blob_ref(value: &str) -> Result<&str> {
    check_sha(
        value
            .strip_prefix("blob:")
            .context("A Team Library asset must use a blob reference.")?,
    )
}

fn basename(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or_default()
}

fn extension(name: &str) -> &str {
    basename(name)
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .unwrap_or("bin")
}

/// The ending of `name` if it is one Church Show opens ("jpg", "mp4", "bcog"), so "02-Evergreen" and "St.Paul" have none.
pub(super) fn known_ending(name: &str) -> Option<&str> {
    let path = Path::new(basename(name));
    (churchshow::media::is_media_file(path) || doc::is_native_path(path)).then(|| extension(name))
}

/// The ending a file from the Team Library needs to open. A name saved without one (0.89.2 and 0.89.3 did that)
/// gets it from the file itself.
pub(super) fn ending(root: &Path, hash: &str, name: &str) -> String {
    if let Some(known) = known_ending(name) {
        return known.to_owned();
    }
    let mut head = [0u8; 16];
    let read = blob_path(root, hash).ok().and_then(|p| File::open(p).ok()).and_then(|mut f| f.read(&mut head).ok()).unwrap_or(0);
    churchshow::media::ending_of(&head[..read]).unwrap_or_else(|| extension(name)).to_owned()
}

pub(super) fn service_dir(root: &Path, service_id: &str) -> PathBuf {
    root.join("render").join(sha(service_id.as_bytes()))
}

fn blob_path(root: &Path, hash: &str) -> Result<PathBuf> {
    Ok(root.join("blobs").join(check_sha(hash)?))
}

fn file_source(source: &str) -> Option<(&str, &str)> {
    ["file:", "media:"]
        .into_iter()
        .find_map(|kind| source.strip_prefix(kind).map(|path| (kind, path)))
}

fn inline_source(source: &str) -> Option<(&str, &str)> {
    INLINE
        .into_iter()
        .find_map(|kind| source.strip_prefix(kind).map(|body| (kind, body)))
}

fn is_file_field(key: &str) -> bool {
    matches!(key, "path" | "template" | "background")
}

/// The embedded song is the snapshot. Compare its contents independently of
/// machine-local template paths and its placement in Main or a lane.
pub(super) fn inline_songs(list: &List) -> BTreeSet<String> {
    fn add(src: &str, songs: &mut BTreeSet<String>) {
        if let Some(json) = src.strip_prefix("song:")
            && let Ok(spec) = serde_json::from_str::<Value>(json)
            && let Some(song) = spec.get("song").filter(|song| song.is_object())
        {
            songs.insert(song.to_string());
        }
    }

    let mut songs = BTreeSet::new();
    for entry in &list.items {
        add(&entry.src, &mut songs);
        for lane in entry
            .extra
            .get("lanes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for item in lane["items"].as_array().into_iter().flatten() {
                if let Some(src) = item["src"].as_str() {
                    add(src, &mut songs);
                }
            }
        }
    }
    songs
}

/// Reject Team Library paths on a personal write without imposing the portable
/// format on personal sources or changing existing list contents.
pub(super) fn validate_personal_changes(
    before: &[List],
    after: &[List],
    is_team_path: impl Fn(&Path) -> bool,
) -> Result<()> {
    fn visit(value: &Value, check: &impl Fn(&Path) -> Result<()>) -> Result<()> {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    if let Some(source) = value
                        .as_str()
                        .filter(|_| matches!(key.as_str(), "src" | librarysync::LANE_SYNC_SOURCE))
                    {
                        visit_source(source, check)?;
                    } else if let Some(path) = value.as_str().filter(|_| is_file_field(key)) {
                        check(Path::new(path))?;
                    } else if key == librarysync::LANE_SYNC_LOCAL {
                        for field in ["wire", "resolved"] {
                            if let Some(source) = value[field].as_str() {
                                visit_source(source, check)?;
                            }
                        }
                    } else {
                        visit(value, check)?;
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    visit(item, check)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn visit_source(source: &str, check: &impl Fn(&Path) -> Result<()>) -> Result<()> {
        if let Some((_, path)) = file_source(source) {
            check(Path::new(path))?;
        } else if let Some((_, body)) = inline_source(source)
            && let Ok(body) = serde_json::from_str::<Value>(body)
        {
            visit(&body, check)?;
        }
        Ok(())
    }

    let before: BTreeMap<_, _> = before.iter().map(|list| (list.id.as_str(), list)).collect();
    for list in after {
        if before.get(list.id.as_str()).copied() != Some(list) {
            visit(&serde_json::to_value(list)?, &|path| {
                ensure!(
                    !is_team_path(path),
                    "My Library can't link to files in a Team Library."
                );
                Ok(())
            })?;
        }
    }
    Ok(())
}

/// Walk the known playback sources and file fields, including encoded generated items
/// and lane entries. Strip the personal sync lane fallback on both sides.
pub(super) fn walk(
    list: &mut List,
    mut file: impl FnMut(&str, bool, bool) -> Result<String>,
) -> Result<()> {
    map_list(list, &mut |field| match field {
        Field::File(path, presentation, hint) => file(path, presentation, hint).map(Some),
        Field::Scripture(_) => Ok(None),
    })
}

enum Field<'a> {
    File(&'a str, bool, bool),
    Scripture(&'a Value),
}

fn map_list(
    list: &mut List,
    map_field: &mut impl FnMut(Field<'_>) -> Result<Option<String>>,
) -> Result<()> {
    fn map(
        value: &mut Value,
        map_field: &mut impl FnMut(Field<'_>) -> Result<Option<String>>,
    ) -> Result<()> {
        match value {
            Value::Object(object) => {
                object.remove(librarysync::LANE_SYNC_LOCAL);
                object.remove(librarysync::LANE_SYNC_SOURCE);
                object.remove(librarysync::FOREIGN_SOURCE);
                for (key, value) in object {
                    if key == "src" {
                        let source = value
                            .as_str()
                            .context("A Team Library item has no source.")?;
                        if let Some((kind, path)) = file_source(source) {
                            *value = format!(
                                "{kind}{}",
                                map_field(Field::File(path, kind == "file:", false))?
                                    .context("Missing Team Library asset.")?
                            )
                            .into();
                        } else if let Some((kind, body)) = inline_source(source) {
                            if kind != "countdown:" || !body.is_empty() {
                                let mut body: Value = serde_json::from_str(body)?;
                                ensure!(body.is_object(), "Invalid inline Team Library item.");
                                let fallback = if kind == "scripture:"
                                    && body["team_scripture"]["path"].as_str().is_none()
                                {
                                    map_field(Field::Scripture(&body))?
                                } else {
                                    None
                                };
                                map(&mut body, map_field)?;
                                if let Some(path) = fallback {
                                    body["team_scripture"] = json!({ "path": path });
                                }
                                *value = format!("{kind}{body}").into();
                            }
                        } else {
                            ensure!(
                                source.starts_with("section:"),
                                "Unsupported source in a Team Library service."
                            );
                        }
                    } else if is_file_field(key) && value.is_string() {
                        let path = value.as_str().unwrap_or_default();
                        let color = key == "background"
                            && path.starts_with('#')
                            && matches!(path.len(), 4 | 5 | 7 | 9)
                            && path[1..].bytes().all(|b| b.is_ascii_hexdigit());
                        if !path.is_empty() && !color {
                            *value =
                                map_field(Field::File(path, key == "template", key == "path"))?
                                    .context("Missing Team Library asset.")?
                                    .into();
                        }
                    } else {
                        map(value, map_field)?;
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    map(item, map_field)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    let mut value = serde_json::to_value(&*list)?;
    map(&mut value, map_field)?;
    *list = serde_json::from_value(value)?;
    Ok(())
}

/// A section and each Main or lane item have identities independent of their order.
pub(super) fn normalize_ids(list: &mut List, generate: bool) -> Result<()> {
    fn ensure_id(
        item: &mut serde_json::Map<String, Value>,
        ids: &mut BTreeSet<String>,
        generate: bool,
    ) -> Result<bool> {
        let section = item
            .get("src")
            .and_then(Value::as_str)
            .context("A Team Library item has no source.")?
            .starts_with("section:");
        let key = if section { "sid" } else { ITEM_ID };
        if !item
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|id| wire::check_id(id).is_ok() && ids.insert(id.to_owned()))
        {
            ensure!(
                generate,
                "A Team Library item has a missing or duplicate identity."
            );
            let id = doc::new_id();
            ids.insert(id.clone());
            item.insert(key.into(), id.into());
        }
        Ok(section)
    }

    ensure!(
        list.date
            .as_ref()
            .is_some_and(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()),
        "Team Library services need a date."
    );
    let mut ids = BTreeSet::new();
    for item in &mut list.items {
        let mut value = serde_json::to_value(&*item)?;
        let object = value
            .as_object_mut()
            .context("Invalid Team Library item.")?;
        if ensure_id(object, &mut ids, generate)? {
            for lane in object
                .get_mut("lanes")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                for item in lane
                    .get_mut("items")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    let item = item
                        .as_object_mut()
                        .context("Invalid Team Library lane item.")?;
                    ensure!(
                        !ensure_id(item, &mut ids, generate)?,
                        "A lane cannot contain a section."
                    );
                }
            }
        }
        *item = serde_json::from_value(value)?;
    }
    Ok(())
}

struct Export<'a> {
    root: &'a Path,
    allow: &'a dyn Fn(&Path) -> bool,
    docs: BTreeMap<PathBuf, String>,
    files: BTreeMap<String, FileInfo>,
    replacement: Option<(&'a Path, &'a Doc)>,
}

impl Export<'_> {
    /// The hash of a file `Import::file` made here, from its name (`<hash>.<ending>`), so it isn't read and copied
    /// again on every change to its service. None if it isn't one of those, or its stored copy is gone.
    fn stored(&self, path: &Path) -> Option<String> {
        let render = self.root.canonicalize().ok()?.join("render");
        if !path.starts_with(render) || path.parent()?.file_name()? != "media" {
            return None;
        }
        let hash = check_sha(path.file_stem()?.to_str()?).ok()?;
        let blob = blob_path(self.root, hash).ok()?.metadata().ok()?;
        (blob.is_file() && blob.len() == path.metadata().ok()?.len()).then(|| hash.to_string())
    }

    fn file(&mut self, source: &str, presentation: bool, path_field: bool) -> Result<String> {
        let path = Path::new(source);
        let canonical = path
            .canonicalize()
            .with_context(|| format!("Couldn't find “{}”.", basename(source)))?;
        ensure!(
            (self.allow)(&canonical),
            "This file belongs to a different Team Library workspace."
        );
        let presentation = presentation || (path_field && doc::is_native_path(path));
        if presentation {
            if let Some(hash) = self.docs.get(&canonical) {
                return Ok(format!("blob:{hash}"));
            }
            let mut document = match self.replacement {
                Some((target, document)) if target == canonical => document.clone(),
                _ => deck::doc_from_path(&canonical)?,
            };
            let hash = self.document(&mut document)?;
            self.docs.insert(canonical, hash.clone());
            return Ok(format!("blob:{hash}"));
        }
        // A presentation from someone else could name any file on this computer: only media is shared, or a file
        // that already came from the Team Library.
        ensure!(
            churchshow::media::is_media_file(&canonical)
                || self.root.canonicalize().is_ok_and(|root| canonical.starts_with(root)),
            "“{}” isn't a picture, video, sound or PDF, so it can't be shared. Remove it from the slide or item that uses it, then try again.",
            basename(source)
        );
        if let Some(hash) = self.stored(&canonical) {
            self.files.entry(hash.clone()).or_insert_with(|| FileInfo {
                name: basename(source).to_owned(),
            });
            return Ok(format!("blob:{hash}"));
        }
        let mut input = File::open(&canonical)?;
        let staging = self.root.join("blobs").join(doc::new_id());
        fs::create_dir_all(staging.parent().unwrap())?;
        let result = (|| {
            let mut out = File::create(&staging)?;
            let mut digest = Sha256::new();
            let mut buf = vec![0u8; 64 * 1024];
            let mut size = 0;
            // A picture's bytes, kept so its new copy isn't opened again (a video is too big to keep).
            let mut whole = Vec::new();
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                size += n as u64;
                ensure!(size <= MAX_ASSET, "The Team Library file is too large.");
                digest.update(&buf[..n]);
                out.write_all(&buf[..n])?;
                if size <= churchshow::safewrite::KEEP_BYTES as u64 {
                    whole.extend_from_slice(&buf[..n]);
                }
            }
            let hash = format!("{:x}", digest.finalize());
            let dest = blob_path(self.root, &hash)?;
            if !dest.is_file() {
                out.sync_all()?;
                drop(out);
                durable_rename(&staging, &dest)?;
                if whole.len() as u64 == size {
                    churchshow::safewrite::keep(&dest, &whole);
                }
            }
            Ok::<_, anyhow::Error>(hash)
        })();
        let _ = fs::remove_file(&staging);
        let hash = result?;
        self.files.entry(hash.clone()).or_insert_with(|| FileInfo {
            name: basename(source).to_owned(),
        });
        Ok(format!("blob:{hash}"))
    }
    fn document(&mut self, document: &mut Doc) -> Result<String> {
        ensure!(
            !document.id.is_empty(),
            "The presentation needs an identity."
        );
        document.try_map_media_paths(|path| {
            *path = self.file(path, false, false)?;
            Ok(())
        })?;
        let bytes = serde_json::to_vec(&document)?;
        ensure!(
            bytes.len() as u64 <= librarysync::MAX_BODY,
            "The Team Library presentation is too large."
        );
        let hash = sha(&bytes);
        let dest = blob_path(self.root, &hash)?;
        if !dest.is_file() {
            churchshow::safewrite::write_kept(&dest, &bytes)?;
        }
        self.files.insert(
            hash.clone(),
            FileInfo {
                name: format!("{}.bcog", document.name),
            },
        );
        Ok(hash)
    }

    fn scripture(&mut self, value: &Value) -> Result<Option<String>> {
        let Some(bible) = value["bible"].as_str() else {
            return Ok(None);
        };
        if bible.eq_ignore_ascii_case("KJV") {
            return Ok(None);
        }
        let spec: deck::ScriptureSpec = serde_json::from_value(value.clone())?;
        if let Some(template) = spec.template.as_deref().filter(|path| !path.is_empty()) {
            ensure!(
                (self.allow)(&Path::new(template).canonicalize()?),
                "This template belongs to a different Team Library workspace."
            );
        }
        // A service made in Planner may reference a Bible absent on this computer.
        // Leave its inline passage alone in that case.
        if churchshow::bible::load(bible).is_err() {
            return Ok(None);
        }
        let mut document = deck::scripture_doc(&spec)?;
        self.document(&mut document)
            .map(|hash| Some(format!("blob:{hash}")))
    }
}

pub(super) fn export(
    root: &Path,
    mut list: List,
    allow: &dyn Fn(&Path) -> bool,
    replacement: Option<(&Path, &Doc)>,
) -> Result<Body> {
    normalize_ids(&mut list, true)?;
    let mut export = Export {
        root,
        allow,
        files: BTreeMap::new(),
        docs: BTreeMap::new(),
        replacement,
    };
    map_list(&mut list, &mut |field| match field {
        Field::File(path, presentation, hint) => export.file(path, presentation, hint).map(Some),
        Field::Scripture(value) => export.scripture(value),
    })?;
    // Personal metadata and machine-local UI state never identify the wire record.
    for info in export.files.values_mut() {
        info.name = basename(&info.name).to_string();
    }
    Ok(Body {
        list,
        files: export.files,
    })
}

pub(super) fn upload(
    root: &Path,
    client: &Client,
    body: &Body,
    session_ok: &dyn Fn() -> bool,
) -> Result<()> {
    for hash in body.files.keys() {
        ensure!(session_ok(), "The Team Library account changed.");
        if !wire::may_attach(client, hash)? {
            ensure!(session_ok(), "The Team Library account changed.");
            wire::claim_upload(client, &blob_path(root, hash)?, hash)?;
        }
    }
    Ok(())
}

fn require_blob(root: &Path, client: Option<&Client>, hash: &str) -> Result<PathBuf> {
    let blob = blob_path(root, hash)?;
    if !blob.is_file() {
        let client = client.context("A Team Library asset is missing from this computer.")?;
        fs::create_dir_all(blob.parent().unwrap())?;
        let temp = blob.with_extension(doc::new_id());
        let result = client
            .download(hash, &temp, MAX_ASSET, &|_, _| {})
            .map_err(RequestError::from)
            .map_err(anyhow::Error::from)
            .and_then(|_| durable_rename(&temp, &blob));
        let _ = fs::remove_file(&temp);
        result?;
    }
    Ok(blob)
}

struct Import<'a> {
    cache: &'a Path,
    render: PathBuf,
    body: &'a Body,
    refs: BTreeSet<&'a str>,
}

impl Import<'_> {
    fn file(&self, source: &str, presentation: bool, path_field: bool) -> Result<String> {
        let hash = blob_ref(source)?;
        ensure!(
            self.refs.contains(hash),
            "A Team Library asset is missing from the service's references."
        );
        let info = self
            .body
            .files
            .get(hash)
            .context("A Team Library asset is missing its file information.")?;
        let presentation =
            presentation || (path_field && extension(&info.name).eq_ignore_ascii_case("bcog"));
        let raw = blob_path(self.cache, hash)?;
        let dir = self.render.join(if presentation {
            "presentations"
        } else {
            "media"
        });
        fs::create_dir_all(&dir)?;
        if presentation {
            ensure!(
                raw.metadata()?.len() <= librarysync::MAX_BODY,
                "The Team Library presentation is too large."
            );
            // Check the untrusted bytes even if this presentation is already materialized.
            let mut document: Doc = serde_json::from_slice(&churchshow::safewrite::read(&raw)?)?;
            ensure!(
                document.format == doc::EXT
                    && document.version <= doc::VERSION
                    && !document.id.is_empty(),
                "Invalid Team Library presentation."
            );
            document.try_map_media_paths(|path| {
                *path = self.file(path, false, false)?;
                Ok(())
            })?;
            let path = dir.join(format!(
                "{hash}-{}.{}",
                sha(&serde_json::to_vec(&document)?),
                doc::EXT
            ));
            if !path.is_file() {
                churchshow::safewrite::write_kept(&path, &document.to_bytes()?)?;
            }
            return Ok(path
                .to_str()
                .context("The Team Library cache path is not valid text.")?
                .to_owned());
        }
        let path = dir.join(format!("{hash}.{}", ending(self.cache, hash, &info.name)));
        if !path.is_file() {
            // Keep the download separate from the file handed to playback.
            let temp = path.with_extension(doc::new_id());
            let result = match churchshow::safewrite::kept(&raw) {
                Some((bytes, _)) => fs::write(&temp, &bytes),
                None => fs::copy(&raw, &temp).map(|_| ()),
            }
            .and_then(|_| fs::rename(&temp, &path));
            let _ = fs::remove_file(&temp);
            result?;
        }
        Ok(path
            .to_str()
            .context("The Team Library cache path is not valid text.")?
            .to_owned())
    }
}

/// Find the assets still needed after rebasing. Either authorized snapshot can
/// supply a file whose other copy removed its catalog entry.
pub(super) fn used_files(
    root: &Path,
    list: &mut List,
    saved: &BTreeMap<String, FileInfo>,
    local: &BTreeMap<String, FileInfo>,
) -> Result<BTreeSet<String>> {
    let mut used = BTreeSet::new();
    let mut checked_docs = BTreeSet::new();
    walk(list, |path, presentation, path_field| {
        let hash = blob_ref(path)?;
        let info = local
            .get(hash)
            .or_else(|| saved.get(hash))
            .context("Missing Team Library asset information.")?;
        used.insert(hash.to_owned());
        if (presentation || path_field && extension(&info.name).eq_ignore_ascii_case(doc::EXT))
            && checked_docs.insert(hash.to_owned())
        {
            let mut document: Doc = serde_json::from_slice(&churchshow::safewrite::read(&blob_path(root, hash)?)?)?;
            document.try_map_media_paths(|path| {
                used.insert(blob_ref(path)?.to_owned());
                Ok(())
            })?;
        }
        Ok(path.to_owned())
    })?;
    Ok(used)
}

pub(super) fn project(
    root: &Path,
    client: Option<&Client>,
    id: &str,
    body: &Body,
    refs: &[String],
) -> Result<List> {
    wire::check_id(id)?;
    let mut list = body.list.clone();
    list.id = id.to_owned();
    normalize_ids(&mut list, false)?;
    let refs: BTreeSet<_> = refs.iter().map(String::as_str).collect();
    ensure!(
        body.files.keys().all(|hash| refs.contains(hash.as_str())),
        "A Team Library file is missing its asset reference."
    );
    for hash in &refs {
        require_blob(root, client, hash)?;
    }
    let import = Import {
        cache: root,
        render: service_dir(root, id),
        body,
        refs,
    };
    walk(&mut list, |path, presentation, hint| {
        import.file(path, presentation, hint)
    })?;
    Ok(list)
}

pub(super) fn project_remote(
    root: &Path,
    client: Option<&Client>,
    service: &Service,
) -> Result<List> {
    project(root, client, &service.id, &service.body, &service.refs)
}

pub(super) fn project_local(root: &Path, body: &Body) -> Result<List> {
    let refs: Vec<_> = body.files.keys().cloned().collect();
    project(root, None, &body.list.id, body, &refs)
}

pub(super) fn presentation_paths(list: &List) -> BTreeSet<PathBuf> {
    let mut paths = BTreeSet::new();
    let _ = walk(&mut list.clone(), |source, presentation, _| {
        if presentation {
            paths.insert(PathBuf::from(source));
        }
        Ok(source.to_owned())
    });
    paths
}

#[cfg(test)]
mod personal_validation_tests {
    use crate::oplist::{Entry, List, section};
    use crate::teams::{cache_root, validate_personal_changes};
    use serde_json::json;

    fn personal(id: &str, src: &str) -> List {
        List {
            id: id.into(),
            name: "Personal playlist".into(),
            items: vec![Entry::new("Item", src)],
            ..List::default()
        }
    }

    #[test]
    fn rejects_team_refs_in_main_inline_scripture_and_lane_items() {
        let cache_asset =
            cache_root().join("workspaces/previous-account/render/service/Passage.bcog");

        for kind in ["file:", "media:"] {
            let list = personal("main", &format!("{kind}{}", cache_asset.display()));
            assert!(validate_personal_changes(&[], &[list]).is_err());
        }

        let scripture = json!({
            "bible": "Imported",
            "reference": "John 3:16",
            "team_scripture": { "path": cache_asset },
        });
        let source = format!("scripture:{scripture}");
        let list = personal("scripture", &source);
        assert!(validate_personal_changes(&[], &[list]).is_err());

        let mut heading = section("Service");
        heading.extra.insert(
            "lanes".into(),
            json!([{
                "screen": "stage",
                "items": [{ "name": "Scripture", "src": source }],
            }]),
        );
        let list = List {
            id: "lane".into(),
            items: vec![heading],
            ..List::default()
        };
        assert!(validate_personal_changes(&[], &[list]).is_err());
    }

    #[test]
    fn older_unchanged_capture_does_not_block_other_writes_or_its_own_removal() {
        let team_path = cache_root().join("workspaces/old/render/service/clip.bcog");
        let old_capture = personal("older", &format!("file:{}", team_path.display()));
        let personal_source = cache_root()
            .with_file_name("Team Libraries Personal")
            .join("clip.bcog");
        let valid = personal("new", &format!("file:{}", personal_source.display()));
        let other = personal("other", "playlist:folder/Legacy");
        let before = [old_capture.clone()];

        validate_personal_changes(&before, &[valid.clone(), other, old_capture.clone()]).unwrap();
        validate_personal_changes(&before, &[valid]).unwrap();

        let mut edited = old_capture;
        edited.name = "Renamed".into();
        assert!(validate_personal_changes(&before, &[edited]).is_err());
    }
}
