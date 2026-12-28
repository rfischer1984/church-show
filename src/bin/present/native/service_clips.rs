//! Selected slides become independent presentations in a service and the library.

use super::{State, Workspace, fail, fill_library, menus, places};
use crate::oplist::{self, Entry, List};
use churchshow::doc::{Doc, is_native_path};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use menus::Ui;

/// What Edit does with a service item (docs/screen-lanes.md, "Selecting, editing and clearing in services").
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum EditKind {
    /// A presentation, Bible passage, picture or video: in a service, Edit works on the service's own copy.
    Clip,
    /// Songs, trivia and the rest keep their own editors (or have nothing to edit).
    Own,
}

impl EditKind {
    pub(super) fn of(src: &str) -> EditKind {
        let presentation = src.strip_prefix("file:").is_some_and(|p| p.to_ascii_lowercase().ends_with(".bcog"));
        if presentation || src.starts_with("media:") || src.starts_with("scripture:") { EditKind::Clip } else { EditKind::Own }
    }
}

/// Whether Edit in list `id` works on service clips: in a service (not a playlist). In a team's
/// service that you can edit, the copy goes to the team with the service.
pub(super) fn edits_clips(id: &str) -> bool {
    oplist::find(id).is_some_and(|l| l.is_service())
        && (crate::teams::team_of(id).is_none() || crate::teams::can_edit_service(id))
}

/// Whether the slides (or look) at `path` can be changed in place: a service's own copy, not a team's, and used once.
/// Services copied before 0.89, or started from last service, can share a copy: it's copied again before a change.
pub(super) fn is_own(ui: &Ui, path: &str) -> bool {
    ui.native_is_service_clip(Path::new(path)) && !crate::teams::is_cache_path(Path::new(path)) && uses(oplist::read(), path) <= 1
}

/// Whether Edit can work on the slides (or look) at `path` as they are: this service's own copy, used once. A team
/// service keeps its own copy of every presentation in the team cache, so Edit doesn't need to make another.
pub(super) fn edits_as_is(ui: &Ui, path: &str) -> bool {
    is_own(ui, path) || (crate::teams::edits_alone(Path::new(path)) && uses(oplist::read(), path) <= 1)
}

/// A clip just made for a team's service: the team keeps its own copy (`stored`), so the first one isn't needed.
pub(super) fn drop_spare(made: &str, stored: &str) {
    let path = |src: &str| std::path::PathBuf::from(src.strip_prefix("file:").unwrap_or(src));
    let (made, stored) = (path(made), path(stored));
    if made != stored && crate::teams::is_cache_path(&stored) && !crate::teams::is_cache_path(&made)
        && let Err(e) = std::fs::remove_file(&made) {
            eprintln!("Service clip cleanup: {e}");
        }
}

/// How many items in `lists` (lanes too) show the slides at `path`, or have them as their look.
fn uses(lists: Vec<List>, path: &str) -> usize {
    let mut n = 0;
    for mut list in lists {
        let _ = list.for_each_entry(|e| {
            let look = match e.src.strip_prefix("song:") {
                Some(json) => serde_json::from_str::<crate::deck::SongSpec>(json).ok().and_then(|s| s.template),
                None => e.template().map(str::to_string),
            };
            n += usize::from(e.src.strip_prefix("file:") == Some(path)) + usize::from(look.as_deref() == Some(path));
            Ok(())
        });
    }
    n
}

/// The service clip Edit opens for item `src` (named `name`): the item itself when it is one
/// already, else a new copy. Returns its source and whether the copy is new.
pub(super) fn clip_for(ui: &Ui, src: &str, name: &str) -> anyhow::Result<(String, bool)> {
    // A team's copy (in the team cache) isn't changed in place: it's copied again, and the new copy
    // goes to the team.
    if let Some(path) = src.strip_prefix("file:").filter(|p| is_own(ui, p)) {
        return Ok((format!("file:{path}"), false));
    }
    let path = ui.native_service_clip_of(src, name)?;
    Ok((format!("file:{}", path.display()), true))
}

pub(super) fn is_presentation(src: &str) -> bool {
    src.strip_prefix("file:").is_some_and(|path| is_native_path(Path::new(path)))
}

pub(super) fn slides_doc(path: &Path, cues: &[String]) -> anyhow::Result<Doc> {
    let mut doc = Doc::load(path)?;
    doc.slides.retain(|slide| cues.contains(&slide.id));
    finish_selection(doc, cues.len(), path)
}

