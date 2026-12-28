//! Playlists and services by name: what they're called on screen, their stored items, and the menu
//! lines that add words to them (the places come from places.rs).

use super::menus::{Then, Ui};
use super::{places, submenu, State, Workspace};
use std::cell::RefCell;
use std::rc::Rc;

/// The lines of a verse's or song's menu that put its words somewhere: a service or playlist, or a presentation.
/// `pl_name` is what a service calls it (the Scripture window may leave out the version).
pub(super) fn words_items(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, name: String, pl_name: String, src: String) -> Vec<(String, Option<Then>)> {
    let mut items = vec![places::add_menu(state, "Add to Service", true, places::putting(ui, state, vec![(pl_name, src.clone())]))];
    items.extend(submenu::group("Add to Presentation", || super::scripture::presentation_items(ui, ws, state, src, name)));
    items
}

/// What a playlist or service is called on screen ("Dec 6 · Sunday Service").
pub(super) fn pl_label(key: &str) -> String {
    let (id, section) = crate::oplist::split_key(key);
    let Some(l) = crate::oplist::find(id) else { return String::new() };
    let (section, lane) = match section.map(|k| k.split_once('@').map_or((k, None), |(k, lane)| (k, Some(lane)))) {
        Some((k, lane)) => (l.section(k), lane),
        None => (None, None),
    };
    let lane = lane.and_then(|id| crate::lanelist::read().into_iter().find(|d| d.id == id)).map(|d| format!(" · {} lane", d.name));
    match section {
        Some(s) => format!("{} · {}{}", l.label(), s.name, lane.unwrap_or_default()),
        None => l.label(),
    }
}

/// A playlist or service as the library lists it, by its id (or its name, for one saved
/// before playlists had ids).
pub(super) fn listed(lib: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    let lists = lib["op_playlists"].as_array()?;
    let src = format!("op:{key}");
    lists.iter().find(|p| p["src"].as_str() == Some(src.as_str())).or_else(|| lists.iter().find(|p| p["name"] == key)).cloned()
}

/// Its stored items (empty if it isn't there).
pub(super) fn listed_items(lib: &serde_json::Value, key: &str) -> Vec<serde_json::Value> {
    listed(lib, key).and_then(|p| p["items"].as_array().cloned()).unwrap_or_default()
}
