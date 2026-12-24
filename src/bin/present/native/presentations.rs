//! Presentations that work like services: sections, lanes and loops of their own, with no day on the calendar.
//!
//! A presentation shows its plain slides until its sections are used. The first change (a section, a loop, a
//! lane) makes a list for it (`List::for_presentation`), and from then on opening the presentation opens that
//! list. The list holds the presentation file itself, so changing those slides changes the presentation.

use super::menus::{self, Ui};
use super::{services, Entry, State, Workspace};
use crate::oplist::{self, List};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A section row of a presentation that has no list yet: "pres:file:<path>".
const NEW_ROW: &str = "pres:";

thread_local! {
    /// Each presentation's list (its source) and the presentation it belongs to.
    static ROWS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

fn path_of(src: &str) -> Option<&Path> {
    src.strip_prefix("file:").map(Path::new).filter(|p| churchshow::doc::is_native_path(p))
}

fn name_of(src: &str) -> String {
    path_of(src).and_then(Path::file_stem).map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The row a source has in the sidebar: a presentation's list is shown by the presentation.
pub(super) fn row_of(src: &str) -> String {
    ROWS.with(|r| r.borrow().get(src).cloned()).unwrap_or_else(|| src.to_string())
}

/// The sidebar row of what's shown in the middle.
pub(super) fn shown(state: &Rc<RefCell<State>>) -> Option<String> {
    state.borrow().current.as_deref().map(row_of)
}

/// A presentation's list, when it says more than "all of the slides".
pub(super) fn sectioned(ui: &Ui, src: &str) -> Option<String> {
    let list = ui.native_presentation_list(path_of(src)?).filter(|l| !l.is_whole_presentation())?;
    let id = format!("op:{}", list.id);
    ROWS.with(|r| r.borrow_mut().insert(id.clone(), src.to_string()));
    Some(id)
}

/// The list of the presentation `src`, made now if it has none.
pub(super) fn list_for(ui: &Ui, src: &str) -> anyhow::Result<String> {
    let path = path_of(src).ok_or_else(|| anyhow::anyhow!("Sections work in Church Show presentations. Import this one first."))?;
    let id = format!("op:{}", ui.native_presentation_sections(path, &name_of(src))?);
    ROWS.with(|r| r.borrow_mut().insert(id.clone(), src.to_string()));
    services::set_open(&id, true);
    Ok(id)
}

/// The section a presentation's row stands for: "pres:file:…" becomes "op:id#section".
pub(super) fn section_of_row(ui: &Ui, row: &str) -> anyhow::Result<String> {
    let Some(src) = row.strip_prefix(NEW_ROW) else { return Ok(row.to_string()) };
    let id = list_for(ui, src)?;
    let list = oplist::find(&id[3..]).ok_or_else(|| anyhow::anyhow!("That presentation isn't there any more."))?;
    let key = list.sections().first().map(|s| s.key()).unwrap_or_default();
    Ok(format!("{id}#{key}"))
}

/// What dragging a presentation's row, or one of its section rows, takes along: the presentation file while the
/// list is still just its slides, else the list (or that section of it).
pub(super) fn in_hand(ui: &Ui, row: &str) -> (&'static str, String) {
    if let Some(src) = row.strip_prefix(NEW_ROW) {
        return ("show", src.to_string());
    }
    let (id, section) = services::split(row);
    if section.is_some() && oplist::find(id.trim_start_matches("op:")).is_some_and(|l| l.is_whole_presentation()) {
        return ("show", row_of(id));
    }
    match (section, sectioned(ui, row)) {
        (Some(_), _) => ("list", row.to_string()),
        (None, Some(list)) => ("list", list),
        (None, None) => ("show", row.to_string()),
    }
}

/// The lists of the presentations in the sidebar, in their order.
pub(super) fn lists_of(ui: &Ui, srcs: &[&str]) -> Vec<Option<List>> {
    let paths: Vec<PathBuf> = srcs.iter().map(|s| path_of(s).map(Path::to_path_buf).unwrap_or_default()).collect();
    let lists = ui.native_presentation_lists(&paths);
    ROWS.with(|r| *r.borrow_mut() = lists.iter().zip(srcs).filter_map(|(l, s)| Some((format!("op:{}", l.as_ref()?.id), s.to_string()))).collect());
    lists
}

/// Whether a presentation's row shows its sections. Plain slides show theirs only while they're in the middle.
pub(super) fn is_open(src: &str, list: Option<&List>, shown: Option<&str>) -> bool {
    match list.filter(|l| !l.is_whole_presentation()) {
        Some(l) => services::is_open(&format!("op:{}", l.id), false),
        None => shown == Some(src) && services::is_open(src, true),
    }
}

/// The rows under an open presentation: its sections, then Add section….
pub(super) fn section_rows(src: &str, list: Option<&List>, row: impl Fn(&str, &str, i32) -> Entry) -> Vec<Entry> {
    let own = |e: Entry| Entry { own: e.kind == 15, ..e };
    if let Some(l) = list {
        let items = serde_json::to_value(&l.items).unwrap_or_default();
        return services::section_rows(&format!("op:{}", l.id), &items, row).into_iter().map(own).collect();
    }
    let slides = Entry { count: 1, icon: oplist::SectionKind::Other.icon().into(), ..row(oplist::SLIDES_SECTION, &format!("{NEW_ROW}{src}"), 15) };
    vec![own(slides), row("Add section…", &format!("addsec:{src}"), 16)]
}

/// A click on a presentation's row: shows all of it, or opens and closes its sections when it's already showing.
pub(super) fn click(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, name: &str) {
    if let Some(list) = sectioned(ui, src) {
        return services::click_service(ui, ws, state, &list, name, false);
    }
    if state.borrow().current.as_deref() == Some(src) {
        services::set_open(src, !services::is_open(src, true));
    } else {
        services::set_open(src, true);
        super::load_slides(ui, ws, state, src, name);
    }
    menus::fill(ui, ws, state, false);
}

/// The presentation file these cards of `current` can be changed in, and their slide ids: a presentation's plain
/// slides, or slides of one group in a presentation's own list.
pub(super) fn own_slides(ui: &Ui, current: &str, cards: &[usize]) -> Option<(String, Vec<String>)> {
    let (_, _, deck) = ui.native_deck(current).ok()?;
    let held = cards.iter().map(|i| deck.get(*i)).collect::<Option<Vec<_>>>()?;
    let first = held.first()?;
    let src = match current.strip_prefix("op:") {
        Some(id) => {
            let list = oplist::find(id)?;
            if held.iter().any(|s| s.item != first.item) || !list.edits_in_place(&first.source) {
                return None;
            }
            first.source.as_str()
        }
        None => current,
    };
    Some((path_of(src)?.to_string_lossy().into_owned(), held.iter().map(|s| s.uuid.clone()).collect()))
}

/// What Edit and drops into item `src` work on in list `id`: the item itself when it's changed in place, else the
/// service's own copy. Returns its source and whether the copy is new.
pub(super) fn editable(ui: &Ui, id: &str, src: &str, name: &str) -> anyhow::Result<(String, bool)> {
    if oplist::find(id).is_some_and(|l| l.edits_in_place(src)) {
        return Ok((src.to_string(), false));
    }
    super::service_clips::clip_for(ui, src, name)
}
