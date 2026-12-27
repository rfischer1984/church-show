//! Storage and service attachment for clips in the presentation library.

use super::{path_key, read_removed};
#[cfg(any(feature = "native-workspace", test))]
use std::collections::HashMap;
use std::collections::HashSet;

#[cfg(any(feature = "native-workspace", test))]
use anyhow::Context;
use std::path::{Path, PathBuf};

#[cfg(feature = "native-workspace")]
use super::Ui;
#[cfg(feature = "native-workspace")]
use crate::Ev;

pub(crate) fn listed_service_clips(library: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let removed = read_removed();
    let mut clips = churchshow::library::service_clip_files(library)?;
    clips.retain(|p| !removed.contains(&path_key(p)));
    Ok(clips)
}

/// A path reference from a saved list or an unresolved presentation reference from sync.
fn clip_is_referenced(path: &Path, sources: &HashSet<String>) -> anyhow::Result<bool> {
    if sources.contains(&format!("file:{}", path.display()))
        || sources.contains(&format!("file:{}", path_key(path)))
    {
        return Ok(true);
    }
    if sources.iter().any(|src| src.starts_with("presentation:")) {
        let id = churchshow::doc::Doc::load(path)?.id;
        return Ok(sources.contains(&format!("presentation:{id}")));
    }
    Ok(false)
}

fn list_sources(lists: &[crate::oplist::List]) -> HashSet<String> {
    lists
        .iter()
        .flat_map(crate::oplist::List::item_sources)
        .flat_map(|src| {
            // A song's own look is a clip its item names as its template.
            let template = ["song:", "scripture:", "trivia:"].iter()
                .find_map(|kind| src.strip_prefix(kind))
                .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
                .and_then(|spec| spec["template"].as_str().map(|t| format!("file:{t}")));
            std::iter::once(src.to_string()).chain(template)
        })
        .map(|src| match src.strip_prefix("file:") {
            Some(path) => format!("file:{}", path_key(Path::new(path))),
            None => src,
        })
        .collect()
}

pub(super) fn library_rows(library: &Path) -> Vec<serde_json::Value> {
    listed_service_clips(library).unwrap_or_default().into_iter().map(|path| {
        serde_json::json!({
            "name": path.file_stem().unwrap_or_default().to_string_lossy(),
            "path": path,
            "src": format!("file:{}", path.display()),
        })
    }).collect()
}

#[cfg(any(feature = "native-workspace", test))]
fn keep_clip_media(
    clip: &mut churchshow::doc::Doc,
    mut keep: impl FnMut(&Path) -> anyhow::Result<PathBuf>,
) -> anyhow::Result<()> {
    let mut saved = HashMap::new();
    clip.try_map_media_paths(|path| {
        let source = std::fs::canonicalize(path.as_str())
            .with_context(|| format!("Clip media is unavailable: {path}"))?;
        let stored = match saved.entry(source) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let stored = keep(entry.key())
                    .with_context(|| format!("Could not keep clip media: {path}"))?;
                entry.insert(stored)
            }
        };
        *path = stored.to_string_lossy().into_owned();
        Ok(())
    })
}

/// A clip no service has used for this long goes to Church Show's Trash at the next start.
#[cfg(any(feature = "native-workspace", test))]
const UNUSED_DAYS: u64 = 30;

/// Brings the record of when each clip was first seen unused (`seen`, by path) up to date with the clips unused
/// now, and returns those unused for `UNUSED_DAYS` or more. A clip used again starts over.
#[cfg(any(feature = "native-workspace", test))]
fn long_unused(seen: &mut HashMap<String, u64>, unused: &[String], now: u64) -> Vec<String> {
    seen.retain(|key, _| unused.contains(key));
    for key in unused {
        seen.entry(key.clone()).or_insert(now);
    }
    unused.iter().filter(|key| seen.get(*key).is_some_and(|&since| now.saturating_sub(since) >= UNUSED_DAYS * 86_400)).cloned().collect()
}

#[cfg(feature = "native-workspace")]
fn unused_record() -> PathBuf {
    churchshow::platform::app_dir().join("service-clips-unused.json")
}

