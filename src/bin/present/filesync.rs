//! Library sync for files kept in lists: the Media and Audio panels' folders, and
//! imported Bibles. Every computer ends up with the same folders, files and Bibles.
//!
//! On the server a media folder is `{ name, items: [sha256…], files: {sha256: file name} }`.
//! A folder's list goes in as soon as it arrives; its files download at the end of the
//! pass (`after`), each tile showing its progress meanwhile. Files over the server's
//! limit stay on the computer that has them.

use crate::librarysync::{conflict_name, hash, is_sha, Item, Kind, Presentations, MAX_BODY, MAX_FILE};
use crate::sync_client::Client;
use crate::ui::{Bins, MediaFolder};
use anyhow::Result;
use churchshow::library::Library;
use churchshow::media::file_name;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The Audio panel's list, synced like a folder.
const AUDIO: &str = "audio";

/// Where the library puts a downloaded file (what `Library::file_download` makes).
fn library_path(lib: &Library, sha: &str, name: &str) -> PathBuf {
    let name = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).unwrap_or_else(|| "media".into());
    lib.media_dir().join(&sha[..2]).join(sha).join(name)
}

/// Each synced list: (id, name, files).
fn lists(b: &Bins) -> Vec<(String, String, Vec<PathBuf>)> {
    let mut v: Vec<_> = b.folders.iter().map(|f| (f.id.clone(), f.name.clone(), f.items.clone())).collect();
    v.push((AUDIO.into(), "Audio".into(), b.audio.clone()));
    v
}

fn too_big(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > MAX_FILE)
}

// ------------------------------------------------------------------ media folders

pub struct MediaFolders {
    pres: Presentations,
}

impl MediaFolders {
    pub fn new(pres: Presentations) -> Self {
        MediaFolders { pres }
    }

    /// A list as it goes to the server. A file that's gone keeps its place by its known
    /// hash (it downloads again); hashes learned here are added to `learned`.
    fn item(&self, name: &str, files: &[PathBuf], known: &BTreeMap<String, String>, learned: &mut BTreeMap<String, String>) -> Item {
        let (mut items, mut names, mut here) = (Vec::new(), serde_json::Map::new(), BTreeMap::new());
        for p in files {
            let key = p.display().to_string();
            let sha = if p.is_file() {
                // None: too big to send (noted as left out).
                let Some(sha) = self.pres.sha(p) else { continue };
                here.insert(sha.clone(), p.clone());
                sha
            } else {
                let Some(sha) = known.get(&key) else { continue };
                sha.clone()
            };
            if known.get(&key) != Some(&sha) {
                learned.insert(key, sha.clone());
            }
            names.insert(sha.clone(), file_name(p).into());
            items.push(Value::String(sha));
        }
        let fingerprint = hash(&json!({ "name": name, "items": items }));
        Item { name: name.into(), hash: fingerprint, body: json!({ "name": name, "items": items, "files": names }), files: here }
    }

    /// Points a list entry at another copy of the same file.
    fn repoint(from: &Path, to: &Path, sha: &str) -> Result<()> {
        let (from, to, sha) = (from.to_path_buf(), to.to_path_buf(), sha.to_string());
        crate::ui::bins_update_quiet(move |b| {
            for p in b.audio.iter_mut().chain(b.folders.iter_mut().flat_map(|f| f.items.iter_mut())) {
                if *p == from {
                    *p = to.clone();
                }
            }
            b.known.insert(to.display().to_string(), sha);
            Ok(())
        })
    }
}