pub(super) fn selected_slides(ui: &Ui, src: &str, indices: &[usize]) -> anyhow::Result<Doc> {
    let path = src
        .strip_prefix("file:")
        .filter(|_| is_presentation(src))
        .map(Path::new)
        .ok_or_else(|| anyhow::anyhow!("Select slides from a presentation"))?;
    if is_native_path(path) {
        let (_, _, deck) = ui.native_deck(src)?;
        let cues: Vec<_> = indices
            .iter()
            .filter_map(|&i| deck.get(i))
            .map(|slide| slide.uuid.clone())
            .collect();
        anyhow::ensure!(
            cues.len() == indices.len(),
            "The selected slides changed. Select them again"
        );
        return slides_doc(path, &cues);
    }
    let mut doc = crate::deck::doc_from_path(path)?;
    doc.slides = doc
        .slides
        .into_iter()
        .enumerate()
        .filter_map(|(index, slide)| indices.contains(&index).then_some(slide))
        .collect();
    finish_selection(doc, indices.len(), path)
}

fn finish_selection(mut doc: Doc, expected: usize, source: &Path) -> anyhow::Result<Doc> {
    anyhow::ensure!(
        !doc.slides.is_empty() && doc.slides.len() == expected,
        "The selected slides changed. Select them again"
    );
    doc.groups.retain(|group| {
        doc.slides
            .iter()
            .any(|slide| slide.group.as_ref() == Some(&group.id))
    });
    if let Some(folder) = source.parent() {
        doc.try_map_media_paths(|path| {
            if !path.is_empty() && Path::new(path.as_str()).is_relative() {
                let relative_to_source = folder.join(path.as_str());
                if relative_to_source.is_file() {
                    *path = relative_to_source.to_string_lossy().into_owned();
                }
            }
            Ok(())
        })?;
    }
    Ok(doc)
}

pub(super) fn add_selection(
    ui: &Ui,
    ws: &Workspace,
    state: &Rc<RefCell<State>>,
    src: &str,
    indices: &[usize],
    target: &str,
) {
    match selected_slides(ui, src, indices) {
        Ok(doc) => add(ui, ws, state, target, None, doc),
        Err(error) => fail(ws, error.to_string()),
    }
}

/// Adds slides to the service at `target`, with one Undo. Asks which section when it has to (never when they go
/// right after an item).
fn add(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, target: &str, after: Option<(usize, &Entry)>, doc: Doc) {
    let (ui, state) = (ui.clone(), state.clone());
    let after = after.map(|(at, e)| (at, e.clone()));
    let placed = after.is_some();
    let put = move |ws: &Workspace, target: &str| {
        let list = format!("op:{}", oplist::split_key(target).0);
        let label = format!("Added {} to “{}”", super::panels::slides(doc.slides.len()), super::playlists::pl_label(target));
        super::services::recorded(&ui, ws, &state, &list, &label, || {
            ui.native_service_clip_create(target, after.as_ref().map(|(at, e)| (*at, e)), doc.clone())?;
            fill_library(&ui, ws, &state);
            Ok(())
        });
    };
    let target = target.trim_start_matches("op:");
    if placed { put(ws, target) } else { places::settle(ws, target, put) }
}

pub(super) fn paste(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, doc: Doc) -> bool {
    let Some(target) = super::services::target(state) else {
        return false;
    };
    let (id, section) = oplist::split_key(&target);
    let Some(list) = oplist::find(id).filter(List::is_service) else {
        return false;
    };
    let selected = {
        let st = state.borrow();
        st.slide_lead
            .or_else(|| st.slide_picks.last().copied())
            .or(st.last_slide)
    };
    let after = selected
        .filter(|_| !ws.get_lane_open())
        .and_then(|i| selected_item(ui, &list, i, section));
    add(ui, ws, state, &target, after, doc);
    true
}

fn selected_item<'a>(
    ui: &Ui,
    list: &'a List,
    slide: usize,
    section: Option<&str>,
) -> Option<(usize, &'a Entry)> {
    let (_, _, deck) = ui.native_deck(&format!("op:{}", list.id)).ok()?;
    item_at_slide(list, &deck, slide, section)
}