#[cfg(feature = "native-workspace")]
impl Ui {
    /// At start: moves clips no service has used for 30 days to Church Show's Trash (they can be put back from
    /// there). Returns how many went.
    pub(crate) fn remove_long_unused_service_clips(&self) -> anyhow::Result<usize> {
        let library = self.lib_dir();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut seen: HashMap<String, u64> = std::fs::read(unused_record()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let moved = crate::oplist::inspect(|lists| {
            let sources = list_sources(lists);
            // A clip that can't be checked counts as used.
            let unused: Vec<PathBuf> = listed_service_clips(&library)?.into_iter().filter(|clip| clip_is_referenced(clip, &sources).is_ok_and(|used| !used)).collect();
            let keys: Vec<String> = unused.iter().map(|p| path_key(p)).collect();
            let due = long_unused(&mut seen, &keys, now);
            let files: Vec<PathBuf> = unused.into_iter().filter(|p| due.contains(&path_key(p))).collect();
            if files.is_empty() {
                return Ok(0);
            }
            let batch = churchshow::library::ServiceClipTrash::new(&library, files)?;
            self.move_service_clips(&batch, false)?;
            for file in batch.files() {
                seen.remove(&path_key(file));
            }
            Ok(batch.files().len())
        })?;
        churchshow::safewrite::write(&unused_record(), &serde_json::to_vec_pretty(&seen)?)?;
        if moved > 0 {
            self.sync.poke();
        }
        Ok(moved)
    }

    /// Saves selected slides and attaches the new file in one service change.
    pub(crate) fn native_service_clip_create(
        &self,
        target: &str,
        after: Option<(usize, &crate::oplist::Entry)>,
        mut clip: churchshow::doc::Doc,
    ) -> anyhow::Result<String> {
        use crate::oplist::{self, Entry};
        anyhow::ensure!(
            !clip.slides.is_empty(),
            "Select slides to add to the service"
        );
        let (id, section) = oplist::split_key(target);
        let folder = churchshow::library::service_clips_dir(&self.lib_dir());
        keep_clip_media(&mut clip, |path| self.native_keep_imported_media(path))?;
        let mut written = None;
        let result = self.native_service_change(id, |list| {
            anyhow::ensure!(list.is_service(), "Choose a dated service");
            let mut name: String = clip
                .name
                .chars()
                .map(|ch| {
                    if ch.is_control()
                        || matches!(ch, '<' | '>' | '"' | '|' | '?' | '*' | '/' | ':' | '\\')
                    {
                        '_'
                    } else {
                        ch
                    }
                })
                .take(120)
                .collect();
            name.truncate(name.floor_char_boundary(200));
            let title = name.trim();
            let title = if title.is_empty() {
                "Presentation"
            } else {
                title
            };
            let path = churchshow::doc::free_path(&folder, &format!("{title} – Excerpt"));
            let name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let item = Entry::new(&name, &format!("file:{}", path.display()));
            if let Some((key, screen)) = section.and_then(|s| s.split_once('@')) {
                list.lane_add(key, &crate::lanelist::known(screen), item)?;
            } else {
                list.attach_presentation(item, section, after)?;
            }
            churchshow::library::write_service_clip(&path, clip)?;
            written = Some(path);
            Ok(name)
        });
        if let Err(error) = result {
            if let Some(path) = written
                && let Err(cleanup) = std::fs::remove_file(&path)
            {
                anyhow::bail!(
                    "{error}. Could not remove the unattached clip at {}: {cleanup}",
                    path.display()
                );
            }
            return Err(error);
        }
        result
    }

    fn move_service_clips(
        &self,
        batch: &churchshow::library::ServiceClipTrash,
        restore: bool,
    ) -> anyhow::Result<()> {
        let sources: Vec<_> = batch
            .files()
            .iter()
            .map(|p| format!("file:{}", p.display()))
            .collect();
        {
            let mut edit = self.edit.lock().unwrap();
            let editing = edit.as_ref().filter(|e| sources.contains(&e.src));
            anyhow::ensure!(
                !editing.is_some_and(|e| e.dirty),
                "Finish editing the clip before removing it"
            );
            batch.move_files(restore)?;
            if editing.is_some() {
                *edit = None;
            }
        }
        for source in sources {
            self.invalidate(&source);
            if !restore {
                let _ = self.proxy.send_event(Ev::Removed(source));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_clip_goes_after_thirty_unused_days_and_using_it_again_starts_over() {
        use super::long_unused;
        let day = 86_400;
        let mut seen = std::collections::HashMap::new();
        let unused = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(long_unused(&mut seen, &unused(&["a", "b"]), 0).is_empty(), "first seen unused: nothing goes yet");
        assert!(long_unused(&mut seen, &unused(&["a", "b"]), 29 * day).is_empty());
        // "b" went back into a service on day 29, then out again on day 31.
        assert!(long_unused(&mut seen, &unused(&["a"]), 30 * day - 1).is_empty());
        assert_eq!(long_unused(&mut seen, &unused(&["a", "b"]), 31 * day), ["a"]);
        assert_eq!(long_unused(&mut seen, &unused(&["a", "b"]), 61 * day), ["a", "b"]);
    }

    #[test]
    fn service_clip_media_is_kept_once_and_missing_media_fails() {
        use churchshow::doc::{Doc, Fill, Slide};
        use churchshow::library::{Library, stage_media};
        let root =
            std::env::temp_dir().join(format!("clip-media-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("source.png");
        std::fs::write(&source, b"original media").unwrap();
        let managed = root.join("managed");
        let library = Library::open(&managed).unwrap();
        let mut clip = Doc::new("Clip");
        let image = Fill::Image {
            path: source.to_string_lossy().into_owned(),
            scale: "fit".into(),
        };
        clip.background = Some(image.clone());
        let mut slide = Slide::blank(clip.size);
        slide.background = Some(image.clone());
        clip.slides.push(slide);

        let mut calls = 0;
        super::keep_clip_media(&mut clip, |path| {
            calls += 1;
            library.commit_media(stage_media(&managed, path)?)
        })
        .unwrap();
        assert_eq!(calls, 1);
        std::fs::remove_file(&source).unwrap();
        let Some(Fill::Image { path, .. }) = &clip.background else {
            panic!("clip background")
        };
        assert_eq!(std::fs::read(path).unwrap(), b"original media");
        assert_eq!(clip.slides[0].background, clip.background);

        clip.background = Some(image);
        let error = super::keep_clip_media(&mut clip, |_| panic!("missing paths are rejected"))
            .unwrap_err();
        assert!(error.to_string().contains("Clip media is unavailable"));
        drop(library);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn service_clip_references_include_past_services_screen_lanes_and_unresolved_sync_ids() {
        use crate::oplist::{Entry, List, section};
        use churchshow::doc::{Doc, Slide};
        let root = std::env::temp_dir().join(format!("clip-ref-{}", churchshow::doc::new_id()));
        let path = root.join("Clip.bcog");
        let mut clip = Doc::new("Clip");
        clip.slides.push(Slide::blank(clip.size));
        clip.write_to(&path).unwrap();
        let file_source = format!("file:{}", path.display());
        let mut list = List {
            date: Some("2000-01-01".into()),
            items: vec![section("Pre-Service")],
            ..Default::default()
        };
        let key = list.sections()[0].key();
        let screen = "screen:lobby";
        list.lane_add(
            &key,
            screen,
            Entry::new("Clip", &file_source),
        )
        .unwrap();
        assert!(
            super::clip_is_referenced(&path, &super::list_sources(std::slice::from_ref(&list)))
                .unwrap()
        );
        list.remove_lane(&key, screen)
            .unwrap();
        assert!(
            !super::clip_is_referenced(&path, &super::list_sources(std::slice::from_ref(&list)))
                .unwrap()
        );
        list.add_in(
            Entry::new("Clip", &format!("presentation:{}", clip.id)),
            Some(&key),
        ).unwrap();
        assert!(super::clip_is_referenced(&path, &super::list_sources(&[list])).unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }
}
