//! Where a new thing goes. Every "Add to Service" lists the same places: the open service's sections first (the open
//! section on top), then the other upcoming services, each opening to its own sections, then the playlists. A service
//! with sections always needs one: when nothing says which, Church Show asks with the same list.

use super::menus::{self, item, line, open_menu, prompt, Then, Ui};
use slint::ComponentHandle;
use super::submenu::{self, Row};
use super::{services, State, Workspace};
use crate::oplist::{self, List, Section};
use std::cell::RefCell;
use std::rc::Rc;

/// Puts the thing in the place picked ("id", "id#section" or "id#section@lane").
pub(super) type Put = Rc<dyn Fn(&Workspace, &str)>;

/// A service's id and the section of it that is open.
fn open_here(state: &Rc<RefCell<State>>) -> (Option<String>, Option<String>) {
    let st = state.borrow();
    (st.current.as_deref().and_then(|c| c.strip_prefix("op:")).map(str::to_string), st.focus.clone())
}

/// A section as the list shows it: its name, and its start time when it has one (two sections can share a name).
fn section_label(list: &List, section: &Section) -> String {
    match list.section_start(&section.key()) {
        Some(t) => format!("{} · {}", section.name, oplist::clock_label(&t)),
        None => section.name.clone(),
    }
}

/// The rows for one service: its sections, or the service itself when it has none.
fn section_rows(list: &List, focus: Option<&str>, put: &Put) -> Vec<Row> {
    let row = |label: &str, target: String| {
        let put = put.clone();
        Row::action(label, move |ws| put(ws, &target))
    };
    if !list.needs_section() {
        return vec![row(&list.label(), list.id.clone())];
    }
    list.places(focus).iter().map(|s| row(&section_label(list, s), format!("{}#{}", list.id, s.key()))).collect()
}

fn playlists_here() -> impl Iterator<Item = List> {
    oplist::listed().into_iter().filter(|l| !l.is_service() && crate::teams::can_edit_service(&l.id))
}

fn playlist_rows(put: &Put) -> Vec<Row> {
    let mut rows: Vec<Row> = playlists_here()
        .map(|l| {
            let put = put.clone();
            Row::action(&l.label(), move |ws| put(ws, &l.id))
        })
        .collect();
    if !rows.is_empty() {
        rows.push(Row::line());
    }
    let put = put.clone();
    rows.push(Row::action("New Playlist…", move |ws| {
        let put = put.clone();
        prompt(ws, "Name for the new playlist:", "", move |ws, name| new_playlist(ws, &name, &put));
    }));
    rows
}

fn new_playlist(ws: &Workspace, name: &str, put: &Put) {
    let made = NEW_LIST.with(|f| f.borrow().as_ref().map(|f| f(name)));
    match made {
        Some(Ok(id)) => put(ws, &id),
        Some(Err(e)) => super::fail(ws, e.to_string()),
        None => {}
    }
}

type NewList = Box<dyn Fn(&str) -> anyhow::Result<String>>;
thread_local! {
    static NEW_LIST: RefCell<Option<NewList>> = const { RefCell::new(None) };
    /// What goes into the service New Service is about to make.
    static WAITING: RefCell<Option<Put>> = const { RefCell::new(None) };
}

/// Opens New Service. What `put` holds goes in once it's made.
fn new_service(ws: &Workspace, put: Put) {
    super::panels::open_new_service(ws);
    WAITING.with(|w| *w.borrow_mut() = Some(put));
}

/// What was waiting for a new service (once).
pub(super) fn take_waiting() -> Option<Put> {
    WAITING.with(|w| w.borrow_mut().take())
}

pub(super) fn wire(ui: &Ui) {
    let ui = ui.clone();
    NEW_LIST.with(|f| *f.borrow_mut() = Some(Box::new(move |name| ui.native_playlist_create(name))));
}