fn item_at_slide<'a>(
    list: &'a List,
    deck: &[crate::deck::Slide],
    slide: usize,
    section: Option<&str>,
) -> Option<(usize, &'a Entry)> {
    let slide = deck.get(slide)?;
    // Deck indexes skip unreadable items. Match each occurrence of the source in order.
    let mut previous = None;
    let occurrence = deck
        .iter()
        .filter(|candidate| candidate.source == slide.source && candidate.item < slide.item)
        .filter(|candidate| previous.replace(candidate.item) != Some(candidate.item))
        .count();
    let (at, entry) = list
        .items
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.src == slide.source && !entry.is_section())
        .nth(occurrence)?;
    if let Some(key) = section
        && !list.section(key)?.items.contains(&at)
    {
        return None;
    }
    Some((at, entry))
}

/// "Add to Service" for slides of a presentation (a playlist can't hold loose slides).
pub(super) fn add_menu(ui: &Ui, state: &Rc<RefCell<State>>, src: &str, indices: Vec<usize>) -> (String, Option<menus::Then>) {
    let (ui, state1, src) = (ui.clone(), state.clone(), src.to_string());
    places::add_menu(state, "Add to Service", false, Rc::new(move |ws, target| add_selection(&ui, ws, &state1, &src, &indices, target)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_copy_two_services_share_is_counted_in_items_looks_and_lanes() {
        use super::{Entry, List};
        let song = |t: &str| format!("song:{}", serde_json::json!({ "song": { "id": "s", "title": "S", "lyrics": "a" }, "template": t }));
        let mut look = Entry::new("Verse", "scripture:{}");
        look.set_template(Some("/c/a.bcog"));
        let list = |items: Vec<Entry>| List { items, ..Default::default() };
        let one = list(vec![Entry::new("A", "file:/c/a.bcog"), Entry::new("B", "file:/c/b.bcog")]);
        assert_eq!(super::uses(vec![one.clone()], "/c/a.bcog"), 1);
        assert_eq!(super::uses(vec![one.clone(), one.clone()], "/c/a.bcog"), 2, "last week and this week");
        assert_eq!(super::uses(vec![one.clone(), list(vec![look])], "/c/a.bcog"), 2, "a look");
        assert_eq!(super::uses(vec![one, list(vec![Entry::new("S", &song("/c/b.bcog"))])], "/c/b.bcog"), 2, "a song's look");
        assert_eq!(super::uses(Vec::new(), "/c/a.bcog"), 0);
    }

    use super::*;
    use churchshow::doc::{Group, Slide};
    use churchshow::library::{
        ServiceClipTrash, service_clip_files, service_clips_dir, write_service_clip,
    };

    #[test]
    fn selected_slides_persist_as_an_independent_clip_and_trash_is_reversible() {
        let root =
            std::env::temp_dir().join(format!("service-clips-{}", churchshow::doc::new_id()));
        let folder = service_clips_dir(&root);
        let source = root.join("Sunday Deck.bcog");
        let mut doc = Doc::new("Sunday Deck");
        doc.groups.push(Group {
            id: "group".into(),
            name: "Message".into(),
            color: None,
        });
        for label in ["First", "Second", "Third"] {
            let mut slide = Slide::blank(doc.size);
            slide.label = label.into();
            slide.notes = format!("Notes for {label}");
            slide.group = Some("group".into());
            doc.slides.push(slide);
        }
        doc.write_to(&source).unwrap();
        let cues = vec![doc.slides[2].id.clone(), doc.slides[0].id.clone()];
        let selected = slides_doc(&source, &cues).unwrap();
        let path = folder.join("Sunday Deck – Excerpt.bcog");
        write_service_clip(&path, selected.clone()).unwrap();
        let reopened = Doc::load(&path).unwrap();
        assert_ne!(reopened.id, doc.id);
        assert_eq!(reopened.name, "Sunday Deck – Excerpt");
        assert_eq!(
            reopened
                .slides
                .iter()
                .map(|slide| slide.label.as_str())
                .collect::<Vec<_>>(),
            ["First", "Third"]
        );
        assert_eq!(reopened.slides[1].notes, "Notes for Third");
        assert!(churchshow::library::is_service_clip(&reopened));
        assert_eq!(
            reopened.group(&reopened.slides[0].group),
            doc.groups.first()
        );
        assert!(write_service_clip(&path, selected).is_err());

        doc.slides[0].notes = "Edited source".into();
        doc.write_to(&source).unwrap();
        assert_eq!(Doc::load(&path).unwrap(), reopened);
        assert_eq!(service_clip_files(&root).unwrap(), [path.clone()]);

        let batch = ServiceClipTrash::new(&root, vec![path.clone()]).unwrap();
        batch.move_files(false).unwrap();
        assert!(service_clip_files(&root).unwrap().is_empty());
        // Undo must never overwrite a file that now occupies the old path.
        doc.write_to(&path).unwrap();
        assert!(batch.move_files(true).is_err());
        assert_eq!(Doc::load(&path).unwrap(), doc);
        std::fs::remove_file(&path).unwrap();

        batch.move_files(true).unwrap();
        assert_eq!(Doc::load(&path).unwrap(), reopened);
        batch.move_files(false).unwrap();
        assert!(service_clip_files(&root).unwrap().is_empty());
        assert!(source.is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn upgraded_root_clips_stay_at_their_paths_and_share_the_trash_workflow() {
        let root =
            std::env::temp_dir().join(format!("old-client-clips-{}", churchshow::doc::new_id()));
        let old_path = root.join("Excerpt.bcog");
        let newer_path = service_clips_dir(&root).join("Excerpt.bcog");
        let regular = root.join("Regular.bcog");
        let mut doc = Doc::new("Excerpt");
        doc.slides.push(Slide::blank(doc.size));
        doc.write_to(&regular).unwrap();
        write_service_clip(&newer_path, doc.clone()).unwrap();
        churchshow::library::mark_service_clip(&mut doc);
        doc.write_to(&old_path).unwrap();

        let visible = service_clip_files(&root).unwrap();
        assert_eq!(visible.len(), 2);
        assert!(visible.contains(&old_path) && visible.contains(&newer_path));
        assert!(old_path.is_file());
        assert!(ServiceClipTrash::new(&root, vec![regular.clone()]).is_err());
        let batch = ServiceClipTrash::new(&root, visible).unwrap();
        batch.move_files(false).unwrap();
        assert!(service_clip_files(&root).unwrap().is_empty());
        assert!(regular.is_file());
        batch.move_files(true).unwrap();
        assert_eq!(Doc::load(&old_path).unwrap(), doc);
        assert!(newer_path.is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn attach_a_clip_to_a_service_or_to_a_specific_section() {
        let mut list = List {
            date: Some("2099-12-01".into()),
            items: vec![
                oplist::section("Message"),
                oplist::section_of_kind("Post-Service", oplist::SectionKind::Loop),
            ],
            ..Default::default()
        };
        let post = list.sections()[1].key();
        let item = Entry::new("Excerpt", "file:clip.bcog");
        list.attach_presentation(item.clone(), None, None).unwrap();
        assert_eq!(list.items[1], item);
        list.attach_presentation(item.clone(), Some(&post), None)
            .unwrap();
        assert_eq!(list.items[3], item);
        let mut playlist = List::default();
        assert!(playlist.attach_presentation(item, None, None).is_err());
        assert!(playlist.items.is_empty());
    }

    #[test]
    fn paste_inserts_after_the_selected_item_not_after_the_section() {
        let a = Entry::new("First copy", "file:repeat.bcog");
        let b = Entry::new("Second copy", "file:repeat.bcog");
        let c = Entry::new("Last item", "file:last.bcog");
        let mut list = List {
            date: Some("2099-12-01".into()),
            items: vec![
                oplist::section("First"),
                a.clone(),
                Entry::new("Missing", "file:missing.bcog"),
                oplist::section("Second"),
                b.clone(),
                c.clone(),
            ],
            ..Default::default()
        };
        let key = list.sections()[1].key();
        let mut doc = Doc::new("Repeat");
        doc.slides
            .extend([Slide::blank(doc.size), Slide::blank(doc.size)]);
        let (_, _, mut deck) = crate::deck::from_doc(&doc);
        let second = deck
            .iter()
            .cloned()
            .map(|mut slide| {
                slide.source = b.src.clone();
                slide.item = 1;
                slide
            })
            .collect::<Vec<_>>();
        for slide in &mut deck {
            slide.source = a.src.clone();
        }
        deck.extend(second);
        let (after, expected) = item_at_slide(&list, &deck, 3, Some(&key)).unwrap();
        assert_eq!(after, 4);
        assert_eq!(expected, &b);
        let expected = expected.clone();
        let clip = Entry::new("Excerpt", "file:clip.bcog");
        assert!(
            list.attach_presentation(clip.clone(), Some("removed"), None)
                .is_err()
        );
        assert!(
            list.attach_presentation(clip.clone(), Some(&key), Some((after, &a)))
                .is_err()
        );
        list.attach_presentation(clip.clone(), Some(&key), Some((after, &expected)))
            .unwrap();
        assert_eq!(&list.items[4..], &[b, clip, c]);
    }
}