impl Kind for MediaFolders {
    fn name(&self) -> &'static str {
        "mediafolder"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        let bins = crate::ui::bins_snapshot();
        let mut learned = BTreeMap::new();
        let out = lists(&bins).into_iter().map(|(id, name, files)| (id, self.item(&name, &files, &bins.known, &mut learned))).collect();
        if !learned.is_empty() {
            crate::ui::bins_update_quiet(|b| {
                b.known.extend(learned);
                Ok(())
            })?;
        }
        Ok(out)
    }

    fn hash(&self, body: &Value) -> String {
        hash(&json!({ "name": body["name"], "items": body["items"] }))
    }

    fn apply(&self, lib: &Library, _client: &Client, id: &str, body: &Value) -> Result<Item> {
        let name = body["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("Media").to_string();
        let now = crate::ui::bins_snapshot();
        let here: Vec<PathBuf> = lists(&now).into_iter().find(|l| l.0 == id).map(|l| l.2).unwrap_or_default();
        let (mut files, mut learned) = (Vec::new(), BTreeMap::new());
        for sha in body["items"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            anyhow::ensure!(is_sha(sha), "the server sent a damaged media list");
            let fname = body["files"][sha].as_str().unwrap_or("media");
            // This list's own copy, else any copy here, else where it will download to.
            let mine = here.iter().find(|p| now.known.get(&p.display().to_string()).map(String::as_str) == Some(sha)).cloned();
            let p = match mine {
                Some(p) => p,
                None => self.pres.have(lib, sha)?.unwrap_or_else(|| library_path(lib, sha, fname)),
            };
            if !p.is_file() {
                self.pres.wait_for(sha, fname);
            }
            learned.insert(p.display().to_string(), sha.to_string());
            files.push(p);
        }
        // Files too big to sync stay in this computer's list.
        for p in &here {
            if too_big(p) && !files.contains(p) {
                files.push(p.clone());
            }
        }
        let (id, n, mut f) = (id.to_string(), name.clone(), files.clone());
        let known = crate::ui::bins_update_quiet(move |b| {
            // Files imported here while this pass ran (not known to sync yet) stay.
            let current: Vec<PathBuf> = lists(b).into_iter().find(|l| l.0 == id).map(|l| l.2).unwrap_or_default();
            for p in current {
                if !f.contains(&p) && !b.known.contains_key(&p.display().to_string()) && !here.contains(&p) {
                    f.push(p);
                }
            }
            b.known.extend(learned);
            if id == AUDIO {
                b.audio = f;
            } else {
                match b.folders.iter_mut().find(|x| x.id == id) {
                    Some(x) => {
                        x.name = n;
                        x.items = f;
                    }
                    None => b.folders.push(MediaFolder { id, name: n, items: f }),
                }
            }
            Ok(b.known.clone())
        })?;
        self.pres.tell();
        Ok(self.item(&name, &files, &known, &mut BTreeMap::new()))
    }

    fn remove(&self, _lib: &Library, id: &str) -> Result<()> {
        crate::ui::bins_update_quiet(|b| {
            match id {
                AUDIO => b.audio.clear(),
                // The Media folder is always there; it just empties.
                "media" => b.folders.iter_mut().filter(|f| f.id == "media").for_each(|f| f.items.clear()),
                _ => b.folders.retain(|f| f.id != id),
            }
            Ok(())
        })
    }

    /// Both computers changed a folder: it keeps the files of both.
    fn merge(&self, here: &Value, theirs: &Value) -> Option<Value> {
        // Anything but the usual shape: no merge (the server's version wins).
        if !theirs.is_object() || !theirs["files"].is_object() || !here["files"].is_object() {
            return None;
        }
        let mut out = theirs.clone();
        let mut items: Vec<Value> = theirs["items"].as_array().cloned().unwrap_or_default();
        for x in here["items"].as_array().into_iter().flatten() {
            if !items.contains(x) {
                items.push(x.clone());
                if let Some(sha) = x.as_str() {
                    out["files"][sha] = here["files"][sha].clone();
                }
            }
        }
        out["items"] = items.into();
        Some(out)
    }

    fn copy(&self, body: &Value, _id: &str, device: &str) -> Value {
        let mut b = body.clone();
        b["name"] = conflict_name(b["name"].as_str().unwrap_or("Media"), device).into();
        b
    }

    /// Downloads files that are in a list but not on this computer yet.
    fn after(&self, lib: &Library, client: &Client) -> Result<bool> {
        let bins = crate::ui::bins_snapshot();
        let mut want: Vec<(String, String, PathBuf)> = Vec::new();
        for p in lists(&bins).into_iter().flat_map(|l| l.2) {
            if p.is_file() {
                continue;
            }
            if let Some(sha) = bins.known.get(&p.display().to_string()).filter(|s| is_sha(s))
                && !want.iter().any(|w| w.0 == *sha)
            {
                want.push((sha.clone(), file_name(&p), p));
            }
        }
        for (sha, name, _) in &want {
            self.pres.wait_for(sha, name);
        }
        self.pres.tell();
        let (mut got, mut problem) = (false, None);
        for (sha, name, path) in want {
            let r = (|| -> Result<()> {
                let put = match self.pres.have(lib, &sha)? {
                    Some(p) => p,
                    None => {
                        let tmp = self.pres.download(lib, client, &sha, &name, MAX_FILE)?;
                        lib.file_download(tmp, &sha, &name)?
                    }
                };
                if put != path {
                    Self::repoint(&path, &put, &sha)?;
                }
                Ok(())
            })();
            match r {
                Ok(()) => got = true,
                Err(e) => {
                    self.pres.not_waiting(&sha);
                    problem = problem.or(Some(e));
                }
            }
        }
        self.pres.tell();
        problem.map_or(Ok(got), Err)
    }
}