/// Every place, as rows. `playlists`: what's added can go in a playlist too.
fn rows(state: &Rc<RefCell<State>>, put: &Put, playlists: bool) -> Vec<Row> {
    let (open, focus) = open_here(state);
    let services = oplist::add_places(oplist::sorted(), open.as_deref(), crate::teams::can_edit_service);
    let mut out = Vec::new();
    let mut rest = services.as_slice();
    if let Some(first) = services.first().filter(|l| Some(&l.id) == open.as_ref()) {
        rest = &services[1..];
        out.push(Row::note(&first.label()));
        out.extend(section_rows(first, focus.as_deref(), put));
        out.push(Row::line());
    }
    for list in rest {
        if !list.needs_section() {
            out.extend(section_rows(list, None, put));
            continue;
        }
        let (id, put) = (list.id.clone(), put.clone());
        out.push(Row::opens(&list.label(), Rc::new(move |_| oplist::find(&id).map(|l| section_rows(&l, None, &put)).unwrap_or_default())));
    }
    if services.is_empty() {
        out.push(Row::note("No upcoming services"));
    }
    // Lists with no day, once there are any (New Service makes the first one).
    if playlists && playlists_here().next().is_some() {
        if !rest.is_empty() || services.is_empty() {
            out.push(Row::line());
        }
        let put = put.clone();
        out.push(Row::opens("Playlists", Rc::new(move |_| playlist_rows(&put))));
    }
    out
}

/// The "Add to Service" line of a right-click menu.
pub(super) fn add_menu(state: &Rc<RefCell<State>>, label: &str, playlists: bool, put: Put) -> (String, Option<Then>) {
    let state = state.clone();
    submenu::parent(label, Rc::new(move |_| rows(&state, &put, playlists)))
}

/// The same list as a menu of its own (the Service button), with New Service… at the end.
pub(super) fn open_at(ws: &Workspace, state: &Rc<RefCell<State>>, x: f32, y: f32, put: Put) {
    submenu::begin();
    let mut items = submenu::as_menu(rows(state, &put, true));
    items.push(line());
    items.push(item("New Service…", move |ws| new_service(ws, put)));
    open_menu(ws, x, y, items);
}

/// The service shown, when it's shown whole and has sections: a drop past its last item doesn't say which one.
pub(super) fn unsure(state: &Rc<RefCell<State>>) -> Option<String> {
    let id = services::target(state).filter(|t| !t.contains('#'))?;
    oplist::find(&id).filter(List::needs_section).map(|l| l.id)
}

/// Runs `put` with `target`. When it names a service with sections but not which one, asks first (one section: there).
pub(super) fn settle(ws: &Workspace, target: &str, put: impl Fn(&Workspace, &str) + 'static) {
    let (id, section) = oplist::split_key(target);
    let Some(list) = oplist::find(id).filter(|l| section.is_none() && l.needs_section()) else { return put(ws, target) };
    let sections = list.sections();
    if let [only] = sections.as_slice() {
        return put(ws, &format!("{}#{}", list.id, only.key()));
    }
    submenu::begin();
    let mut items = vec![("#Which section?".to_string(), None)];
    items.extend(submenu::as_menu(section_rows(&list, None, &(Rc::new(put) as Put))));
    let size = ws.window().size().to_logical(ws.window().scale_factor());
    open_menu(ws, size.width / 2.0 - 110.0, size.height / 3.0, items);
}

/// Adds things (name, source) to `target`, with one Undo. Asks which section when it has to.
pub(super) fn add(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, target: &str, items: Vec<(String, String)>) {
    // A presentation with sections of its own brings them along.
    if let [(name, src)] = items.as_slice() && src.starts_with("op:") {
        return super::drops::send_list(ui, ws, state, src, name, target, None);
    }
    let (ui, state) = (ui.clone(), state.clone());
    settle(ws, target, move |ws, target| {
        let what = match items.as_slice() {
            [(name, _)] => format!("“{name}”"),
            _ => format!("{} items", items.len()),
        };
        let list = format!("op:{}", oplist::split_key(target).0);
        let label = format!("Added {what} to “{}”", super::playlists::pl_label(target));
        services::recorded(&ui, ws, &state, &list, &label, || {
            ui.native_playlist_add_all(target, &items)?;
            ui.invalidate(&list);
            crate::team_live::release_own_change(oplist::split_key(target).0);
            menus::fill(&ui, ws, &state, true);
            Ok(())
        });
    });
}

/// `Put` for things to add as they are.
pub(super) fn putting(ui: &Ui, state: &Rc<RefCell<State>>, items: Vec<(String, String)>) -> Put {
    let (ui, state) = (ui.clone(), state.clone());
    Rc::new(move |ws, target| add(&ui, ws, &state, target, items.clone()))
}
