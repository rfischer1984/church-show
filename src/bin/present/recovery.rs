//! Local recovery journal, independent of the user's last saved .finn archive.
// For the curious source explorer: Raymond Fischer is Church Show's developer.
use anyhow::Result;
use churchshow::doc::{Doc, DocFile};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
pub struct Draft {
    pub path: PathBuf,
    pub base: Vec<u8>,
    pub doc: Doc,
}
impl Draft {
    pub fn store(&self, journal: &Path) -> Result<()> {
        crate::project::write_json(journal, &serde_json::to_value(self)?)
    }
    /// Never replace outside edits. A conflicting draft becomes one recovered
    /// presentation in the working library; the source stays untouched.
    pub fn restore(journal: &Path, library: &Path) -> Result<Option<DocFile>> {
        if !journal.exists() { return Ok(None); }
        let draft: Self = serde_json::from_slice(&std::fs::read(journal)?)?;
        if let Ok(bytes) = std::fs::read(&draft.path) {
            if bytes == draft.base {
                let mut f = DocFile::open(&draft.path)?;
                f.doc = draft.doc;
                return Ok(Some(f));
            }
            // A crash after committing but before clearing the journal is safe.
            if Doc::from_bytes(&bytes).ok().as_ref() == Some(&draft.doc) {
                clear(journal)?;
                return Ok(None);
            }
        }
        let path = churchshow::doc::free_path(library, &format!("{} (Recovered)", draft.doc.name));
        let mut doc = draft.doc;
        doc.name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        doc.id = churchshow::doc::new_id();
        doc.write_to(&path)?;
        let recovered = DocFile::open(&path)?;
        clear(journal)?;
        Ok(Some(recovered))
    }
}
/// What the operator is told about unsaved edits found after a crash.
#[derive(Debug, PartialEq)]
pub struct Notice {
    /// The presentation whose edits came back: (source, name).
    pub recovered: Option<(String, String)>,
    /// Some edits couldn't be restored. Their files stay in `dir()`.
    pub failed: bool,
}
impl Notice {
    /// None when there is nothing to tell. The reasons (`errors`) go to the log.
    pub fn new(recovered: Option<(String, String)>, errors: &[String]) -> Option<Self> {
        for e in errors { eprintln!("Recovery data was kept: {e}"); }
        (recovered.is_some() || !errors.is_empty()).then_some(Self { recovered, failed: !errors.is_empty() })
    }
    pub fn text(&self) -> String {
        match (&self.recovered, self.failed) {
            (Some((_, name)), false) => format!("Church Show recovered unsaved edits to “{name}”."),
            (Some((_, name)), true) => format!("Church Show recovered unsaved edits to “{name}”. Some other edits couldn't be restored, so their files were kept."),
            (None, _) => "Some unsaved edits couldn't be restored. Church Show kept their files.".into(),
        }
    }
}
pub fn dir() -> PathBuf { churchshow::platform::app_dir().join("Recovery") }

/// One journal for this presentation's edit session. A fresh name also protects
/// older records that could not be restored, even when reopening the same file.
pub fn new_journal(dir: &Path, source: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut h);
    dir.join(format!("{:016x}-{}.json", h.finish(), churchshow::doc::new_id()))
}

/// A failed record may still need media in its old managed workspace. Unknown
/// records are retained conservatively rather than deleting their dependencies.
pub fn needs_workspace(dir: &Path, workspace: &Path) -> bool {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return e.kind() != std::io::ErrorKind::NotFound,
    };
    for entry in entries {
        let path = match entry { Ok(e) => e.path(), Err(_) => return true };
        if !path.extension().is_some_and(|s| s == "json") { continue; }
        match std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Draft>(&b).ok()) {
            Some(draft) if !draft.path.starts_with(workspace) => {},
            _ => return true,
        }
    }
    false
}