// ------------------------------------------------------------------ Bibles

/// Imported Bibles (the built-in KJV is already on every computer). An item is one
/// stored Bible file, `{ file: sha256, name }`, by its file name (the abbreviation).
pub struct Bibles {
    pres: Presentations,
}

impl Bibles {
    pub fn new(pres: Presentations) -> Self {
        Bibles { pres }
    }
}

fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Each imported Bible's id and file.
fn bible_files() -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(churchshow::bible::store_dir()) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let id = file_name(&p).strip_suffix(".json.gz")?.to_string();
            safe_id(&id).then_some((id, p))
        })
        .collect()
}

impl Kind for Bibles {
    fn name(&self) -> &'static str {
        "bible"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        let mut out = BTreeMap::new();
        for (id, p) in bible_files() {
            let Some(sha) = self.pres.sha(&p) else { continue };
            let body = json!({ "file": sha, "name": id.to_uppercase() });
            out.insert(id.clone(), Item { name: id.to_uppercase(), hash: hash(&body), body, files: BTreeMap::from([(sha, p)]) });
        }
        Ok(out)
    }

    fn apply(&self, lib: &Library, client: &Client, id: &str, body: &Value) -> Result<Item> {
        let sha = body["file"].as_str().unwrap_or_default();
        anyhow::ensure!(safe_id(id) && is_sha(sha), "the server sent a damaged Bible");
        let dir = churchshow::bible::store_dir();
        let path = dir.join(format!("{id}.json.gz"));
        if self.pres.sha(&path).as_deref() != Some(sha) {
            let label = format!("{} Bible", id.to_uppercase());
            let tmp = self.pres.download(lib, client, sha, &label, MAX_BODY)?;
            let ok = std::fs::read(&tmp).map_err(anyhow::Error::from).and_then(|g| churchshow::bible::decode_stored(&g));
            if let Err(e) = ok {
                let _ = std::fs::remove_file(&tmp);
                anyhow::bail!("the {label} from your other computer couldn't be read ({e})");
            }
            std::fs::create_dir_all(&dir)?;
            if std::fs::rename(&tmp, &path).is_err() {
                std::fs::copy(&tmp, &path)?;
                let _ = std::fs::remove_file(&tmp);
            }
        }
        let body = json!({ "file": sha, "name": id.to_uppercase() });
        Ok(Item { name: id.to_uppercase(), hash: hash(&body), body, files: BTreeMap::from([(sha.to_string(), path)]) })
    }

    fn remove(&self, _lib: &Library, id: &str) -> Result<()> {
        anyhow::ensure!(safe_id(id), "the server sent a damaged Bible");
        let p = churchshow::bible::store_dir().join(format!("{id}.json.gz"));
        if p.exists() {
            std::fs::remove_file(p)?;
        }
        Ok(())
    }

    /// The same Bible changed on two computers: the server's copy wins.
    fn keep_copies(&self) -> bool {
        false
    }

    fn copy(&self, body: &Value, _id: &str, _device: &str) -> Value {
        body.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    #[test]
    fn only_real_hashes_name_files() {
        assert!(is_sha(A));
        assert!(!is_sha("../../etc/passwd"));
        assert!(!is_sha(&A[..63]));
        assert!(!safe_id("../kjv") && !safe_id("") && safe_id("nkjv-2"));
    }

    #[test]
    fn a_folder_changed_on_both_computers_keeps_both_sets_of_files() {
        let mf = MediaFolders::new(Presentations::default());
        let here = json!({ "name": "Media", "items": [A, B], "files": { A: "a.png", B: "b.png" } });
        let theirs = json!({ "name": "Backgrounds", "items": [C, A], "files": { C: "c.mp4", A: "a.png" } });
        let m = mf.merge(&here, &theirs).unwrap();
        assert_eq!(m["name"], "Backgrounds");
        assert_eq!(m["items"], json!([C, A, B]));
        assert_eq!(m["files"][B], "b.png");
    }
}
