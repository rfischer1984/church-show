//! Shared with me: media folders other people share with you. Sharing is set up on
//! SuiteSpot, never here. The server keeps each sharer's folders in a shared space you're
//! a member of; this keeps a read-only copy of them so they work offline, apart from your
//! own Library: the list in `Shared/shared.json`, the files in `Shared/Files/<sha>/<name>`.

use crate::librarysync::is_sha;
use crate::sync_client::{Client, Record, Spaces};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set when the shared list or its files changed (the Library fills itself again).
pub static CHANGED: AtomicBool = AtomicBool::new(false);

/// Biggest shared file downloaded (the same limit as your own synced files).
const MAX_FILE: u64 = crate::librarysync::MAX_FILE;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Folder {
    pub name: String,
    /// The files in order, by SHA-256.
    pub items: Vec<String>,
    /// Each file's name.
    pub files: BTreeMap<String, String>,
}

/// One person sharing with you: their shared space on the server.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub space: String,
    pub name: String,
    pub epoch: String,
    pub since: i64,
    /// Their shared folders, by id.
    pub folders: BTreeMap<String, Folder>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Shared {
    /// Whose copy this is (the server and your personal space); another account starts over.
    pub account: String,
    pub people: Vec<Person>,
}

/// A shared file as the Library shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub sha: String,
    pub name: String,
    pub path: PathBuf,
}

fn dir() -> PathBuf {
    churchshow::platform::app_dir().join("Shared")
}

/// Where a shared file is kept (whether it has arrived yet or not).
fn file_path(root: &Path, sha: &str, name: &str) -> PathBuf {
    let name = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.starts_with('.') && !n.is_empty()).unwrap_or_else(|| "media".into());
    root.join("Files").join(sha).join(name)
}

