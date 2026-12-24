//! Adding things to playlists and services: the Add to Playlist menus, New Playlist… with
//! an item, and the list of places to add to (upcoming services first).

use super::menus::{fill, item, line, open_menu, prompt, Then, Ui};
use super::{State, Workspace};
use std::cell::RefCell;
use std::rc::Rc;

/// "Add to Playlist…" for one thing: the playlists, then New Playlist….
pub(super) fn playlist_menu(ws: &Workspace, x: f32, y: f32, name: String, src: String) {
    let mut items = Vec::new();
    for (key, label) in targets() {
        let (name, src, l2) = (name.clone(), src.clone(), label.clone());
        items.push(item(&label, move |ws: &Workspace| {
            ws.set_status(format!("Adding to “{l2}”…").into());
            add_to_playlist(ws, &key, &name, &src);
        }));
    }
    if !items.is_empty() {
        items.push(line());
    }
    items.push(item("New Playlist…", move |ws: &Workspace| {
        prompt(ws, "Name for the new playlist:", "", move |ws, list| {
            CREATE_AND_ADD.with(|f| if let Some(f) = f.borrow().as_ref() { f(ws, &list, &name, &src) });
        });
    }));
    open_menu(ws, x, y, items);
}

/// Like the regular workspace's verse and song menus: every playlist and presentation the words
/// can go into (or a new one of each), listed right in the menu.
/// `pl_name` is what a playlist calls it (the Scripture window may leave out the version).
pub(super) fn words_items(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, name: String, pl_name: String, src: String) -> Vec<(String, Option<Then>)> {
    let mut items = vec![("#Add to playlist".to_string(), None)];
    for (key, label) in targets() {
        let (name, src) = (pl_name.clone(), src.clone());
        items.push(item(&label, move |ws: &Workspace| add_to_playlist(ws, &key, &name, &src)));
    }
    {
        let (name, src) = (pl_name.clone(), src.clone());
        items.push(item("New Playlist…", move |ws: &Workspace| {
            prompt(ws, "Name for the new playlist:", "", move |ws, list| {
                CREATE_AND_ADD.with(|f| if let Some(f) = f.borrow().as_ref() { f(ws, &list, &name, &src) });
            });
        }));
    }
    items.push(line());
    items.push(("#Add to presentation".to_string(), None));
    items.extend(super::scripture::presentation_items(ui, ws, state, src, name));
    items
}

thread_local! {
    /// Adding to a playlist needs the workspace code (set up in `wire_adding`).
    static ADD_TO: RefCell<Option<Box<dyn Fn(&Workspace, &str, &str, &str)>>> = const { RefCell::new(None) };
    static CREATE_AND_ADD: RefCell<Option<Box<dyn Fn(&Workspace, &str, &str, &str)>>> = const { RefCell::new(None) };
}
pub(super) fn add_to_playlist(ws: &Workspace, list: &str, name: &str, src: &str) {
    ADD_TO.with(|f| if let Some(f) = f.borrow().as_ref() { f(ws, list, name, src) });
}
/// Every playlist and service things can be added to, upcoming services first:
/// (id, what it's called on screen).
pub(super) fn targets() -> Vec<(String, String)> {
    crate::oplist::listed().into_iter().map(|l| (l.id.clone(), l.label())).collect()
}

/// What a playlist or service is called on screen ("Dec 6 · Sunday Service").
pub(super) fn pl_label(key: &str) -> String {
    let (id, section) = crate::oplist::split_key(key);
    let Some(l) = crate::oplist::find(id) else { return String::new() };
    match section.and_then(|k| l.section(k)) {
        Some(s) => format!("{} · {}", l.label(), s.name),
        None => l.label(),
    }
}

pub(super) fn wire_adding(ui: &Ui, state: &Rc<RefCell<State>>) {
    let (ui1, state1) = (ui.clone(), state.clone());
    ADD_TO.with(|f| {
        *f.borrow_mut() = Some(Box::new(move |ws: &Workspace, list: &str, name: &str, src: &str| match ui1.native_playlist_add(list, name, src) {
            // A presentation with sections of its own (never a plain item) brings them along.
            Err(_) if src.starts_with("op:") => super::drops::send_list(&ui1, ws, &state1, src, name, list, None),
            Ok(()) => {
                ui1.invalidate(&format!("op:{}", crate::oplist::split_key(list).0));
                fill(&ui1, ws, &state1, true);
                ws.set_status(format!("Added to “{}”", pl_label(list)).into());
            }
            Err(e) => super::fail(ws, e.to_string()),
        }))
    });
    let (ui2, state2) = (ui.clone(), state.clone());
    CREATE_AND_ADD.with(|f| {
        *f.borrow_mut() = Some(Box::new(move |ws: &Workspace, list: &str, name: &str, src: &str| {
            if src.starts_with("op:") {
                return match ui2.native_playlist_create(list) {
                    Ok(id) => super::drops::send_list(&ui2, ws, &state2, src, name, &id, None),
                    Err(e) => super::fail(ws, e.to_string()),
                };
            }
            match ui2.native_playlist_create(list).and_then(|id| ui2.native_playlist_add(&id, name, src)) {
                Ok(()) => {
                    fill(&ui2, ws, &state2, true);
                    ws.set_status(format!("New playlist “{list}” with {name}").into());
                }
                Err(e) => super::fail(ws, e.to_string()),
            }
        }))
    });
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