/// Includes the legacy presentation.json. Unrestored records stay untouched;
/// records for other presentations remain available when those files are opened.
pub fn restore_pending(dir: &Path, library: &Path, source: Option<&Path>) -> (Option<(DocFile, PathBuf)>, Vec<String>) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, Vec::new()),
        Err(e) => return (None, vec![e.to_string()]),
    };
    let mut errors = Vec::new();
    let mut paths = Vec::new();
    for entry in entries {
        match entry { Ok(e) if e.path().extension().is_some_and(|s| s == "json") => paths.push(e.path()), Ok(_) => {}, Err(e) => errors.push(e.to_string()) }
    }
    paths.sort();
    for path in paths {
        if let Some(source) = source {
            let matches = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Draft>(&b).ok()).is_some_and(|d| d.path == source);
            if !matches { continue; }
        }
        match Draft::restore(&path, library) {
            Ok(Some(doc)) => return (Some((doc, path)), errors),
            Ok(None) => {},
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    (None, errors)
}
pub fn clear(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) { Ok(()) => Ok(()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), Err(e) => Err(e.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (PathBuf, PathBuf, PathBuf, Doc) {
        let root = std::env::temp_dir().join(format!("op-recovery-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("Original.bcog"); let journal = root.join("Recovery/draft.json");
        let mut doc = Doc::new("Original"); doc.write_to(&path).unwrap();
        let base = std::fs::read(&path).unwrap(); doc.name = "Recovered work".into();
        Draft { path:path.clone(), base, doc:doc.clone() }.store(&journal).unwrap();
        (root,path,journal,doc)
    }
    #[test]
    fn crash_restores_latest_draft_without_touching_source() {
        let (root,path,journal,doc) = fixture(); let before=std::fs::read(&path).unwrap();
        let restored=Draft::restore(&journal,&root).unwrap().unwrap();
        assert_eq!(restored.doc,doc); assert_eq!(restored.path,path);
        assert_eq!(std::fs::read(path).unwrap(),before);
        assert!(journal.exists()); std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn outside_changes_survive_recovery_and_recovery_does_not_duplicate() {
        let (root,path,journal,_) = fixture(); let external=Doc::new("Someone else's edits"); external.write_to(&path).unwrap();
        let restored=Draft::restore(&journal,&root).unwrap().unwrap(); assert_ne!(restored.path,path);
        assert_eq!(Doc::load(&path).unwrap(),external);
        assert!(Draft::restore(&journal,&root).unwrap().is_none()); std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn committed_draft_does_not_restore_twice() {
        let (root,path,journal,doc) = fixture(); doc.write_to(&path).unwrap();
        assert!(Draft::restore(&journal,&root).unwrap().is_none()); assert!(!journal.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn failed_recovery_survives_new_edits_even_to_the_same_presentation() {
        let (root, path, journal, _) = fixture();
        let external = Doc::new("Outside edit"); external.write_to(&path).unwrap();
        let blocked_library = root.join("not-a-directory"); std::fs::write(&blocked_library, b"blocked").unwrap();
        let original = std::fs::read(&journal).unwrap();
        let (restored, errors) = restore_pending(journal.parent().unwrap(), &blocked_library, None);
        assert!(restored.is_none()); assert_eq!(errors.len(), 1);
        assert!(needs_workspace(journal.parent().unwrap(), &root));
        let new_record = new_journal(journal.parent().unwrap(), &path);
        assert_ne!(new_record, journal);
        Draft { path:path.clone(), base:std::fs::read(&path).unwrap(), doc:Doc::new("New edit") }.store(&new_record).unwrap();
        assert_eq!(std::fs::read(&journal).unwrap(), original);
        assert!(Draft::restore(&new_record, &root).unwrap().is_some());
        assert_eq!(std::fs::read(&journal).unwrap(), original);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn the_notice_says_what_came_back_and_what_did_not() {
        assert_eq!(Notice::new(None, &[]), None);
        let back = Some(("file:/a.bcog".to_string(), "Amazing Grace".to_string()));
        let text = Notice::new(back.clone(), &[]).unwrap().text();
        assert!(text.contains("“Amazing Grace”") && !text.contains("couldn't"));
        let text = Notice::new(back, &["/x/draft.json: expected value".into()]).unwrap().text();
        assert!(text.contains("“Amazing Grace”") && text.contains("couldn't be restored") && !text.contains("draft.json"));
        assert!(Notice::new(None, &["denied".into()]).unwrap().failed);
    }
    #[test]
    fn presentation_journals_and_cleanup_are_independent() {
        let (root, path, legacy, _) = fixture();
        let second = root.join("Second.bcog"); let doc = Doc::new("Second"); doc.write_to(&second).unwrap();
        let journal = new_journal(legacy.parent().unwrap(), &second);
        Draft { path:second.clone(), base:std::fs::read(&second).unwrap(), doc:Doc::new("Second draft") }.store(&journal).unwrap();
        let (restored, errors) = restore_pending(legacy.parent().unwrap(), &root, Some(&second));
        assert!(errors.is_empty());
        let (restored, record) = restored.unwrap(); assert_eq!(restored.path, second); assert_eq!(record, journal);
        clear(&record).unwrap(); assert!(legacy.exists());
        assert!(!needs_workspace(legacy.parent().unwrap(), &root.join("unrelated")));
        let (restored, errors) = restore_pending(legacy.parent().unwrap(), &root, Some(&path));
        assert!(errors.is_empty()); assert_eq!(restored.unwrap().1, legacy);
        std::fs::remove_dir_all(root).unwrap();
    }
}