fn read_in(root: &Path) -> Shared {
    std::fs::read(root.join("shared.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_in(root: &Path, s: &Shared) -> Result<()> {
    std::fs::create_dir_all(root)?;
    let tmp = root.join("shared.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
    std::fs::rename(&tmp, root.join("shared.json"))?;
    Ok(())
}

/// The people sharing with you, as last synced (works offline).
pub fn read() -> Shared {
    read_in(&dir())
}

impl Person {
    /// Everything this person shares, each file once, with where it's kept here.
    pub fn files(&self) -> Vec<File> {
        files_in(&dir(), self)
    }
}

fn files_in(root: &Path, p: &Person) -> Vec<File> {
    let mut seen = std::collections::HashSet::new();
    p.folders
        .values()
        .flat_map(|f| f.items.iter().map(move |sha| (sha, f.files.get(sha).cloned().unwrap_or_else(|| "media".into()))))
        .filter(|(sha, _)| seen.insert(sha.to_string()))
        .map(|(sha, name)| File { sha: sha.clone(), path: file_path(root, sha, &name), name })
        .collect()
}

/// How many shared files haven't arrived on this computer yet.
pub fn waiting() -> usize {
    read().people.iter().flat_map(Person::files).filter(|f| !f.path.is_file()).count()
}

/// Whether `path` is a shared file (it can be added to your Library, not taken off a list).
pub fn is_shared(path: &Path) -> bool {
    path.starts_with(dir().join("Files"))
}

/// Puts one change from a sharer's space into their folders.
fn take(p: &mut Person, r: &Record) {
    if r.kind != "mediafolder" {
        return;
    }
    if r.deleted {
        p.folders.remove(&r.id);
        return;
    }
    let Some(body) = &r.body else { return };
    let items: Vec<String> = body["items"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).filter(|s| is_sha(s)).map(String::from).collect();
    let files = items.iter().map(|sha| (sha.clone(), body["files"][sha].as_str().unwrap_or("media").to_string())).collect();
    let name = body["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(&r.name).to_string();
    p.folders.insert(r.id.clone(), Folder { name, items, files });
}

/// The spaces shared with you (not your own), and who shares each.
fn sharers(spaces: &Spaces) -> Vec<(String, String)> {
    spaces
        .spaces
        .iter()
        .filter(|s| s.kind == "shared" && s.role != "owner")
        .map(|s| (s.id.clone(), s.owner.as_ref().map(|o| o.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| s.name.clone())))
        .collect()
}

/// Brings the shared folders up to date, then downloads files not here yet and deletes
/// ones no longer shared. Returns whether anything changed.
pub fn pass(client: &Client, spaces: &Spaces) -> Result<bool> {
    let root = dir();
    let personal = spaces.spaces.iter().find(|s| s.kind == "personal").map(|s| s.id.clone()).unwrap_or_default();
    let account = format!("{}|{personal}", client.server);
    let mut s = read_in(&root);
    let before = s.clone();
    if s.account != account {
        s = Shared { account, people: Vec::new() };
    }
    let now = sharers(spaces);
    // People who stopped sharing with you go.
    s.people.retain(|p| now.iter().any(|(id, _)| *id == p.space));
    let mut problem = None;
    for (space, name) in now {
        let at = match s.people.iter().position(|p| p.space == space) {
            Some(i) => i,
            None => {
                s.people.push(Person { space: space.clone(), ..Default::default() });
                s.people.len() - 1
            }
        };
        let p = &mut s.people[at];
        p.name = name;
        // A restored server starts this person over.
        if p.epoch != spaces.epoch {
            *p = Person { space: p.space.clone(), name: p.name.clone(), epoch: spaces.epoch.clone(), ..Default::default() };
        }
        loop {
            let page = match client.changes(&space, p.since) {
                Ok(page) => page,
                Err(e) => {
                    problem = problem.or(Some(anyhow::anyhow!(e.message())));
                    break;
                }
            };
            if page.epoch != spaces.epoch {
                break;
            }
            for r in &page.changes {
                take(p, r);
            }
            if !page.more || page.upto <= p.since {
                p.since = page.upto.max(p.since);
                break;
            }
            p.since = page.upto;
        }
    }
    s.people.sort_by_key(|p| p.name.to_lowercase());
    let listed = s != before;
    if listed {
        write_in(&root, &s)?;
        CHANGED.store(true, Ordering::Relaxed);
    }
    let got = fetch(&root, &s, |sha, dest| client.download(sha, dest, MAX_FILE, &|_, _| {}).map_err(|e| anyhow::anyhow!(e.message())))?;
    if got {
        CHANGED.store(true, Ordering::Relaxed);
    }
    problem.map_or(Ok(listed || got), Err)
}

/// Downloads files not here yet (with `get`) and deletes ones no longer shared.
fn fetch(root: &Path, s: &Shared, get: impl Fn(&str, &Path) -> Result<()>) -> Result<bool> {
    let want: Vec<File> = s.people.iter().flat_map(|p| files_in(root, p)).collect();
    let mut got = false;
    let mut problem = None;
    for f in &want {
        if f.path.is_file() {
            continue;
        }
        let parent = f.path.parent().context("a shared file has no folder")?;
        std::fs::create_dir_all(parent)?;
        let part = parent.join(".download");
        match get(&f.sha, &part).and_then(|()| std::fs::rename(&part, &f.path).map_err(Into::into)) {
            Ok(()) => got = true,
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                problem = problem.or(Some(e.context(format!("“{}” couldn't be downloaded", f.name))));
            }
        }
    }
    // Files nobody shares any more.
    if let Ok(rd) = std::fs::read_dir(root.join("Files")) {
        for e in rd.flatten() {
            let sha = e.file_name().to_string_lossy().into_owned();
            if !want.iter().any(|f| f.sha == sha) {
                let _ = std::fs::remove_dir_all(e.path());
                got = true;
            }
        }
    }
    problem.map_or(Ok(got), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_client::{Owner, Space};
    use serde_json::json;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn rec(id: &str, body: Option<serde_json::Value>, deleted: bool) -> Record {
        serde_json::from_value(json!({ "id": id, "space": "s1", "kind": "mediafolder", "rev": 1, "seq": 1, "deleted": deleted, "name": "Easter", "body": body, "refs": [], "modified_device": "" })).unwrap()
    }

    #[test]
    fn a_shared_folder_comes_in_changes_and_goes() {
        let mut p = Person::default();
        take(&mut p, &rec("f1", Some(json!({ "name": "Easter", "items": [A, B, "not-a-sha"], "files": { A: "sunrise.png", B: "cross.mp4" } })), false));
        assert_eq!(p.folders["f1"].items, [A, B]);
        assert_eq!(p.folders["f1"].files[B], "cross.mp4");
        take(&mut p, &rec("f1", Some(json!({ "name": "Easter 2", "items": [B], "files": { B: "cross.mp4" } })), false));
        assert_eq!(p.folders["f1"].name, "Easter 2");
        assert_eq!(p.folders["f1"].items, [B]);
        take(&mut p, &rec("f1", None, true));
        assert!(p.folders.is_empty());
    }

    #[test]
    fn only_spaces_others_share_count_and_show_the_sharers_name() {
        let space = |id: &str, kind: &str, role: &str, owner: Option<&str>| Space { id: id.into(), name: format!("Shared by {id}"), kind: kind.into(), role: role.into(), owner: owner.map(|n| Owner { id: "u".into(), name: n.into() }) };
        let spaces = Spaces { epoch: "e".into(), spaces: vec![space("me", "personal", "owner", Some("Me")), space("mine", "shared", "owner", Some("Me")), space("pat", "shared", "viewer", Some("Pat Lee")), space("old", "shared", "viewer", None)] };
        assert_eq!(sharers(&spaces), [("pat".to_string(), "Pat Lee".to_string()), ("old".to_string(), "Shared by old".to_string())]);
    }

    #[test]
    fn files_download_once_and_unshared_ones_are_deleted() {
        let root = std::env::temp_dir().join(format!("cs-shared-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut folders = BTreeMap::new();
        folders.insert("f1".to_string(), Folder { name: "Easter".into(), items: vec![A.into(), B.into()], files: [(A.to_string(), "a.png".to_string()), (B.to_string(), "b.png".to_string())].into() });
        folders.insert("f2".to_string(), Folder { name: "More".into(), items: vec![A.into()], files: [(A.to_string(), "a.png".to_string())].into() });
        let mut s = Shared { account: "x".into(), people: vec![Person { space: "s1".into(), name: "Pat".into(), folders, ..Default::default() }] };
        // A file in two folders shows once.
        assert_eq!(files_in(&root, &s.people[0]).len(), 2);
        let calls = std::cell::Cell::new(0);
        let get = |_: &str, dest: &Path| -> Result<()> {
            calls.set(calls.get() + 1);
            std::fs::write(dest, b"x")?;
            Ok(())
        };
        assert!(fetch(&root, &s, get).unwrap());
        assert_eq!(calls.get(), 2);
        assert!(file_path(&root, B, "b.png").is_file());
        // Nothing new: nothing downloads.
        assert!(!fetch(&root, &s, get).unwrap());
        assert_eq!(calls.get(), 2);
        // B is no longer shared: its file goes.
        s.people[0].folders.remove("f1");
        assert!(fetch(&root, &s, get).unwrap());
        assert!(!file_path(&root, B, "b.png").exists());
        assert!(file_path(&root, A, "a.png").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
