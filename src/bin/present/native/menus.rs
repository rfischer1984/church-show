//! The native workspace library list (like the regular workspace's: filter, this computer,
//! playlists, presentations with their screen dots, the network) and the
//! right-click menus, with the questions, names and theme picks they need.

use super::teams;
use super::service_clips::{self, EditKind};
use super::places;
use super::playlists::pl_label;
pub(super) use super::playlists::words_items;
use super::{Dot, Entry, MenuItem, State, ThemeCard, Workspace, load_slides, png_pixels};
use crate::Ev;
use crate::proxy::Proxy;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

pub(super) type Ui = Arc<crate::ui::Ui>;
pub(super) type Then = Box<dyn FnOnce(&Workspace)>;
type ThenText = Box<dyn FnOnce(&Workspace, String)>;
/// What undoes a change, or does it again; run as often as the history asks.
pub(super) type Change = Rc<dyn Fn(&Workspace) -> anyhow::Result<()>>;

#[derive(Default)]
pub(super) struct Menus {
    /// Closed sections ("playlists", "lib:own").
    closed: HashSet<String>,
    /// This computer's part of the list is folded away.
    local_closed: bool,
    /// What each line of the open right-click menu does.
    actions: Vec<Option<Then>>,
    /// After the question (OK), after a name is typed, after a theme is picked, Undo.
    ask: Option<Then>,
    /// The question's third button, which leaves it open.
    ask_alt: Option<Rc<dyn Fn(&Workspace)>>,
    /// Questions asked while another is open: each comes up when the one before it is answered.
    ask_queue: std::collections::VecDeque<Queued>,
    prompt: Option<ThenText>,
    theme: Option<ThenText>,
    theme_paths: Vec<String>,
    /// The last changes, each with what undoes it and what does it again (Ctrl+Z, Ctrl+Y, the message's button).
    history: super::undo::History<Change>,
    /// The library was to be listed again while something was being dragged (that waits for the drop).
    reload_later: bool,
    /// The show, which is told what comes from Undo.
    proxy: Option<Proxy>,
}

thread_local! {
    static MENUS: RefCell<Option<Rc<RefCell<Menus>>>> = const { RefCell::new(None) };
    /// The services in the Current group the last time the list was drawn, and when it was last checked.
    static CURRENT_SHOWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static CURRENT_CHECKED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Every 30 seconds: when a service's start time comes (or its day ends), the list is drawn again so it
/// moves into (or out of) Current.
pub(super) fn current_tick(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    if CURRENT_CHECKED.with(|c| c.get().is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(30))) {
        return;
    }
    CURRENT_CHECKED.with(|c| c.set(Some(std::time::Instant::now())));
    let now: Vec<String> = crate::oplist::inspect(|lists| Ok(crate::oplist::current_id(lists).map(|id| format!("op:{id}")).into_iter().collect())).unwrap_or_default();
    let mut shown = CURRENT_SHOWN.with(|c| c.borrow().clone());
    let mut now_sorted = now.clone();
    shown.sort();
    now_sorted.sort();
    if shown != now_sorted {
        fill(ui, ws, state, true);
    }
}
type Queued = (String, String, Option<(String, Rc<dyn Fn(&Workspace)>)>, Then);

fn menus() -> Rc<RefCell<Menus>> {
    MENUS.with(|m| m.borrow_mut().get_or_insert_with(Default::default).clone())
}

/// Screens a presentation can go to: Main, then the other screens that are on (id, color).
pub(super) fn screens(ui: &Ui) -> Vec<(String, slint::Color)> {
    let st = ui.native_settings();
    let color = |c: &str| super::hex(c).unwrap_or(slint::Color::from_rgb_u8(0x4f, 0x8d, 0xff));
    // Every screen in Settings (like the regular workspace), Main first.
    let other = |c: &str| super::hex(c).unwrap_or(slint::Color::from_rgb_u8(0xa4, 0x6b, 0xff));
    std::iter::once(("main".to_string(), color(&st.main_color))).chain(st.outputs.iter().map(|o| (o.id.clone(), other(&o.color)))).collect()
}

/// Sources on a screen now (and playlists holding them).
pub(super) fn live_sources(ui: &Ui, _lib: &serde_json::Value) -> HashSet<String> {
    let state = ui.native_state();
    let mut live: HashSet<String> = state["on_screens"].as_array().into_iter().flatten().filter_map(|e| e["src"].as_str().map(str::to_string)).collect();
    for e in state["on_screens"].as_array().into_iter().flatten() {
        // A playlist that's live makes the item that's up live too.
        // (By the loaded item's own source: items that couldn't load are skipped there.)
        if let (Some(src), Some(item)) = (e["src"].as_str().filter(|s| s.starts_with("op:")), e["item"].as_u64())
            && let Ok((_, _, slides)) = ui.native_deck(src)
            && let Some(s) = slides.iter().find(|s| s.item == item as usize).map(|s| s.source.clone()).filter(|s| !s.is_empty())
        {
            live.insert(s);
        }
        // A presentation shown from its own list: its row, whichever section is up.
        if let Some(src) = e["src"].as_str() {
            live.insert(super::presentations::row_of(src));
        }
    }
    live
}

/// The library list; keeps (or picks) what's shown in the middle.
pub(super) fn fill(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, reload: bool) {
    // Listing the slides anew would pull the card out from under the pointer: after the drop.
    if reload && ws.get_drag_active() {
        menus().borrow_mut().reload_later = true;
        return;
    }
    let lib = ui.native_library();
    let selected_team = teams::selected_team();
    let m = menus();
    let m = m.borrow();
    let q = ws.get_lib_filter().trim().to_lowercase();
    let matches = |n: &str| q.is_empty() || n.to_lowercase().contains(&q);
    let live = live_sources(ui, &lib);
    let screens = screens(ui);
    let routes = &lib["routes"];
    let e = |name: &str, src: &str, kind: i32| Entry { name: name.into(), src: src.into(), kind, starts: Default::default(), own: false, opens: false, count: 0, live: false, dots: ModelRc::default(), open: true, picked: false, icon: Default::default(), team_read_only: false, unread_comments: 0 };
    let heading = |name: &str, key: &str| Entry { open: !m.closed.contains(key), ..e(name, key, 0) };
    let net = ui.native_settings_info()["network"].clone();
    let me = net["name"].as_str().map(|n| format!("{n} (this computer)")).unwrap_or_else(|| "This computer".into());
    let local_open = !m.local_closed;
    let mut entries = vec![Entry { open: local_open, ..e(&me, "", 6) }];
    let no_presentations = lib["libraries"][0]["presentations"].as_array().is_none_or(|a| a.is_empty());
    if local_open && lib["root"].is_null() && no_presentations {
        entries.push(e("Welcome! Make a presentation with New presentation… below, or drop a picture or video on it.", "", 7));
    }
    if local_open {
        entries.push(heading("SERVICES", "playlists"));
        if !m.closed.contains("playlists") {
            // Upcoming services soonest first, the last few past ones newest first, then
            // playlists with no date.
            let all: Vec<&serde_json::Value> = lib["op_playlists"].as_array().into_iter().flatten().filter(|p| p["team"].as_str() == selected_team.as_deref() && p["presentation"].is_null())
                .filter(|p| matches(p["label"].as_str().unwrap_or(""))).collect();
            let when = |p: &&serde_json::Value| (p["date"].as_str().unwrap_or("").to_string(), p["time"].as_str().unwrap_or("").to_string());
            // Under way now (today, start time reached): its own group at the top.
            let current: Vec<_> = all.iter().copied().filter(|p| p["current"].as_bool() == Some(true)).collect();
            let mut upcoming: Vec<_> = all.iter().copied().filter(|p| p["upcoming"].as_bool() == Some(true) && p["current"].as_bool() != Some(true)).collect();
            upcoming.sort_by_key(when);
            let mut past: Vec<_> = all.iter().copied().filter(|p| p["upcoming"].as_bool() == Some(false)).collect();
            past.sort_by_key(|p| std::cmp::Reverse(when(p)));
            if q.is_empty() {
                past.truncate(3);
            }
            let other: Vec<_> = all.iter().copied().filter(|p| p["upcoming"].is_null()).collect();
            // The next service up starts open, showing its sections.
            let next_up = current.first().or(upcoming.first()).and_then(|p| p["src"].as_str()).unwrap_or_default().to_string();
            // Every list under way (not only the ones shown), to compare with in `current_tick`.
            CURRENT_SHOWN.with(|c| *c.borrow_mut() = lib["op_playlists"].as_array().into_iter().flatten().filter(|p| p["current"].as_bool() == Some(true)).filter_map(|p| p["src"].as_str().map(str::to_string)).collect());
            for (title, group) in [("Current", current), ("Upcoming", upcoming), ("Past", past), ("Playlists", other)] {
                if group.is_empty() {
                    continue;
                }
                entries.push(e(title, "", 10));
                for p in group {
                    let src = p["src"].as_str().unwrap_or_default();
                    let count = p["items"].as_array().map_or(0, |a| a.iter().filter(|i| !i["src"].as_str().unwrap_or("").starts_with("section:")).count());
                    let service = !p["date"].is_null();
                    let open = service && super::services::is_open(src, src == next_up);
                    // A service's icon says it opens ("event"); its sections follow when open.
                    let (team_read_only, unread_comments) = teams::row_access(src);
                    entries.push(Entry { team_read_only, unread_comments, count: count as i32, live: live.contains(src), open, icon: if service { "event".into() } else { Default::default() }, ..e(p["label"].as_str().unwrap_or_default(), src, 1) });
                    if open {
                        entries.extend(
                            super::services::section_rows(src, &p["items"], |name, src, kind| {
                                Entry { team_read_only, ..e(name, src, kind) }
                            }).into_iter().filter(|row| row.kind != 16 || !team_read_only)
                        );
                    }
                }
            }
            entries.push(e("New service…", "", 3));
        }
        // Each library (like the regular workspace): its presentations, then New / Import.
        let libraries: Vec<serde_json::Value> = lib["libraries"].as_array().cloned().filter(|a| !a.is_empty()).unwrap_or_else(|| vec![serde_json::json!({ "presentations": [] })]);
        for l in &libraries {
            entries.push(heading("PRESENTATIONS", "lib:own"));
            if m.closed.contains("lib:own") {
                continue;
            }
            {
                let rows: Vec<&serde_json::Value> = l["presentations"].as_array().into_iter().flatten().collect();
                // Every presentation's list, the filtered ones' too: the one shown is known by its row.
                let lists = super::presentations::lists_of(ui, &rows.iter().map(|p| p["src"].as_str().unwrap_or_default()).collect::<Vec<_>>());
                let shown = super::presentations::shown(state);
                for (p, list) in rows.into_iter().zip(&lists).filter(|(p, _)| matches(p["name"].as_str().unwrap_or(""))) {
                    let src = p["src"].as_str().unwrap_or_default();
                    let route: Option<Vec<String>> = routes.get(src).and_then(|r| serde_json::from_value(r.clone()).ok());
                    let dots: Vec<Dot> = if screens.len() < 2 { vec![] } else { screens.iter().map(|(id, color)| Dot { color: *color, main: id == "main", on: route.as_ref().is_none_or(|r| r.contains(id)) }).collect() };
                    let own = p["path"].as_str().is_some_and(|x| x.to_ascii_lowercase().ends_with(".bcog"));
                    let open = own && super::presentations::is_open(src, list.as_ref(), shown.as_deref());
                    entries.push(Entry {
                        own,
                        opens: own,
                        open,
                        live: live.contains(src),
                        dots: ModelRc::new(VecModel::from(dots)),
                        ..e(p["name"].as_str().unwrap_or_default(), src, 2)
                    });
                    if open {
                        entries.extend(super::presentations::section_rows(src, list.as_ref(), &e));
                    }
                }
            }
            if l["presentations"].as_array().is_none_or(|a| a.is_empty()) {
                entries.push(e("Drop a picture or video here", "newpres:", 14));
            }
            entries.push(e("New presentation…", "", 4));
            entries.push(e("Import…", "", 5));
        }
    }
    // Rows only (a heading, "Upcoming", "New service…" aren't something that matched).
    if local_open && !q.is_empty() && !entries.iter().any(|e| e.kind == 1 || e.kind == 2) {
        entries.insert(1, e(&format!("Nothing in the library matches “{}”.", ws.get_lib_filter().trim()), "", 7));
    }
    drop(m);
    let current = state.borrow().current.clone();
    let shown_row = super::presentations::shown(state);
    ws.set_selected_row(shown_row.as_deref().unwrap_or_default().into());
    // Where the library arrows were, if that row is gone (renamed, removed, filtered away), is nowhere.
    {
        let mut st = state.borrow_mut();
        if st.lib_lead.as_ref().is_some_and(|l| !entries.iter().any(|e| e.src.as_str() == l.as_str())) {
            st.lib_lead = None;
        }
    }
    let still_there = shown_row.as_ref().and_then(|c| entries.iter().find(|e| (e.kind == 1 || e.kind == 2) && e.src.as_str() == c.as_str()).cloned());
    ws.set_entries(ModelRc::new(VecModel::from(entries.clone())));
    paint_picks(ws, state);
    if !reload {
        return;
    }
    // Keep what's shown (even if the filter hides it); else the first presentation.
    match current.filter(|c| ui.native_deck(c).is_ok()) {
        Some(src) => {
            let name = still_there.map(|e| e.name.to_string()).unwrap_or_else(|| ws.get_title_text().to_string());
            load_slides(ui, ws, state, &src, &name);
        }
        None => match entries.iter().find(|e| e.kind == 2) {
            Some(e) => load_slides(ui, ws, state, &e.src, &e.name),
            None => {
                state.borrow_mut().current = None;
                ws.set_selected_src("".into());
                ws.set_title_text("Choose a presentation or service".into());
                super::empty_slides(ws, state);
            }
        },
    }
}

/// The LIVE flags in the list, when what's on screen changes.
pub(super) fn mark_live(ui: &Ui, ws: &Workspace) {
    let live = live_sources(ui, &serde_json::Value::Null);
    let model = ws.get_entries();
    for i in 0..model.row_count() {
        if let Some(mut e) = model.row_data(i).filter(|e| e.kind == 1 || e.kind == 2) {
            let l = live.contains(e.src.as_str());
            if e.live != l {
                e.live = l;
                model.set_row_data(i, e);
            }
        }
    }
}

pub(super) use super::submenu::open_screens_menu;

/// Opens a right-click menu: (label, what it does); "-" is a line, "#…" a heading, ">…" opens a
/// submenu (see `submenu::parent`), and a tab in a label puts the keys after it ("Delete\tCtrl+Delete").
pub(super) fn open_menu(ws: &Workspace, x: f32, y: f32, items: Vec<(String, Option<Then>)>) {
    let row = |label: &str, kind, detail: &str, keys: &str| MenuItem { label: label.into(), kind, detail: detail.into(), keys: keys.into(), icon: Default::default(), checkable: false, checked: false };
    let rows: Vec<MenuItem> = items
        .iter()
        .map(|(l, _)| match l.as_str() {
            "-" => row("", 1, "", ""),
            h if h.starts_with('#') => row(&h[1..], 2, "", ""),
            // "@Name\nemail": who's signed in.
            w if w.starts_with('@') => {
                let (name, detail) = w[1..].split_once('\n').unwrap_or((&w[1..], ""));
                row(name, 3, detail, "")
            }
            s if s.starts_with('>') => row(&s[1..], 4, "", ""),
            l => {
                let (label, keys) = l.split_once('\t').unwrap_or((l, ""));
                row(label, 0, "", keys)
            }
        })
        .collect();
    super::submenu::opened(ws, &rows);
    menus().borrow_mut().actions = items.into_iter().map(|(_, a)| a).collect();
    // The first item has the keys (like the regular workspace focusing it).
    ws.set_ctx_focus(rows.iter().position(|r| r.kind == 0).map_or(-1, |i| i as i32));
    ws.invoke_take_keys();
    ws.set_ctx_x(x);
    ws.set_ctx_y(y);
    ws.set_ctx_items(ModelRc::new(VecModel::from(rows)));
}
/// Arrow keys in a menu: the next (or previous) item, skipping lines and headings; Right opens a
/// submenu, Left closes it. Also the pointer over a row, and a pick in a submenu.
pub(super) fn wire_ctx_keys(ws: &Workspace) {
    let weak = ws.as_weak();
    ws.on_ctx_key(move |k| {
        if let Some(ws) = weak.upgrade() {
            super::submenu::key(&ws, &k);
        }
    });
    let weak = ws.as_weak();
    ws.on_ctx_hover(move |level, row| {
        if let Some(ws) = weak.upgrade() {
            super::submenu::hover(&ws, level.max(0) as usize, row.max(0) as usize);
        }
    });
    let weak = ws.as_weak();
    ws.on_ctx_run_sub(move |level, row| {
        if let Some(ws) = weak.upgrade() {
            super::submenu::run(&ws, level.max(1) as usize, row.max(0) as usize);
        }
    });
}
pub(super) fn item(label: &str, f: impl FnOnce(&Workspace) + 'static) -> (String, Option<Then>) {
    (label.into(), Some(Box::new(f)))
}
pub(super) fn line() -> (String, Option<Then>) {
    ("-".into(), None)
}

/// The profile menu's update item, while an update is offered or on its way in.
fn update_item(v: &crate::updates::View) -> Option<String> {
    use crate::updates::Kind;
    match v.kind {
        Kind::Available => Some(format!("Update to {}…", v.version)),
        Kind::Downloading | Kind::Installing => Some(format!("Downloading {}…", v.version)),
        Kind::Waiting => Some(format!("Restart to Update to {}…", v.version)),
        _ => None,
    }
}

/// Asks first ("Delete …?"), then does it.
pub(super) fn ask(ws: &Workspace, text: &str, ok: &str, then: impl FnOnce(&Workspace) + 'static) {
    ask_with(ws, text, ok, None, then);
}
/// Whether the audience sees something from one of these services or playlists (`s`: the app's state), a lane's
/// item too.
fn on_the_screens(s: &serde_json::Value, ids: &[String]) -> bool {
    let up = |t: &serde_json::Value| {
        let from = t["src"].as_str().and_then(|x| x.strip_prefix("op:").or_else(|| x.strip_prefix("lane:"))).is_some_and(|x| ids.iter().any(|id| crate::oplist::split_key(x).0 == id));
        from && t["at"].as_u64().is_some() && t["at_cleared"].as_bool() != Some(true) && t["black"].as_bool() != Some(true)
    };
    s["output"].as_bool() == Some(true) && (up(s) || up(&s["main_channel"]) || s["channels"].as_array().into_iter().flatten().any(up))
}

#[cfg(test)]
mod live_tests {
    use serde_json::json;

    #[test]
    fn deleting_asks_differently_when_the_service_is_on_the_screens() {
        let on = |s: serde_json::Value| super::on_the_screens(&s, &["svc".into()]);
        assert!(on(json!({"output": true, "src": "op:svc", "at": 2, "at_cleared": false})));
        assert!(on(json!({"output": true, "src": "op:other", "at": 0, "channels": [{"src": "lane:svc#pre@screen:left", "at": 0}]})), "only in a lane");
        assert!(!on(json!({"output": false, "src": "op:svc", "at": 2})), "Present is off");
        assert!(!on(json!({"output": true, "src": "op:svc", "at": 2, "at_cleared": true})), "cleared");
        assert!(!on(json!({"output": true, "src": "op:svc2", "at": 2})), "another service");
    }
}

/// `ask` with a third button (`alt`: its label and what it does) that leaves the question open.
pub(super) fn ask_with(ws: &Workspace, text: &str, ok: &str, alt: Option<(&str, Rc<dyn Fn(&Workspace)>)>, then: impl FnOnce(&Workspace) + 'static) {
    if !ws.get_ask_text().is_empty() {
        let alt = alt.map(|(label, run)| (label.to_string(), run));
        menus().borrow_mut().ask_queue.push_back((text.to_string(), ok.to_string(), alt, Box::new(then)));
        return;
    }
    {
        let menus = menus();
        let mut m = menus.borrow_mut();
        m.ask = Some(Box::new(then));
        ws.set_ask_alt(alt.as_ref().map_or("", |(label, _)| *label).into());
        m.ask_alt = alt.map(|(_, run)| run);
    }
    // Like the regular workspace: the first line bold, the rest below; red for deleting.
    let (head, detail) = text.split_once('\n').map(|(h, d)| (h.to_string(), d.trim().to_string())).unwrap_or((text.to_string(), String::new()));
    let lower = text.to_lowercase();
    let danger = ["delete", "remove", "discard"].iter().any(|w| lower.starts_with(w));
    ws.set_ask_head(head.into());
    ws.set_ask_detail(detail.into());
    ws.set_ask_danger(danger);
    ws.set_ask_icon(if danger { if lower.starts_with("remove") { "remove_circle_outline" } else { "warning_amber" } } else { "info" }.into());
    ws.set_ask_ok(ok.into());
    ws.set_ask_text(text.into());
    // The question has the keys (Return answers it, Escape cancels), not a field behind it.
    ws.invoke_take_keys();
}
/// Asks for a name, then does it.
pub(super) fn prompt(ws: &Workspace, text: &str, value: &str, then: impl FnOnce(&Workspace, String) + 'static) {
    menus().borrow_mut().prompt = Some(Box::new(then));
    ws.set_prompt_text(text.into());
    ws.set_new_name(value.into());
    ws.set_naming(6);
    ws.set_adding(true);
}
/// A message with Undo: the change goes into the undo history with what takes it back (`undo`)
/// and what does it again (`redo`). Both can run any number of times.
pub(super) fn with_undo(ws: &Workspace, text: &str, undo: impl Fn(&Workspace) + 'static, redo: impl Fn(&Workspace) + 'static) {
    with_undo_for(ws, None, text, undo, redo);
}

/// `with_undo` for a change to the presentation at `file`: if that file turns out to have changed
/// since, `forget_presentation` drops all its entries.
pub(super) fn with_undo_for(ws: &Workspace, file: Option<&str>, text: &str, undo: impl Fn(&Workspace) + 'static, redo: impl Fn(&Workspace) + 'static) {
    remember_change(ws, file, text, move |ws| { undo(ws); Ok(()) }, move |ws| { redo(ws); Ok(()) });
}

pub(super) fn with_undo_result(ws: &Workspace, text: &str, undo: impl Fn(&Workspace) -> anyhow::Result<()> + 'static, redo: impl Fn(&Workspace) -> anyhow::Result<()> + 'static) {
    remember_change(ws, None, text, undo, redo);
}

fn remember_change(ws: &Workspace, file: Option<&str>, text: &str, undo: impl Fn(&Workspace) -> anyhow::Result<()> + 'static, redo: impl Fn(&Workspace) -> anyhow::Result<()> + 'static) {
    menus().borrow_mut().history.push(super::undo::Entry { label: text.to_string(), key: file.map(str::to_string), undo: Rc::new(undo), redo: Rc::new(redo) });
    ws.set_status(text.into());
    offer(ws, "Undo");
}

/// Puts Undo or Redo on the message that shows now (and on no other).
fn offer(ws: &Workspace, label: &str) {
    ws.set_undo_text(ws.get_status());
    ws.set_undo_label(label.into());
}

/// The presentation at `file` was changed by something Undo doesn't know about: what could be undone
/// or redone for it can't be trusted any more.
pub(super) fn forget_presentation(file: &str) {
    menus().borrow_mut().history.forget(file);
}

/// Runs an Undo or Redo with the show told where it starts and ends, so what is on the screens can stay.
fn telling_the_show<T>(change: impl FnOnce() -> T) -> T {
    let tell = |on| {
        let proxy = menus().borrow().proxy.clone();
        if let Some(proxy) = proxy {
            let _ = proxy.send_event(Ev::Undoing(on));
        }
    };
    tell(true);
    let result = change();
    tell(false);
    result
}

/// Ctrl+Z, or the message's Undo: takes back the newest change.
pub(super) fn undo_step(ws: &Workspace) {
    // In Edit: what was changed on the slides being edited.
    if ws.get_editing() {
        return ws.invoke_ed_action("undo".into(), "".into());
    }
    let step = menus().borrow_mut().history.undo();
    match step {
        Some((_, undo)) => {
            ws.set_undo_label("".into());
            ws.set_status("".into());
            if let Err(error) = telling_the_show(|| undo(ws)) {
                menus().borrow_mut().history.retry(true);
                super::fail(ws, error.to_string());
                offer(ws, "Undo");
            } else if menus().borrow().history.can_redo() {
                offer(ws, "Redo");
            }
        }
        None => ws.set_status("Nothing to undo".into()),
    }
}

/// Ctrl+Y or Ctrl+Shift+Z, or the message's Redo: does the newest undone change again.
pub(super) fn redo_step(ws: &Workspace) {
    if ws.get_editing() {
        return ws.invoke_ed_action("redo".into(), "".into());
    }
    let step = menus().borrow_mut().history.redo();
    match step {
        Some((_, redo)) => {
            ws.set_undo_label("".into());
            ws.set_status("".into());
            if let Err(error) = telling_the_show(|| redo(ws)) {
                menus().borrow_mut().history.retry(false);
                super::fail(ws, error.to_string());
                offer(ws, "Redo");
            } else if menus().borrow().history.can_undo() {
                offer(ws, "Undo");
            }
        }
        None => ws.set_status("Nothing to redo".into()),
    }
}
/// The theme picker; `then` gets the theme's path ("" = Blank).
/// `first`: cards before the templates, as (name, what picking it gives): ("Blank", ""), ("None", "none").
pub(super) fn pick_template(ui: &Ui, ws: &Workspace, title: &str, help: &str, ok: &str, first: &[(&str, &str)], then: impl FnOnce(&Workspace, String) + 'static) {
    let themes = ui.native_templates();
    let mut cards: Vec<ThemeCard> = Vec::new();
    let mut paths = Vec::new();
    for (name, value) in first {
        cards.push(ThemeCard { name: (*name).into(), path: "".into(), thumb: Default::default() });
        paths.push(value.to_string());
    }
    for t in &themes {
        cards.push(ThemeCard { name: t["name"].as_str().unwrap_or_default().into(), path: t["path"].as_str().unwrap_or_default().into(), thumb: Default::default() });
        paths.push(t["path"].as_str().unwrap_or_default().to_string());
    }
    let srcs: Vec<(usize, String, String)> = themes.iter().enumerate().filter_map(|(i, t)| Some((i + first.len(), t["src"].as_str()?.to_string(), t["path"].as_str()?.to_string()))).collect();
    ws.set_theme_removable(true);
    ws.set_theme_other("".into());
    ws.set_theme_empty("No templates yet. Make one in Settings, Templates.".into());
    pick_card(ws, title, help, ok, cards, paths, then);
    // Their first slides.
    let ui = ui.clone();
    card_pictures(ws, srcs, move |src| ui.native_thumb(src, 0, 416).ok().and_then(|png| png_pixels(&png)));
}

/// Shows `cards` to pick one from; `then` gets the one picked from `paths`.
fn pick_card(ws: &Workspace, title: &str, help: &str, ok: &str, cards: Vec<ThemeCard>, paths: Vec<String>, then: impl FnOnce(&Workspace, String) + 'static) {
    {
        let rc = menus();
        let mut m = rc.borrow_mut();
        m.theme = Some(Box::new(then));
        m.theme_paths = paths;
    }
    ws.set_themes(ModelRc::new(VecModel::from(cards)));
    ws.set_theme_pick(-1);
    ws.set_theme_help(help.into());
    ws.set_theme_ok(ok.into());
    ws.set_theme_title(title.into());
}

/// Draws the picker's cards on a worker: (card, what `draw` makes its picture from, the card's path).
fn card_pictures(ws: &Workspace, srcs: Vec<(usize, String, String)>, draw: impl Fn(&str) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> + Send + 'static) {
    let weak = ws.as_weak();
    std::thread::spawn(move || {
        for (i, src, path) in srcs {
            let Some(px) = draw(&src) else { continue };
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ws) = weak.upgrade() else { return };
                let model = ws.get_themes();
                // Only into this theme's card (another picker may be open by now).
                if let Some(mut c) = model.row_data(i).filter(|c| c.path.as_str() == path) {
                    c.thumb = slint::Image::from_rgba8(px);
                    model.set_row_data(i, c);
                }
            });
        }
    });
}

type Done = Box<dyn FnOnce(&Workspace, Box<dyn std::any::Any + Send>)>;
thread_local! {
    /// What to do here when a worker's job is finished (by job number).
    static DONE: RefCell<std::collections::HashMap<u64, Done>> = RefCell::new(Default::default());
    static NEXT_JOB: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Runs `job` on a worker (it may show a file dialog), then `done` back here.
pub(super) fn background<T: Send + 'static>(ws: &Workspace, job: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&Workspace, T) + 'static) {
    let id = NEXT_JOB.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    DONE.with(|d| d.borrow_mut().insert(id, Box::new(move |ws: &Workspace, r: Box<dyn std::any::Any + Send>| {
        if let Ok(r) = r.downcast::<T>() {
            done(ws, *r);
        }
    })));
    let weak = ws.as_weak();
    std::thread::spawn(move || {
        let r: Box<dyn std::any::Any + Send> = Box::new(job());
        let _ = slint::invoke_from_event_loop(move || {
            let done = DONE.with(|d| d.borrow_mut().remove(&id));
            if let (Some(ws), Some(done)) = (weak.upgrade(), done) {
                done(&ws, r);
            }
        });
    });
}

fn path_of(src: &str) -> String {
    src.strip_prefix("file:").unwrap_or(src).to_string()
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    menus().borrow_mut().proxy = Some(proxy.clone());
    // The filter narrows the list as you type.
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_lib_filter_changed(move || {
            if let Some(ws) = weak.upgrade() {
                fill(&ui, &ws, &state, false);
            }
        });
    }
    // A click on a row.
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_entry_click(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            super::keys::set_area(super::shortcuts::Area::Library);
            let Some(e) = ws.get_entries().row_data(i as usize) else { return };
            match e.kind {
                0 => {
                    let key = e.src.to_string();
                    {
                        let m = menus();
                        let mut m = m.borrow_mut();
                        if !m.closed.remove(&key) {
                            m.closed.insert(key);
                        }
                    }
                    fill(&ui, &ws, &state, false);
                }
                6 => {
                    {
                        let m = menus();
                        let mut m = m.borrow_mut();
                        m.local_closed = !m.local_closed;
                    }
                    fill(&ui, &ws, &state, false);
                }
                1 | 2 => {
                    {
                        let mut st = state.borrow_mut();
                        st.lib_picks.clear();
                        st.lib_anchor = Some(e.src.to_string());
                    }
                    paint_picks(&ws, &state);
                    if e.icon == "event" {
                        // A service: shows all of it (and opens or closes its sections).
                        let next_up = e.open;
                        super::services::click_service(&ui, &ws, &state, &e.src, &e.name, next_up);
                    } else if e.opens {
                        super::presentations::click(&ui, &ws, &state, &e.src, &e.name);
                    } else {
                        load_slides(&ui, &ws, &state, &e.src, &e.name);
                    }
                }
                15 if e.src.starts_with("pres:") => match super::presentations::section_of_row(&ui, &e.src) {
                    Ok(row) => super::services::click_section(&ui, &ws, &state, &row),
                    Err(err) => super::fail(&ws, err.to_string()),
                },
                15 => super::services::click_section(&ui, &ws, &state, &e.src),
                17 | 18 if !e.src.is_empty() => super::services::click_item(&ui, &ws, &state, &e.src),
                16 => super::services::add_section(&ui, &ws, &state, e.src.trim_start_matches("addsec:")),
                3 => ws.invoke_new_playlist(),
                4 => new_presentation(&ui, &ws, &state),
                5 => super::slide_import::choose(&ws),
                _ => {}
            }
        });
    }
    // The profile bubble: your account, settings, updates, backups and help.
    {
        let (ui, proxy, weak) = (ui.clone(), proxy.clone(), ws.as_weak());
        ws.on_profile_open(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let v = ui.account.view();
            let send = |id: &'static str| {
                let proxy = proxy.clone();
                move |_: &Workspace| {
                    let _ = proxy.send_event(Ev::Menu(id.into()));
                }
            };
            let account = |ws: &Workspace| super::settings::open_at(ws, super::settings::page::ACCOUNT);
            let mut items = Vec::new();
            // An update for you (the bubble's arrow badge): first, so it's easy to find.
            if let Some(label) = update_item(&ui.updater.view()) {
                items.push(item(&label, |ws: &Workspace| ws.invoke_upd_show()));
                items.push(line());
            }
            if v.signed_in {
                let name = if v.me.user.name.is_empty() { v.me.user.email.clone() } else { v.me.user.name.clone() };
                let role = if v.me.user.admin { " · admin" } else { "" };
                items.push((format!("@{name}\n{}{role}", v.me.user.email), None));
                items.push(line());
                items.push(item("Your Account and Computers…", account));
                items.extend(super::account::library_preferences(&ws));
                if v.me.user.admin {
                    items.push(item("Manage Accounts…", account));
                }
            } else {
                items.push(("#Not signed in".to_string(), None));
                items.push(item("Sign In…", account));
            }
            items.push(item("Settings…", |ws: &Workspace| ws.invoke_open_settings()));
            items.push(line());
            items.push(item("Back Up Everything…", send("export_bundle")));
            items.push(item("Restore from Backup…", send("import_bundle")));
            items.push(item("Import Bible…", send("import_bible")));
            items.push(line());
            items.push(item(&format!("Keyboard Shortcuts	{}", super::keys::show("F1")), send("help_keys")));
            items.push(item("What's New and About", send("about")));
            items.push(item("Show Log Files", send("logs")));
            if v.signed_in {
                items.push(line());
                items.push(item("Sign Out", |ws: &Workspace| ws.global::<super::SettingsData>().invoke_acct_sign_out()));
            }
            // Opens to the left of the bubble (it sits at the window's right edge).
            open_menu(&ws, x - 250.0, y, items);
        });
    }
    // Right-click menus.
    {
        let (ui, state, proxy, weak) = (ui.clone(), state.clone(), proxy.clone(), ws.as_weak());
        ws.on_ctx_open(move |what, which, x, y| {
            let Some(ws) = weak.upgrade() else { return };
            super::submenu::begin();
            if what == "slide-view" {
                let list = if ws.get_lane_open() { ws.get_lane_list_view() } else { ws.get_slide_list_view() };
                let source = ws.get_selected_src();
                let lane = ws.get_lane_open().then(super::screens::open_lane).flatten();
                let choice = move |ws: &Workspace, list| {
                    let current_lane = ws.get_lane_open().then(super::screens::open_lane).flatten();
                    if ws.get_selected_src() == source && current_lane == lane {
                        ws.invoke_choose_slide_view(list);
                    }
                };
                let tiles = choice.clone();
                open_menu(&ws, x, y, vec![
                    item("Tiles", move |ws| tiles(ws, false)),
                    item("List", move |ws| choice(ws, true)),
                ]);
                let rows = ws.get_ctx_items();
                for (index, icon, checked) in [(0, "grid_view", !list), (1, "list", list)] {
                    if let Some(mut row) = rows.row_data(index) {
                        row.icon = icon.into();
                        row.checkable = true;
                        row.checked = checked;
                        rows.set_row_data(index, row);
                    }
                }
                return;
            }
            let items = match what.as_str() {
                "entry" => entry_menu(&ui, &ws, &state, &which),
                "slide" => slide_menu(&ui, &ws, &state, which.parse().unwrap_or(0), x, y, false),
                // A group's header: the same menu as its slides, for the whole group.
                "group" => slide_menu(&ui, &ws, &state, which.parse().unwrap_or(0), x, y, true),
                "song" => {
                    let mut v = vec![item("Show Now", |ws: &Workspace| ws.invoke_song_show(0)), line()];
                    if let Some((src, name)) = super::panels::shown() {
                        v.extend(words_items(&ui, &ws, &state, name.clone(), name, src));
                        v.push(line());
                    }
                    v.extend([item("Edit Lyrics…", |ws: &Workspace| ws.invoke_song_edit()),
                    item("Delete Song…", |ws: &Workspace| {
                        ws.invoke_song_edit();
                        ws.invoke_song_delete();
                    }),
                ]);
                    v
                }
                "verse" => {
                    let mut v = vec![item("Show Now", |ws: &Workspace| ws.invoke_scripture_show()), line()];
                    if let Some((src, name)) = super::panels::shown() {
                        v.extend(words_items(&ui, &ws, &state, name.clone(), name, src));
                        v.push(line());
                    }
                    v.extend([
                    item(if ws.get_sc_mode() == 2 { "Select All" } else { "Select Whole Chapter" }, |ws: &Workspace| ws.invoke_verse_select_all()),
                    item("Open in Scripture Window", |ws: &Workspace| ws.invoke_open_scripture(true)),
                ]);
                    v
                }
                "media" | "audio" if file_picks(&what).len() > 1 && file_picks(&what).contains(&which.to_string()) => many_files_menu(&ui, &ws, &state, &what),
                "media" | "audio" => {
                    let path = which.to_string();
                    let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let (p1, p2, p3) = (path.clone(), path.clone(), path.clone());
                    let (ui1, ui2, state2) = (ui.clone(), ui.clone(), state.clone());
                    let proxy = proxy.clone();
                    let quick = add_to_quick_actions(&ui, &name, &format!("media:{path}"));
                    vec![
                        item("Show Now", move |ws: &Workspace| match ui1.native_media_event(&p1) {
                            Some(ev) => { let _ = proxy.send_event(ev); }
                            // A PDF opens like a presentation, at its first page.
                            None if churchshow::pdfpages::is_pdf(std::path::Path::new(&p1)) => { let _ = proxy.send_event(crate::Ev::Open { src: format!("media:{p1}"), slide: 0 }); }
                            None => ws.set_status("Can't play that file.".into()),
                        }),
                        places::add_menu(&state, "Add to Service", true, places::putting(&ui, &state, vec![(name, format!("media:{p2}"))])),
                        quick,
                        item("New Presentation from This", move |ws: &Workspace| match ui2.native_pres_from_media(&p3) {
                            Ok(p) => {
                                let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                                fill(&ui2, ws, &state2, false);
                                load_slides(&ui2, ws, &state2, &format!("file:{}", p.display()), &name);
                                ws.set_status(format!("New presentation “{name}”").into());
                            }
                            Err(e) => super::fail(ws, e.to_string()),
                        }),
                        line(),
                        item(crate::menu::FILE_BROWSER, move |_: &Workspace| churchshow::platform::reveal(std::path::Path::new(&path))),
                    ]
                    .into_iter()
                    // Added here: it can come off the list, like its ✕ (the file stays).
                    .chain((what.as_str() == "media" && ws.get_media().iter().any(|m| m.path == which && m.local)).then(|| {
                        let p = which.clone();
                        item("Remove from This List", move |ws: &Workspace| ws.invoke_media_remove(p.clone()))
                    }))
                    .chain(crate::sharedsync::is_shared(std::path::Path::new(which.as_str())).then(|| {
                        let (ui, p) = (ui.clone(), vec![which.to_string()]);
                        item("Add to My Library", move |ws: &Workspace| add_to_library(&ui, ws, &p))
                    }))
                    .collect()
                }
                _ => return,
            };
            open_menu(&ws, x, y, items);
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_ctx_run(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            // A row that opens a submenu: it opens (and takes the arrow keys), the menu stays.
            if ws.get_ctx_items().row_data(i.max(0) as usize).is_some_and(|m| m.kind == 4) {
                return super::submenu::enter(&ws, 0, i as usize);
            }
            let action = menus().borrow_mut().actions.get_mut(i as usize).and_then(|a| a.take());
            ws.set_ctx_items(ModelRc::default());
            super::submenu::closed(&ws);
            if let Some(a) = action {
                a(&ws);
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_ctx_close(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_ctx_items(ModelRc::default());
                super::submenu::closed(&ws);
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_ask_alt_clicked(move || {
            let Some(ws) = weak.upgrade() else { return };
            let run = menus().borrow().ask_alt.clone();
            if let Some(run) = run {
                run(&ws);
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_ask_done(move |ok| {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_ask_text("".into());
            let then = {
                let menus = menus();
                let mut m = menus.borrow_mut();
                m.ask_alt = None;
                m.ask.take()
            };
            if let Some(then) = then.filter(|_| ok) {
                then(&ws);
            }
            let next = menus().borrow_mut().ask_queue.pop_front();
            if let Some((text, ok, alt, then)) = next {
                ask_with(&ws, &text, &ok, alt.as_ref().map(|(label, run)| (label.as_str(), run.clone())), then);
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_prompt_done(move || {
            let Some(ws) = weak.upgrade() else { return };
            let text = ws.get_new_name().trim().to_string();
            if text.is_empty() {
                return;
            }
            ws.set_adding(false);
            ws.set_naming(0);
            let then = menus().borrow_mut().prompt.take();
            if let Some(then) = then {
                then(&ws, text);
            }
        });
    }
    {
        let weak = ws.as_weak();
        // The message's button says Undo, or Redo right after an Undo.
        ws.on_undo(move || {
            let Some(ws) = weak.upgrade() else { return };
            if ws.get_undo_label() == "Redo" { redo_step(&ws) } else { undo_step(&ws) }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_theme_other_clicked({
            let weak = weak.clone();
            move || {
                let Some(ws) = weak.upgrade() else { return };
                ws.set_theme_title("".into());
                let then = {
                    let rc = menus();
                    let mut m = rc.borrow_mut();
                    m.theme_paths.clear();
                    m.theme.take()
                };
                if let Some(then) = then {
                    then(&ws, String::new());
                }
            }
        });
        ws.on_theme_done(move |ok| {
            let Some(ws) = weak.upgrade() else { return };
            let pick = ws.get_theme_pick();
            ws.set_theme_title("".into());
            let (then, paths) = {
                let rc = menus();
                let mut m = rc.borrow_mut();
                (m.theme.take(), std::mem::take(&mut m.theme_paths))
            };
            if let (true, Some(then), Some(path)) = (ok, then, paths.get(pick.max(0) as usize).filter(|_| pick >= 0)) {
                then(&ws, path.clone());
            }
        });
    }
}

/// Right-click a theme in the picker: Remove (asks first).
pub(super) fn wire_template_menu(ui: &Ui, ws: &Workspace) {
    let (ui, weak) = (ui.clone(), ws.as_weak());
    ws.on_theme_menu(move |i, x, y| {
        let Some(ws) = weak.upgrade() else { return };
        let Some(card) = ws.get_themes().row_data(i.max(0) as usize) else { return };
        let (name, path) = (card.name.to_string(), card.path.to_string());
        let ui = ui.clone();
        open_menu(&ws, x, y, vec![item("Remove", move |ws: &Workspace| {
            ask(ws, &format!("Remove the template “{name}”?"), "Remove", move |ws| match ui.native_template_hide(&path) {
                Ok(()) => {
                    // Off the picker too.
                    let model = ws.get_themes();
                    let cards: Vec<ThemeCard> = model.iter().filter(|c| c.path.as_str() != path).collect();
                    menus().borrow_mut().theme_paths.retain(|p| *p != path);
                    ws.set_theme_pick(-1);
                    ws.set_themes(ModelRc::new(VecModel::from(cards)));
                }
                Err(e) => super::fail(ws, e.to_string()),
            });
        })]);
    });
}
/// Earlier Versions: the presentation's kept versions, newest first; picking one asks, then
/// puts it back (the current one is kept as a version too).
pub(super) fn versions_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, x: f32, y: f32) {
    let (_, _, versions) = match ui.native_versions(src) {
        Ok(v) => v,
        Err(e) => return super::fail(ws, e.to_string()),
    };
    if versions.is_empty() {
        return ws.set_status("No earlier versions yet. Church Show keeps one every few minutes while you change a presentation.".into());
    }
    let mut items = vec![("#Earlier versions".to_string(), None)];
    for (path, t) in versions.into_iter().take(20) {
        let label = crate::versions::when(t);
        let (ui, state, src) = (ui.clone(), state.clone(), src.to_string());
        items.push(item(&label.clone(), move |ws: &Workspace| {
            let (ui, state, src, path, label) = (ui.clone(), state.clone(), src.clone(), path.clone(), label.clone());
            ask(ws, &format!("Go back to the version from {label}? What's there now is kept as an earlier version."), "Go Back", move |ws| {
                let editing = ws.get_editing();
                if editing {
                    ws.invoke_ed_done();
                    // Done couldn't save: going back now would lose that change.
                    if ws.get_editing() {
                        return;
                    }
                }
                match ui.native_restore_version(&src, &path) {
                    Ok(()) => {
                        fill(&ui, ws, &state, true);
                        load_slides(&ui, ws, &state, &src, "");
                        if editing {
                            ws.invoke_edit();
                        }
                        ws.set_status(format!("Back to the version from {label}").into());
                    }
                    Err(e) => super::fail(ws, e.to_string()),
                }
            });
        }));
    }
    open_menu(ws, x, y, items);
}

/// Apply Template… to one presentation (a picker, then every slide takes it).
pub(super) fn apply_template_to(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, path: String, name: String, src: String) {
    let (ui1, state1) = (ui.clone(), state.clone());
    pick_template(ui, ws, &format!("Apply a template to “{name}”"), "Every slide takes the template's look — background, text position, font, size and color. The words stay the same. A backup of the current version is kept.", "Apply", &[], move |ws, theme| {
        // Its slides can be in sections of their own: every one takes the template.
        let files = if src == format!("file:{path}") { ui1.native_presentation_files(&src) } else { vec![format!("file:{path}")] };
        let done = files.iter().try_fold(0, |n, f| {
            let changed = ui1.native_template_apply(&path_of(f), &theme)?;
            ui1.invalidate(f);
            anyhow::Ok(n + changed)
        });
        match done {
            Ok(n) => {
                ui1.invalidate(&src);
                fill(&ui1, ws, &state1, true);
                ws.set_status(format!("Template applied to {n} slide{}", if n == 1 { "" } else { "s" }).into());
            }
            Err(e) => super::fail(ws, e.to_string()),
        }
    });
}

/// New presentation…: a theme (or Blank), a name, then it opens in Edit.
pub(super) fn new_presentation(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let (ui, state) = (ui.clone(), state.clone());
    let ui0 = ui.clone();
    pick_template(&ui0, ws, "New presentation", "Pick a template to start from, or Blank.", "Next", &[("Blank", "")], move |ws, theme| {
        prompt(ws, "Name for the new presentation:", "New Presentation", move |ws, name| {
            match ui.native_pres_blank(&name, Some(theme.as_str()).filter(|t| !t.is_empty())) {
                Ok(p) => {
                    let src = format!("file:{}", p.display());
                    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name);
                    fill(&ui, ws, &state, false);
                    load_slides(&ui, ws, &state, &src, &stem);
                    ws.invoke_edit();
                }
                Err(e) => super::fail(ws, e.to_string()),
            }
        });
    });
}

pub(super) fn entry_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str) -> Vec<(String, Option<Then>)> {
    // The section of a presentation that has no list yet: its menu changes the list made now.
    if src.starts_with("pres:") {
        return match super::presentations::section_of_row(ui, src) {
            Ok(row) => super::services::section_menu(ui, ws, state, &row),
            Err(e) => {
                super::fail(ws, e.to_string());
                vec![]
            }
        };
    }
    let (service, section) = super::services::split(src);
    if let Some(section) = section.filter(|_| service.starts_with("op:")) {
        let mut items = teams::section_actions(ui, service, section);
        if !teams::row_access(service).0 {
            items.extend(super::services::section_menu(ui, ws, state, src));
        } else {
            items.extend(super::services::section_menu(ui, ws, state, src).into_iter()
                .filter(|(label, _)| label == "Start This Section's Lanes"));
        }
        return items;
    }
    let (team_read_only, _) = teams::row_access(src);
    if team_read_only {
        return teams::service_actions(ui, src);
    }
    // Several presentations picked (and this is one of them).
    let picks = state.borrow().lib_picks.clone();
    if picks.len() > 1 && picks.iter().any(|p| p == src) {
        if src.starts_with("op:") && picks.iter().all(|p| p.strip_prefix("op:").is_some_and(|id| {
            crate::teams::team_of(id).is_none() || crate::teams::capabilities(id).can_delete
        })) {
            // Several playlists picked: delete them together.
            let names: Vec<String> = picks.iter().filter_map(|p| p.strip_prefix("op:").map(str::to_string)).collect();
            let n = names.len();
            let (ui, state) = (ui.clone(), state.clone());
            return vec![item(&format!("Delete {n} Playlists"), move |ws: &Workspace| {
                let (ui, state, names) = (ui.clone(), state.clone(), names.clone());
                let live = if on_the_screens(&ui.native_state(), &names) { "One of these is on the screens now. If you delete it, the screens go blank.\n" } else { "" };
                ask(ws, &format!("{live}Delete {n} playlists?"), "Delete", move |ws| {
                    for l in &names {
                        if let Err(e) = ui.native_playlist_change("delete", serde_json::json!({ "playlist": l })) {
                            super::fail(ws, e.to_string());
                        }
                    }
                    {
                        let mut st = state.borrow_mut();
                        st.lib_picks.clear();
                        st.lib_anchor = None;
                        if st.current.as_deref().is_some_and(|c| names.iter().any(|l| c == format!("op:{l}"))) {
                            st.current = None;
                        }
                    }
                    fill(&ui, ws, &state, true);
                });
            })];
        }
        if picks.iter().all(|p| p.strip_prefix("file:").is_some_and(|path| {
            !crate::teams::is_cache_path(std::path::Path::new(path))
        })) {
            return many_presentations_menu(ui, ws, state, picks);
        }
    }
    let Some(e) = ws.get_entries().iter().find(|e| e.src.as_str() == src && (e.kind == 1 || e.kind == 2)) else {
        return vec![];
    };
    let name = e.name.to_string();
    let src = src.to_string();
    if e.kind == 1 {
        // `key` finds the list (its id); `name` is the label shown.
        let key = src.strip_prefix("op:").unwrap_or_default().to_string();
        let can_delete = crate::teams::team_of(&key).is_none() || crate::teams::capabilities(&key).can_delete;
        let stored = crate::oplist::find(&key);
        let what = if stored.as_ref().is_some_and(|l| l.is_service()) { "service" } else { "playlist" };
        let (ui1, state1, ui2, state2) = (ui.clone(), state.clone(), ui.clone(), state.clone());
        let (l2, label) = (key.clone(), name.clone());
        let old_name = stored.as_ref().map(|l| l.name.clone()).unwrap_or_default();
        let mut out = Vec::new();
        out.push(item(&format!("Rename…\t{}", super::keys::show("F2")), move |ws: &Workspace| {
            let key = key.clone();
            prompt(ws, &format!("Rename {what}:"), &old_name.clone(), move |ws, new| {
                super::services::recorded(&ui1, ws, &state1, &format!("op:{key}"), &format!("Renamed to “{new}”"), || {
                    ui1.native_playlist_change("rename", serde_json::json!({ "playlist": key, "name": new }))?;
                    fill(&ui1, ws, &state1, true);
                    Ok(())
                });
            });
        }));
        if let Some(l) = stored.filter(|l| l.is_dated()) {
            {
                let id = l.id.clone();
                out.push(item("Date and Time…", move |ws: &Workspace| super::panels::open_service_when(ws, &id)));
            }
            {
                let (ui, state, src) = (ui.clone(), state.clone(), src.clone());
                out.push(item("Add Section…", move |ws: &Workspace| super::services::add_section(&ui, ws, &state, &src)));
            }
            out.push(line());
            let copy = |label: &str, date: Option<String>, name: String| {
                let (ui, state, id) = (ui.clone(), state.clone(), l.id.clone());
                item(label, move |ws: &Workspace| match super::drops::copy_service(&ui, &id, date.as_deref(), &name) {
                    Ok(new) => {
                        fill(&ui, ws, &state, true);
                        load_slides(&ui, ws, &state, &format!("op:{new}"), "");
                        ws.set_status(format!("Copied to {}", pl_label(&new)).into());
                    }
                    Err(e) => super::fail(ws, e.to_string()),
                })
            };
            out.push(copy("Duplicate", l.date.clone(), format!("{} (copy)", l.name)));
            // The same order a week later.
            out.push(copy("Copy to Next Week", l.date.as_deref().and_then(crate::oplist::next_week), l.name.clone()));
        }
        let team = teams::service_actions(ui, &src);
        if !team.is_empty() {
            out.push(line());
            out.extend(team);
        }
        if can_delete {
            out.push(line());
            let what2 = what;
            out.push(
                item(if what == "service" { "Delete Service" } else { "Delete Playlist" }, move |ws: &Workspace| {
                    let l3 = l2.clone();
                    let live = on_the_screens(&ui2.native_state(), std::slice::from_ref(&l3));
                    let text = if live {
                        format!("“{label}” is on the screens now. If you delete it, the screens go blank.\nDelete the {what2} “{label}”? The presentations in it are not deleted.")
                    } else {
                        format!("Delete the {what2} “{label}”? The presentations in it are not deleted.")
                    };
                    let (ui2, state2) = (ui2.clone(), state2.clone());
                    ask(ws, &text, "Delete", move |ws| {
                        match ui2.native_playlist_change("delete", serde_json::json!({ "playlist": l3 })) {
                            Ok(()) => {
                                if state2.borrow().current.as_deref() == Some(&format!("op:{l3}")) {
                                    state2.borrow_mut().current = None;
                                }
                                fill(&ui2, ws, &state2, true);
                            }
                            Err(e) => super::fail(ws, e.to_string()),
                        }
                    });
                }),
            );
        }
        return out;
    }
    // A presentation.
    let path = path_of(&src);
    if crate::teams::is_cache_path(std::path::Path::new(&path)) {
        if !e.own {
            return vec![];
        }
        let (ui, state) = (ui.clone(), state.clone());
        return vec![item("Edit", move |ws| {
            load_slides(&ui, ws, &state, &src, &name);
            ws.invoke_edit();
        })];
    }
    let own = e.own;
    let mut items = Vec::new();
    items.push(export_item(ui, &src));
    items.push(line());
    items.push(super::submenu::screens_parent(ui, state, super::submenu::Target::Source(src.clone()), &name));
    if own {
        let (ui1, state1, p1, n1, s1) = (ui.clone(), state.clone(), path.clone(), name.clone(), src.clone());
        items.push(item("Apply Template…", move |ws: &Workspace| apply_template_to(&ui1, ws, &state1, p1, n1, s1)));
        let (ui1, state1, s1) = (ui.clone(), state.clone(), src.clone());
        items.push(item("Add Section…", move |ws: &Workspace| {
            let list = super::presentations::sectioned(&ui1, &s1).unwrap_or(s1);
            super::services::add_section(&ui1, ws, &state1, &list);
        }));
    }
    items.push(line());
    {
        let (n1, s1) = (name.clone(), super::presentations::sectioned(ui, &src).unwrap_or_else(|| src.clone()));
        items.push(places::add_menu(state, "Add to Service", true, places::putting(ui, state, vec![(n1, s1)])));
    }
    items.push(add_to_quick_actions(ui, &name, &src));
    if own {
        let (ui1, state1, s1, n1) = (ui.clone(), state.clone(), src.clone(), name.clone());
        items.push(item("Edit", move |ws: &Workspace| {
            load_slides(&ui1, ws, &state1, &s1, &n1);
            ws.invoke_edit();
        }));
    }
    {
        let p1 = path.clone();
        items.push(item(crate::menu::FILE_BROWSER, move |_: &Workspace| churchshow::platform::reveal(std::path::Path::new(&p1))));
    }
    if own {
        items.push(line());
        let (ui1, state1, p1, n1, s1) = (ui.clone(), state.clone(), path.clone(), name.clone(), src.clone());
        // Remove only hides it from the library (the file stays): no question, Undo instead.
        items.push(item("Remove\tCtrl+Delete", move |ws: &Workspace| remove_presentation(&ui1, ws, &state1, &p1, &n1, &s1)));
    }
    items
}

/// Remove: takes a presentation out of the library (the file stays), with Undo and Redo.
pub(super) fn remove_presentation(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, path: &str, name: &str, src: &str) {
    match ui.native_pres_remove(path) {
        Ok(()) => {
            let was_shown = super::presentations::shown(state).as_deref() == Some(src);
            if was_shown {
                state.borrow_mut().current = None;
            }
            fill(ui, ws, state, was_shown);
            let (ui1, state1, p1, n1, s1) = (ui.clone(), state.clone(), path.to_string(), name.to_string(), src.to_string());
            let (ui2, state2, p2, n2, s2) = (ui.clone(), state.clone(), path.to_string(), name.to_string(), src.to_string());
            with_undo(
                ws,
                &format!("Removed “{name}”"),
                move |ws| match ui1.native_pres_unremove(&p1) {
                    Ok(()) => {
                        fill(&ui1, ws, &state1, false);
                        if was_shown {
                            load_slides(&ui1, ws, &state1, &s1, &n1);
                        }
                        ws.set_status(format!("“{n1}” is back").into());
                    }
                    Err(e) => super::fail(ws, e.to_string()),
                },
                move |ws| match ui2.native_pres_remove(&p2) {
                    Ok(()) => {
                        if super::presentations::shown(&state2).as_deref() == Some(s2.as_str()) {
                            state2.borrow_mut().current = None;
                        }
                        fill(&ui2, ws, &state2, was_shown);
                        ws.set_status(format!("Removed “{n2}” again").into());
                    }
                    Err(e) => super::fail(ws, e.to_string()),
                },
            );
        }
        Err(e) => super::fail(ws, e.to_string()),
    }
}

pub(super) fn playlist_item_index(stored: &[serde_json::Value], slides: &[crate::deck::Slide], chosen: &crate::deck::Slide) -> Option<usize> {
    // A team item by its id; an item from the Planner in a personal service carries it as "planner_item_id".
    if let Some(id) = &chosen.team_item_id
        && let Some(k) = stored.iter().position(|entry| [crate::teams::ITEM_ID, "planner_item_id"].iter().any(|key| entry[*key].as_str() == Some(id.as_str())))
    {
        return Some(k);
    }
    // Old playlists locate each occurrence by source because some items produce no slides.
    let mut seen = HashSet::new();
    let nth = slides.iter().filter(|slide| slide.source == chosen.source && seen.insert(slide.item))
        .position(|slide| slide.item == chosen.item)?;
    stored.iter().enumerate()
        .filter(|(_, entry)| entry["src"].as_str() == Some(chosen.source.as_str()))
        .nth(nth).map(|(index, _)| index)
}

fn slide_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, i: usize, x: f32, y: f32, group: bool) -> Vec<(String, Option<Then>)> {
    let Some(src) = state.borrow().current.clone() else { return vec![] };
    let Ok((_, items_names, slides)) = ui.native_deck(&src) else { return vec![] };
    let Some(slide) = slides.get(i) else { return vec![] };
    let read_only = teams::row_access(&src).0;
    let team_asset = src.strip_prefix("file:")
        .is_some_and(|path| crate::teams::is_cache_path(std::path::Path::new(path)));
    let mut team_actions = slide.team_item_id.as_deref()
        .map_or_else(Vec::new, |id| teams::item_actions(ui, &src, id));
    // Several slides picked (and this is one of them).
    let picks: Vec<usize> = state.borrow().slide_picks.iter().copied().collect();
    if !group && !read_only && !team_asset && picks.len() > 1 && picks.contains(&i) {
        team_actions.extend(many_slides_menu(ui, ws, state, &src, &slides, picks));
        return team_actions;
    }
    let cue = slide.uuid.clone();
    if let Some(list) = src.strip_prefix("op:") {
        // A playlist item.
        let list = list.to_string();
        let item_name = items_names.get(slide.item).cloned().unwrap_or_default();
        let lib = ui.native_library();
        let stored = super::playlists::listed_items(&lib, &list);
        if read_only {
            return team_actions;
        }
        let Some(k) = playlist_item_index(&stored, &slides, slide) else { return team_actions };
        let entry = stored[k].clone();
        let item_src = entry["src"].as_str().unwrap_or("").to_string();
        let typed = crate::oplist::find(&list).unwrap_or_default();
        if typed.is_dated() {
            let group_of = GroupMenu { list: typed, k, card: i, slide, slides: &slides, name: item_name, src: item_src };
            let rows = service_item_menu(ui, state, &group_of, group, x, y);
            if !team_actions.is_empty() {
                team_actions.push(line());
            }
            team_actions.extend(rows);
            return team_actions;
        }
        let change = {
            let (ui, state, list, name) = (ui.clone(), state.clone(), list.clone(), item_name.clone());
            move |what: &'static str, extra: serde_json::Value| {
                let (ui, state, list) = (ui.clone(), state.clone(), list.clone());
                let label = format!("{} “{name}”", match what { "remove" => "Removed", "update" => "Changed", _ => "Moved" });
                move |ws: &Workspace| {
                    let mut req = serde_json::json!({ "playlist": list, "index": k });
                    if let (Some(r), Some(e)) = (req.as_object_mut(), extra.as_object()) {
                        r.extend(e.clone());
                    }
                    super::services::recorded(&ui, ws, &state, &format!("op:{list}"), &label, || {
                        ui.native_playlist_change(what, req)?;
                        ui.invalidate(&format!("op:{list}"));
                        fill(&ui, ws, &state, true);
                        Ok(())
                    });
                }
            }
        };
        let mut out = Vec::new();
        // The group's own name here, typed over in its header (the library keeps its name).
        let head = slide.item;
        let first = slides.iter().position(|s| s.item == head).unwrap_or(i) as i32;
        // Groups have a header (where the name is typed) only in a list with sections.
        if stored.iter().any(|e| e["src"].as_str().is_some_and(|s| s.starts_with("section:"))) {
            out.push(item("Rename Group…", move |ws: &Workspace| ws.set_renaming_head(first)));
        }
        let service = typed.is_service();
        let in_place = typed.edits_in_place(&item_src);
        let song = item_src.starts_with("song:");
        // In a service a song's slides are edited as its look (below).
        if slide.scene.is_some() && !(service && song) && (!item_src.starts_with("media:") || service_clips::edits_clips(&list)) {
            let (ui1, state1) = (ui.clone(), state.clone());
            let label = if item_src.starts_with("trivia:") { "Trivia Options…" } else { "Edit Slide Without Showing" };
            out.push(item(label, move |ws: &Workspace| edit_playlist_slide(&ui1, ws, &state1, i)));
        }
        // A song's or presentation's own look in a service: one slide sets the look of all of them.
        if service && (song || service_clips::is_presentation(&item_src)) {
            let (ui1, state1) = (ui.clone(), state.clone());
            out.push(item("Edit Look…", move |ws: &Workspace| edit_slide_as(&ui1, ws, &state1, i, SlideEdit::Look)));
        }
        // In a service, Edit Slide works on the service's own copy; this reaches the original.
        if service && item_src.starts_with("file:") && item_src.to_ascii_lowercase().ends_with(".bcog") && !in_place && !ui.native_is_service_clip(std::path::Path::new(&path_of(&item_src))) {
            let (ui1, state1) = (ui.clone(), state.clone());
            out.push(item("Edit Library Presentation", move |ws: &Workspace| edit_slide_as(&ui1, ws, &state1, i, SlideEdit::Original)));
        }
        if let Some(j) = item_src.strip_prefix("song:").filter(|_| service) {
            let (ui1, state1) = (ui.clone(), state.clone());
            out.push(item("Edit Lyrics…", move |ws: &Workspace| edit_slide_as(&ui1, ws, &state1, i, SlideEdit::Original)));
            // Back to the look songs have in Lyrics (the look's file stays, as an unused service clip).
            let style = super::panels::lyrics_style(ui);
            if let Ok(mut spec) = serde_json::from_str::<crate::deck::SongSpec>(j)
                && spec.template.as_deref().is_some_and(|t| Some(t) != style.as_deref())
                && let Ok(json) = serde_json::to_string(&{ spec.template = style.clone(); spec })
            {
                let name = entry["name"].as_str().unwrap_or_default().to_string();
                out.push(item("Use Default Look", change("update", serde_json::json!({ "name": name, "src": format!("song:{json}") }))));
            }
        }
        if service && entry["template"].as_str().is_some() && !song {
            let (ui1, state1, src1) = (ui.clone(), state.clone(), format!("op:{list}"));
            out.push(item("Use Default Look", move |ws: &Workspace| {
                super::services::change(&ui1, ws, &state1, &src1, "Back to the default look", |l| l.set_item_template(k, None));
            }));
        }
        // In a presentation's own list its slides are changed one by one, as in the plain presentation.
        if in_place {
            if !out.is_empty() {
                out.push(line());
            }
            let count = slides.iter().filter(|s| s.item == slide.item).count();
            let at = slides[..i].iter().filter(|s| s.item == slide.item).count();
            out.extend(own_slide_items(ui, state, &item_src, &item_name, &cue, at, count, true));
        }
        if item_src.starts_with("file:") {
            out.push(export_item(ui, &item_src));
        }
        if !out.is_empty() {
            out.push(line());
        }
        // A service has one routing model: the screen tabs over its sections. Only playlists keep Screens.
        if !crate::oplist::find(&list).is_some_and(|l| l.is_service()) {
            out.push(super::submenu::screens_parent(ui, state, super::submenu::Target::Item { list: list.clone(), k }, &item_name));
        }
        if slide.scene.is_some() {
            out.extend(background_menu(ui, state, &list, k, entry["background"].as_str().is_some()));
        }
        out.extend(super::services::item_loop_menu(ui, state, &list, k));
        out.extend(super::services::item_stage_menu(ui, state, &list, k));
        if item_src.starts_with("scripture:") {
            let (n1, l1) = (item_name.clone(), list.clone());
            out.push(item("Scripture Display…", move |ws: &Workspace| {
                ws.set_route_src(format!("item:{l1}:{k}").into());
                ws.set_route_name(n1.as_str().into());
                ws.invoke_open_pop("verses".into(), x, y);
            }));
        }
        out.push(line());
        out.push(item("Move Up", change("move", serde_json::json!({ "delta": -1 }))));
        out.push(item("Move Down", change("move", serde_json::json!({ "delta": 1 }))));
        // A service's sections: move the item to the end of another one.
        // By key: two sections may share a name (Worship before and after the message).
        let sections = typed.sections();
        let here = sections.iter().find(|s| s.items.contains(&k)).map(|s| s.key());
        for s in sections.iter().filter(|s| s.at.is_some() && Some(s.key()) != here) {
            out.push(item(&format!("Move to {}", s.name), change("to_section", serde_json::json!({ "name": s.key() }))));
        }
        out.push(line());
        out.push(item(if typed.presentation().is_some() { "Remove from Presentation" } else { "Remove from Playlist" }, change("remove", serde_json::json!({}))));
        team_actions.extend(out);
        return team_actions;
    }
    if read_only {
        return vec![];
    }
    let own = src.starts_with("file:") && src.to_ascii_lowercase().ends_with(".bcog");
    let mut out = Vec::new();
    if !team_asset && super::service_clips::is_presentation(&src) {
        out.push(super::service_clips::add_menu(ui, state, &src, vec![i]));
        out.push(line());
    }
    if own {
        // Opens it in Edit; the screens keep what they show.
        let (ui1, state1, s1, c1) = (ui.clone(), state.clone(), src.clone(), cue.clone());
        out.push(item("Edit Slide Without Showing", move |ws: &Workspace| super::open_editor(&ui1, ws, &state1, &s1, i, Some(c1.clone()))));
    }
    if own {
        out.extend(own_slide_items(ui, state, &src, ws.get_title_text().as_str(), &cue, i, slides.len(), false));
    } else if !team_asset {
        out.push(save_template_item(ui, &src, ws.get_title_text().as_str(), &cue));
    }
    out
}

/// Save Slide as Template….
fn save_template_item(ui: &Ui, src: &str, title: &str, cue: &str) -> (String, Option<Then>) {
    let (ui1, s1, c1, title) = (ui.clone(), src.to_string(), cue.to_string(), title.to_string());
    item("Save Slide as Template…", move |ws: &Workspace| {
        prompt(ws, "Name for this template:", &title, move |ws, name| match ui1.native_template_save(&s1, &c1, &name) {
            Ok(p) => ws.set_status(format!("Saved template “{}”", p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name)).into()),
            Err(e) => super::fail(ws, e.to_string()),
        });
    })
}

/// The changes to one slide of a Church Show presentation (`src`): slide `i` of `count`, with id `cue`. `listed`: it's
/// a group in the presentation's own list, which has a background of its own too.
#[allow(clippy::too_many_arguments)]
fn own_slide_items(ui: &Ui, state: &Rc<RefCell<State>>, src: &str, title: &str, cue: &str, i: usize, count: usize, listed: bool) -> Vec<(String, Option<Then>)> {
    let (src, title, cue) = (src.to_string(), title.to_string(), cue.to_string());
    let mut out = Vec::new();
    let (ui1, state1, s1, c1) = (ui.clone(), state.clone(), src.clone(), cue.clone());
    out.push(item(&format!("Duplicate Slide\t{}", super::keys::show("Ctrl+D")), move |ws: &Workspace| slides_op(&ui1, ws, &state1, &s1, "duplicate", &c1)));
    let (ui2, state2, s2, c2) = (ui.clone(), state.clone(), src.clone(), cue.clone());
    let title2 = title.clone();
    out.push(item("Delete Slide", move |ws: &Workspace| {
        if count <= 1 {
            return ws.set_status(if listed { super::keys::LAST_IN_GROUP } else { "A presentation needs at least one slide." }.into());
        }
        let (ui2, state2, s2, c2) = (ui2.clone(), state2.clone(), s2.clone(), c2.clone());
        ask(ws, &format!("Delete slide {} from “{title2}”?", i + 1), "Delete", move |ws| slides_op(&ui2, ws, &state2, &s2, "delete", &c2));
    }));
    out.push(line());
    out.push(save_template_item(ui, &src, &title, &cue));
    let (ui1, state1, s1, c1) = (ui.clone(), state.clone(), src.clone(), cue.clone());
    out.push(item(if listed { "Set Slide Background…" } else { "Set Background…" }, move |ws: &Workspace| {
        let (ui1, state1, s1, c1) = (ui1.clone(), state1.clone(), s1.clone(), c1.clone());
        choose_background(&ui1.clone(), ws, move |ws, path| match ui1.native_pres_media_at(&path_of(&s1), &path, Some(&c1)) {
            Ok(()) => {
                ui1.invalidate(&s1);
                fill(&ui1, ws, &state1, true);
            }
            Err(e) => super::fail(ws, e.to_string()),
        });
    }));
    let has_background = ui.native_deck(&src).is_ok_and(|(_, _, deck)| deck.iter().any(|s| {
        s.uuid == cue && !s.text.trim().is_empty() && s.media.as_ref().is_some_and(|m| m.kind != churchshow::media::MediaKind::Audio)
    }));
    if has_background {
        let (ui1, state1, s1, c1) = (ui.clone(), state.clone(), src.clone(), cue.clone());
        out.push(item(if listed { "Remove Slide Background" } else { "Remove Background" }, move |ws: &Workspace| remove_slide_background(&ui1, ws, &state1, &s1, &c1)));
    }
    let (ui1, state1, s1, title) = (ui.clone(), state.clone(), src.clone(), title.clone());
    out.push(item("Apply Template to Presentation…", move |ws: &Workspace| {
        let ui0 = ui1.clone();
        let p1 = path_of(&s1);
        pick_template(&ui0, ws, &format!("Apply a template to “{title}”"), "Every slide takes the template's look — background, text position, font, size and color. The words stay the same. A backup of the current version is kept.", "Apply", &[], move |ws, theme| {
            match ui1.native_template_apply(&p1, &theme) {
                Ok(n) => {
                    ui1.invalidate(&s1);
                    fill(&ui1, ws, &state1, true);
                    ws.set_status(format!("Template applied to {n} slide{}", if n == 1 { "" } else { "s" }).into());
                }
                Err(e) => super::fail(ws, e.to_string()),
            }
        });
    }));
    out
}

/// Duplicates or deletes a slide of the presentation shown (saved at once, like the regular workspace).
fn slides_op(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, what: &str, cue: &str) {
    let result = ui
        .native_edit_open_saved(src)
        .and_then(|_| ui.native_edit_change(what, serde_json::json!({ "cue": cue, "element": 0 })))
        .and_then(|_| ui.native_edit_save());
    match result {
        Ok(()) => {
            ui.invalidate(src);
            let name = ws.get_title_text().to_string();
            // The slide can be in the presentation's own list, which is what's shown.
            let shown = state.borrow().current.clone().unwrap_or_else(|| src.to_string());
            load_slides(ui, ws, state, &shown, &name);
        }
        Err(e) => super::fail(ws, e.to_string()),
    }
    let _ = Ev::Routes;
}

/// Takes the picture or video off slide `cue` of the presentation `src`. Undo puts it back.
fn remove_slide_background(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, cue: &str) {
    let path = path_of(src);
    let (before, after) = match ui.native_pres_change(&path, |doc| super::drops::clear_slide_background(doc, cue)) {
        Ok((before, after, _)) => (before, after),
        Err(e) => return super::fail(ws, e.to_string()),
    };
    let show = {
        let (ui, state, src) = (ui.clone(), state.clone(), src.to_string());
        move |ws: &Workspace| {
            ui.invalidate(&src);
            fill(&ui, ws, &state, true);
        }
    };
    let put = |to: churchshow::doc::Doc, expect: churchshow::doc::Doc| {
        let (ui, path, show) = (ui.clone(), path.clone(), show.clone());
        move |ws: &Workspace| -> anyhow::Result<()> {
            ui.native_pres_replace(&path, &to, &expect)?;
            show(ws);
            Ok(())
        }
    };
    show(ws);
    with_undo_result(ws, "Removed the slide's background", put(before.clone(), after.clone()), put(after, before));
}

/// How a slide of a playlist or service is edited.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SlideEdit {
    /// Edit / Edit Slide: in a service, an editable copy for that service (a service clip) of a
    /// presentation, Bible passage or picture; in a playlist, the presentation itself.
    Copy,
    /// Edit Library Presentation (the presentation itself, which every service using it shows),
    /// or Edit Lyrics… (a song in the song library).
    Original,
    /// Edit Look… (and Edit on a song in a service): the item's own look, one slide that sets the look
    /// of all its slides.
    Look,
}

pub(super) fn edit_playlist_slide(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, i: usize) {
    edit_slide_as(ui, ws, state, i, SlideEdit::Copy)
}

/// Item `k` of a list as it's stored now.
fn stored_item(ui: &Ui, list: &str, k: usize) -> serde_json::Value {
    super::playlists::listed_items(&ui.native_library(), list).get(k).cloned().unwrap_or_default()
}

/// The template a stored item (a song or a presentation) has of its own.
fn item_look(item: &serde_json::Value) -> Option<String> {
    match item["src"].as_str().and_then(|s| s.strip_prefix("song:")) {
        Some(json) => serde_json::from_str::<crate::deck::SongSpec>(json).ok().and_then(|s| s.template),
        None => item["template"].as_str().map(str::to_string),
    }
}

pub(super) fn edit_slide_as(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, i: usize, how: SlideEdit) {
    let Some(src) = state.borrow().current.clone() else { return };
    let Some(list) = src.strip_prefix("op:").map(str::to_string) else { return };
    let Ok((_, _, slides)) = ui.native_deck(&src) else { return };
    let i = if i < slides.len() { i } else { 0 };
    let Some(slide) = slides.get(i).cloned() else { return ws.set_status("There are no slides here yet.".into()) };
    let stored = super::playlists::listed_items(&ui.native_library(), &list);
    let nth = {
        let mut seen = HashSet::new();
        slides.iter().filter(|s| s.source == slide.source && seen.insert(s.item)).position(|s| s.item == slide.item).unwrap_or(0)
    };
    let Some((k, it)) = stored.iter().enumerate().filter(|(_, e)| e["src"].as_str() == Some(slide.source.as_str())).nth(nth).map(|(k, e)| (k, e.clone())) else {
        return ws.set_status("This item has changed. Select it again, then try once more.".into());
    };
    // Which of the item's own slides (counted from the slide picked, not by id: the same
    // presentation can be in the playlist twice).
    let local = slides[..i].iter().filter(|s| s.item == slide.item).count();
    let item_src = it["src"].as_str().unwrap_or_default().to_string();
    let name = it["name"].as_str().unwrap_or_default().to_string();
    // Uses `new_src` for the playlist item (when it changed), then opens it.
    let open = {
        let (ui, state, list, item_src, name, cue) = (ui.clone(), state.clone(), list.clone(), item_src.clone(), name.clone(), slide.uuid.clone());
        move |ws: &Workspace, new_src: String| {
            if new_src != item_src {
                let made = super::services::recorded(&ui, ws, &state, &format!("op:{list}"), &format!("Made this service's own copy of “{name}”"), || {
                    ui.native_playlist_change("update", serde_json::json!({ "playlist": list, "index": k, "name": name, "src": new_src }))?;
                    fill(&ui, ws, &state, false);
                    Ok(())
                });
                if !made {
                    return;
                }
                // A team's service keeps its own copy of the file: that one is edited, not the one just made.
                let Some(kept) = stored_item(&ui, &list, k)["src"].as_str().map(str::to_string) else {
                    return super::fail(ws, format!("“{name}” is no longer in this service. Open the service again."));
                };
                service_clips::drop_spare(&new_src, &kept);
                return super::open_editor(&ui, ws, &state, &kept, local, None);
            }
            super::open_editor(&ui, ws, &state, &new_src, local, Some(cue));
        }
    };
    // In a service (not a team's, whose items come from the team library), slides are edited on
    // the service's own copy: the library presentation and the Bible stay as they are.
    if how == SlideEdit::Copy && EditKind::of(&item_src) == EditKind::Clip && service_clips::edits_clips(&list) {
        if item_src.strip_prefix("file:").is_some_and(|p| service_clips::edits_as_is(ui, p)) {
            return open(ws, item_src);
        }
        return match super::presentations::editable(ui, &list, &item_src, &name) {
            Ok((clip, new)) => {
                if new {
                    ws.set_status(format!("Editing this service's own copy of “{name}”. The original doesn't change.").into());
                }
                open(ws, clip)
            }
            Err(e) => super::fail(ws, format!("Can't edit “{name}”: {e}")),
        };
    }
    if item_src.starts_with("media:") {
        return ws.set_status("Pictures and videos in a playlist have no slides to edit.".into());
    }
    // In a service, a song's slides (Edit, Edit Look…) and a presentation's (Edit Look…) are edited as its
    // own look: one slide sets the font, size, placement and background of all of them, and the words still
    // come from the song or presentation. A team service's look goes to the team with the service.
    let service = crate::oplist::find(&list).is_some_and(|l| l.is_service());
    let song = item_src.starts_with("song:");
    if service && (how == SlideEdit::Look || (how == SlideEdit::Copy && song)) {
        if let Some(look) = item_look(&it).filter(|t| ui.native_is_service_clip(std::path::Path::new(t)) && service_clips::edits_as_is(ui, t)) {
            let look = format!("file:{look}");
            if ui.native_edit_open(&look).is_ok() {
                ui.native_edit_sample(&item_src, local);
            }
            return super::open_editor(ui, ws, state, &look, 0, None);
        }
        let path = match ui.native_look_of(&item_src, &name, local) {
            Ok(path) => path,
            Err(e) => return super::fail(ws, format!("Can't edit the look of “{name}”: {e}")),
        };
        let look = path.display().to_string();
        let saved = if let Some(j) = item_src.strip_prefix("song:") {
            let mut spec: crate::deck::SongSpec = match serde_json::from_str(j) { Ok(s) => s, Err(_) => return super::fail(ws, "This song item can't be read. Remove it and add the song again.") };
            spec.template = Some(look.clone());
            serde_json::to_string(&spec).map_err(anyhow::Error::from)
                .and_then(|json| ui.native_playlist_change("update", serde_json::json!({ "playlist": list, "index": k, "name": name, "src": format!("song:{json}") })))
        } else {
            ui.native_service_change(&list, |l| l.set_item_template(k, Some(&look)))
        };
        if let Err(e) = saved {
            let _ = std::fs::remove_file(&path);
            return super::fail(ws, e.to_string());
        }
        ui.invalidate(&format!("op:{list}"));
        fill(ui, ws, state, false);
        // A team's service keeps its own copy of the look: that one is edited.
        let kept = item_look(&stored_item(ui, &list, k)).unwrap_or_else(|| look.clone());
        service_clips::drop_spare(&look, &kept);
        super::open_editor(ui, ws, state, &format!("file:{kept}"), 0, None);
        let words = if song { "the words still come from Lyrics" } else { "the words still come from the presentation" };
        ws.set_status(format!("Editing the look of “{name}” in this service. Every slide follows this one; {words}.").into());
        return;
    }
    // Songs, verses and trivia are edited where they come from; nothing is added to
    // Presentations.
    if let Some(j) = item_src.strip_prefix("song:") {
        let id = serde_json::from_str::<crate::deck::SongSpec>(j).map(|s| s.song.id).unwrap_or_default();
        ws.invoke_show_song(id.clone().into());
        if ws.get_selected_song().as_str() != id {
            return ws.set_status(format!("“{name}” is no longer in your song library. Add it again from Lyrics to edit it.").into());
        }
        ws.invoke_song_edit();
        return;
    }
    if item_src.starts_with("scripture:") {
        ws.set_route_src(format!("item:{list}:{k}").into());
        ws.set_route_name(name.as_str().into());
        ws.invoke_open_pop("verses".into(), 420.0, 160.0);
        return;
    }
    if let Some(j) = item_src.strip_prefix("trivia:") {
        return match serde_json::from_str::<crate::deck::TriviaSpec>(j) {
            Ok(spec) => super::trivia::options(ui, ws, &list, k, &name, spec),
            Err(_) => super::fail(ws, "This trivia item can't be read. Remove it and add Bible Trivia again."),
        };
    }
    open(ws, item_src);
}

/// The message when only pictures, videos, PDFs or sounds came in (their `kinds`): how many, and where they are now.
fn added_to_library(kinds: &[&str]) -> Option<String> {
    let first = *kinds.first()?;
    let n = kinds.len();
    let (one, many, place) = match first {
        _ if kinds.iter().any(|k| *k != first) => ("file", "files", "the Library"),
        "image" => ("picture", "pictures", "Library > Backgrounds"),
        "video" => ("video", "videos", "Library > Videos"),
        "pdf" => ("PDF", "PDFs", "Library > Slide decks"),
        "audio" => ("audio file", "audio files", "Audio"),
        _ => ("file", "files", "the Library"),
    };
    Some(format!("Added {n} {} to {place}", if n == 1 { one } else { many }))
}

/// After files were dropped on the window (like the regular workspace): a project opens,
/// the last presentation is shown, songs open in Lyrics, and a summary says what came in.
pub(super) fn after_import(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, mail: &Arc<super::Mailbox>) {
    let items = ui.native_last_import();
    if let Some(path) = items.iter().find(|x| x["kind"] == "project_request").and_then(|x| x["path"].as_str()).map(std::path::PathBuf::from) {
        if ui.native_project_status()["dirty"].as_bool() == Some(true) {
            return ws.set_status("This project has unsaved changes — Save it first.".into());
        }
        let (ui, mail) = (ui.clone(), mail.clone());
        std::thread::spawn(move || match ui.native_open_project_path(&path) {
            Ok(v) => mail.say(format!("Opened “{}”", v["name"].as_str().unwrap_or_default())),
            Err(e) => mail.say(format!("Project not opened: {e}")),
        });
        return;
    }
    if let Some(p) = items.iter().find(|x| x["kind"] == "project") {
        return ws.set_status(format!("Opened “{}”", p["name"].as_str().unwrap_or_default()).into());
    }
    fill(ui, ws, state, false);
    let pres: Vec<&serde_json::Value> = items.iter().filter(|x| x["kind"] == "presentation").collect();
    let songs: Vec<&serde_json::Value> = items.iter().filter(|x| x["kind"] == "song").collect();
    let kinds: Vec<&str> = items.iter().filter_map(|x| x["kind"].as_str()).filter(|k| *k != "presentation" && *k != "song").collect();
    let media = kinds.len();
    let errors: Vec<&str> = items.iter().filter_map(|x| x["error"].as_str()).collect();
    if let Some(last) = pres.last()
        && let Some(src) = last["src"].as_str()
    {
        load_slides(ui, ws, state, src, last["name"].as_str().unwrap_or_default());
    }
    let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let mut parts = Vec::new();
    if !pres.is_empty() {
        parts.push(n(pres.len(), "presentation", "presentations"));
    }
    if media > 0 {
        parts.push(n(media, "media file", "media files"));
    }
    if let Some(last) = songs.last() {
        parts.push(n(songs.len(), "song", "songs"));
        ws.invoke_show_song(last["id"].as_str().unwrap_or_default().into());
    }
    if let Some(text) = added_to_library(&kinds).filter(|_| parts.len() == 1 && errors.is_empty()) {
        ws.set_status(text.into());
    } else if !parts.is_empty() {
        let extra = if errors.is_empty() { String::new() } else { format!(" — {} couldn't be used", errors.len()) };
        ws.set_status(format!("Imported {}{extra}", parts.join(" and ")).into());
    } else if let Some(e) = errors.first() {
        ws.set_status((*e).into());
    }
    if media > 0 {
        if ws.get_tab() == 0 {
            ws.invoke_tab_changed(0);
        }
        super::panels::fill_audio(ui, ws);
    }
}

/// Test steps: the file the next `choose_background` gives, with no file window.
pub(super) fn test_background(path: &str) {
    TEST_BACKGROUND.set(Some(path.to_string()));
}

thread_local! {
    static TEST_BACKGROUND: std::cell::Cell<Option<String>> = const { std::cell::Cell::new(None) };
}

/// Asks for a background: a picture in Library > Backgrounds, or any picture or video file. Then does `then` with it.
fn choose_background(ui: &Ui, ws: &Workspace, then: impl FnOnce(&Workspace, String) + 'static) {
    if let Some(path) = TEST_BACKGROUND.take() {
        return then(ws, path);
    }
    let pictures = super::panels::backgrounds(ui);
    let cards = pictures.iter().map(|(name, path)| ThemeCard { name: name.into(), path: path.into(), thumb: Default::default() }).collect();
    let paths: Vec<String> = pictures.iter().map(|(_, path)| path.clone()).collect();
    let srcs = paths.iter().enumerate().map(|(i, p)| (i, p.clone(), p.clone())).collect();
    ws.set_theme_removable(false);
    ws.set_theme_other("Choose a File…".into());
    ws.set_theme_empty("No pictures in Library > Backgrounds yet. Choose a file instead.".into());
    pick_card(ws, "Change Background", "", "Use Picture", cards, paths, move |ws, path| {
        if !path.is_empty() {
            return then(ws, path);
        }
        // On a worker: the file window blocks.
        background(ws, || churchshow::platform::choose_files("Choose a picture or video for the background:", false).into_iter().next(), move |ws, p| {
            if let Some(p) = p {
                then(ws, p.display().to_string());
            }
        });
    });
    let ui = ui.clone();
    card_pictures(ws, srcs, move |path| ui.native_media_thumb(std::path::Path::new(path), 416).and_then(|png| png_pixels(&png)));
}

/// Set Background… / Remove Background for a service or playlist item: its slides show
/// over that picture or video (cleared with Media, and replaced by the next background).
fn background_menu(ui: &Ui, state: &Rc<RefCell<State>>, list: &str, k: usize, has: bool) -> Vec<(String, Option<Then>)> {
    let src = format!("op:{list}");
    let mut out = Vec::new();
    {
        let (ui, state, src) = (ui.clone(), state.clone(), src.clone());
        out.push(item("Set Background…", move |ws: &Workspace| {
            choose_background(&ui.clone(), ws, move |ws, path| {
                let ui = ui.clone();
                super::services::change(&ui, ws, &state, &src, "Changed the background", |l| l.set_item_background(k, Some(&path)));
            });
        }));
    }
    if has {
        let (ui, state, src) = (ui.clone(), state.clone(), src.clone());
        out.push(item("Remove Background", move |ws: &Workspace| {
            super::services::change(&ui, ws, &state, &src, "Removed the background", |l| l.set_item_background(k, None));
        }));
    }
    out
}

/// Shows which slides and presentations are picked.
pub(super) fn paint_picks(ws: &Workspace, state: &Rc<RefCell<State>>) {
    let st = state.borrow();
    let slides = ws.get_slides();
    for i in 0..slides.row_count() {
        if let Some(mut c) = slides.row_data(i) {
            let p = st.slide_picks.contains(&(c.index as usize));
            if c.picked != p {
                c.picked = p;
                slides.set_row_data(i, c);
            }
        }
    }
    let entries = ws.get_entries();
    for i in 0..entries.row_count() {
        if let Some(mut e) = entries.row_data(i) {
            let p = (e.kind == 1 || e.kind == 2) && st.lib_picks.iter().any(|s| s.as_str() == e.src.as_str());
            if e.picked != p {
                e.picked = p;
                entries.set_row_data(i, e);
            }
        }
    }
}

/// ⌘ adds or takes away one; Shift picks the run from the last one clicked.
pub(super) fn pick<T: Ord + Copy>(set: &mut Vec<T>, anchor: &mut Option<T>, all: &[T], i: T, toggle: bool, range: bool) {
    match (range, *anchor) {
        (true, Some(a)) => {
            let (ia, ib) = (all.iter().position(|x| *x == a), all.iter().position(|x| *x == i));
            if let (Some(ia), Some(ib)) = (ia, ib) {
                if !toggle {
                    set.clear();
                }
                for x in &all[ia.min(ib)..=ia.max(ib)] {
                    if !set.contains(x) {
                        set.push(*x);
                    }
                }
            }
        }
        _ => {
            if let Some(p) = set.iter().position(|x| *x == i) {
                set.remove(p);
            } else {
                set.push(i);
            }
            *anchor = Some(i);
        }
    }
}

pub(super) fn wire_picks(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    wire_box(ws, state);
    wire_reload_later(ui, ws, state);
    {
        let (state, weak) = (state.clone(), ws.as_weak());
        ws.on_slide_pick(move |i, toggle, range| {
            let Some(ws) = weak.upgrade() else { return };
            super::keys::set_area(super::shortcuts::Area::Slides);
            state.borrow_mut().slide_lead = None;
            {
                let mut st = state.borrow_mut();
                let all: Vec<usize> = (0..ws.get_slides().row_count()).collect();
                let mut set: Vec<usize> = st.slide_picks.iter().copied().collect();
                // The slide clicked last (shown) counts as picked when ⌘ starts a pick.
                if set.is_empty()
                    && let Some(a) = st.last_slide.filter(|a| *a != i as usize && !range)
                {
                    set.push(a);
                }
                let mut anchor = st.slide_anchor;
                pick(&mut set, &mut anchor, &all, i as usize, toggle, range);
                st.slide_picks = set.into_iter().collect();
                st.slide_anchor = anchor;
            }
            paint_picks(&ws, &state);
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_entry_pick(move |i, toggle, range| {
            let Some(ws) = weak.upgrade() else { return };
            super::keys::set_area(super::shortcuts::Area::Library);
            state.borrow_mut().lib_lead = None;
            // Playlists and presentations are picked separately (like the regular workspace).
            let entries: Vec<Entry> = ws.get_entries().iter().collect();
            let Some(kind) = entries.get(i as usize).map(|e| e.kind).filter(|k| *k == 1 || *k == 2) else { return };
            // Only Church Show playlists are picked together: ⌘-clicking any other list just opens it.
            if kind == 1 && !entries[i as usize].src.starts_with("op:") {
                ws.invoke_entry_click(i);
                return;
            }
            let same = |e: &Entry| e.kind == kind && (kind == 2 || e.src.starts_with("op:"));
            {
                let all: Vec<usize> = entries.iter().enumerate().filter(|(_, e)| same(e)).map(|(k, _)| k).collect();
                let mut st = state.borrow_mut();
                let mut set: Vec<usize> = st.lib_picks.iter().filter_map(|s| entries.iter().position(|e| same(e) && e.src.as_str() == s)).collect();
                if set.is_empty() {
                    st.lib_anchor = st.lib_anchor.take().filter(|a| entries.iter().any(|e| same(e) && e.src.as_str() == a));
                }
                // What's shown counts as picked when ⌘ starts a pick.
                if set.is_empty()
                    && let Some(k) = st.current.as_deref().map(super::presentations::row_of).and_then(|c| entries.iter().position(|e| same(e) && e.src.as_str() == c)).filter(|k| *k != i as usize)
                {
                    set.push(k);
                    if st.lib_anchor.is_none() {
                        st.lib_anchor = entries.get(k).map(|e| e.src.to_string());
                    }
                }
                // The anchor is kept by source (rows move when the list is filtered or folded);
                // if it's hidden now, Shift picks just this one.
                let mut anchor = st.lib_anchor.as_ref().and_then(|a| entries.iter().position(|e| same(e) && e.src.as_str() == a));
                pick(&mut set, &mut anchor, &all, i as usize, toggle, range);
                st.lib_picks = set.into_iter().filter_map(|k| entries.get(k).map(|e| e.src.to_string())).collect();
                st.lib_anchor = anchor.and_then(|k| entries.get(k).map(|e| e.src.to_string()));
            }
            paint_picks(&ws, &state);
            // A presentation ⌘-clicked is also the one shown; if it was taken off, the next picked one.
            if kind == 2 {
                let (picks, current) = { let st = state.borrow(); (st.lib_picks.clone(), st.current.as_deref().map(super::presentations::row_of)) };
                let clicked = entries[i as usize].src.to_string();
                let show = if picks.contains(&clicked) { Some(clicked) } else if current.as_deref() == Some(clicked.as_str()) { entries.iter().find(|e| e.kind == 2 && picks.iter().any(|p| p == e.src.as_str())).map(|e| e.src.to_string()) } else { None };
                if let Some(src) = show.filter(|s| current.as_deref() != Some(s.as_str())) {
                    let name = entries.iter().find(|e| e.kind == 2 && e.src.as_str() == src).map(|e| e.name.to_string()).unwrap_or_default();
                    load_slides(&ui, &ws, &state, &src, &name);
                    paint_picks(&ws, &state);
                }
            }
        });
    }
}

thread_local! {
    /// Lists the library again once a drag that held it off has ended.
    static RELOAD_LATER: slint::Timer = slint::Timer::default();
}

fn wire_reload_later(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
    RELOAD_LATER.with(|t| {
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(250), move || {
            let Some(ws) = weak.upgrade() else { return };
            if !ws.get_drag_active() && std::mem::take(&mut menus().borrow_mut().reload_later) {
                fill(&ui, &ws, &state, true);
            }
        })
    });
}

/// A selection box being drawn in a list ("slides", "media" or "audio"): the picks it began
/// with (Esc puts them back), the ones kept (⌘ held), and the rows it touches now.
pub(crate) struct BoxSel {
    list: String,
    start: Vec<usize>,
    keep: Vec<usize>,
    hit: std::collections::BTreeSet<usize>,
}

/// What's picked in a list now (in the order it was picked).
fn picked_rows(state: &Rc<RefCell<State>>, list: &str) -> Vec<usize> {
    if list == "slides" {
        state.borrow().slide_picks.iter().copied().collect()
    } else {
        FILE_PICKS.with(|f| f.borrow().get(list).map(|(rows, _)| rows.clone()).unwrap_or_default())
    }
}

/// Sets what's picked in a list and shows it.
fn set_picked_rows(ws: &Workspace, state: &Rc<RefCell<State>>, list: &str, rows: Vec<usize>) {
    if list == "slides" {
        {
            let mut st = state.borrow_mut();
            st.slide_anchor = rows.last().copied();
            st.slide_picks = rows.into_iter().collect();
        }
        paint_picks(ws, state);
    } else {
        paint_file_picks(ws);
        FILE_PICKS.with(|f| {
            let anchor = rows.last().copied();
            f.borrow_mut().insert(list.to_string(), (rows, anchor));
        });
        paint_file_picks(ws);
    }
}

/// Esc while a selection box is drawn: what was picked before comes back.
pub(super) fn cancel_box(ws: &Workspace, state: &Rc<RefCell<State>>) {
    let sel = state.borrow_mut().box_sel.take();
    if let Some(sel) = sel {
        set_picked_rows(ws, state, &sel.list, sel.start);
    }
    ws.global::<super::DragState>().set_box_list("".into());
}

fn wire_box(ws: &Workspace, state: &Rc<RefCell<State>>) {
    {
        let (state, weak) = (state.clone(), ws.as_weak());
        ws.on_box_begin(move |list, add| {
            let Some(ws) = weak.upgrade() else { return };
            let start = picked_rows(&state, &list);
            let keep = if add { start.clone() } else { Vec::new() };
            state.borrow_mut().box_sel = Some(BoxSel { list: list.to_string(), start, keep: keep.clone(), hit: Default::default() });
            // Without ⌘ the box starts a new pick; Esc has the keys while it's drawn.
            set_picked_rows(&ws, &state, &list, keep);
            ws.invoke_take_keys();
        });
    }
    {
        let (state, weak) = (state.clone(), ws.as_weak());
        ws.on_box_hit(move |list, i, on| {
            let Some(ws) = weak.upgrade() else { return };
            let rows = {
                let mut st = state.borrow_mut();
                let Some(sel) = st.box_sel.as_mut().filter(|s| s.list == list.as_str()) else { return };
                if on {
                    sel.hit.insert(i.max(0) as usize);
                } else {
                    sel.hit.remove(&(i.max(0) as usize));
                }
                let mut rows = sel.keep.clone();
                rows.extend(sel.hit.iter().filter(|h| !sel.keep.contains(h)));
                rows
            };
            set_picked_rows(&ws, &state, &list, rows);
        });
    }
    {
        let state = state.clone();
        // Letting go keeps what the box picked (rows leaving it afterwards don't count).
        ws.on_box_end(move || {
            state.borrow_mut().box_sel = None;
        });
    }
}

fn many_presentations_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, picks: Vec<String>) -> Vec<(String, Option<Then>)> {
    let n = picks.len();
    let entries: Vec<Entry> = ws.get_entries().iter().collect();
    let named: Vec<(String, String, bool)> = picks.iter().filter_map(|s| entries.iter().find(|e| e.src.as_str() == s).map(|e| (s.clone(), e.name.to_string(), e.own))).collect();
    let mut out = Vec::new();
    {
        let (ui1, state1, named1) = (ui.clone(), state.clone(), named.clone());
        out.push(item(&format!("Apply Template… ({n} presentations)"), move |ws: &Workspace| {
            let ui0 = ui1.clone();
            pick_template(&ui0, ws, &format!("Apply a template to {n} presentations"), "Every slide takes the template's look — background, text position, font, size and color. The words stay the same. A backup of the current version is kept.", "Apply", &[], move |ws, theme| {
                let (mut done, mut errs) = (0, Vec::new());
                for (src, name, own) in &named1 {
                    if !own {
                        errs.push(format!("{name}: import it into Church Show first"));
                        continue;
                    }
                    match ui1.native_template_apply(&path_of(src), &theme) {
                        Ok(_) => {
                            ui1.invalidate(src);
                            done += 1;
                        }
                        Err(e) => errs.push(format!("{name}: {e}")),
                    }
                }
                fill(&ui1, ws, &state1, true);
                ws.set_status(match errs.first() { Some(e) => e.clone(), None => format!("Template applied to {done} presentations") }.into());
            });
        }));
    }
    out.push(line());
    {
        let items = named.iter().map(|(src, name, _)| (name.clone(), src.clone())).collect();
        out.push(places::add_menu(state, &format!("Add {n} to Service"), true, places::putting(ui, state, items)));
    }
    out.push(line());
    {
        let (ui1, state1, named1) = (ui.clone(), state.clone(), named.clone());
        out.push(item(&format!("Remove {n} Presentations"), move |ws: &Workspace| {
            let mut done = Vec::new();
            let mut err = None;
            for (src, name, own) in &named1 {
                if !own {
                    continue;
                }
                match ui1.native_pres_remove(&path_of(src)) {
                    Ok(()) => done.push((src.clone(), name.clone())),
                    Err(e) => {
                        err = Some(e.to_string());
                        break;
                    }
                }
            }
            let shown = super::presentations::shown(&state1);
            let shown_gone = done.iter().any(|(s, _)| shown.as_deref() == Some(s.as_str()));
            {
                let mut st = state1.borrow_mut();
                st.lib_picks.clear();
                if shown_gone {
                    st.current = None;
                }
            }
            fill(&ui1, ws, &state1, shown_gone);
            if done.is_empty() {
                return ws.set_status(err.unwrap_or_else(|| "Only Church Show presentations can be removed.".into()).into());
            }
            let what = if done.len() == 1 { format!("Removed “{}”", done[0].1) } else { format!("Removed {} presentations", done.len()) };
            let (ui2, state2, done2) = (ui1.clone(), state1.clone(), done.clone());
            let (ui3, state3) = (ui1.clone(), state1.clone());
            with_undo(
                ws,
                &match err { Some(e) => format!("{what} · {e}"), None => what },
                move |ws| {
                    for (src, _) in &done2 {
                        if let Err(e) = ui2.native_pres_unremove(&path_of(src)) {
                            super::fail(ws, e.to_string());
                        }
                    }
                    fill(&ui2, ws, &state2, false);
                    ws.set_status(if done2.len() == 1 { format!("“{}” is back", done2[0].1) } else { format!("{} presentations are back", done2.len()) }.into());
                },
                move |ws| {
                    for (src, _) in &done {
                        if let Err(e) = ui3.native_pres_remove(&path_of(src)) {
                            super::fail(ws, e.to_string());
                        }
                    }
                    state3.borrow_mut().lib_picks.clear();
                    fill(&ui3, ws, &state3, true);
                    ws.set_status("Removed them again".into());
                },
            );
        }));
    }
    out
}

/// Whether the slides of item `src` can be taken out one by one (on the service's own copy). A PDF, a video or a
/// trivia game goes as a whole.
pub(super) fn by_slide(src: &str) -> bool {
    src.starts_with("song:") || (super::drops::takes_slides(src) && !src.starts_with("media:"))
}

/// "Move to Section" for slides (`cards`) of a service: its other sections (`here` is left out).
fn move_to_section(ui: &Ui, state: &Rc<RefCell<State>>, list: &crate::oplist::List, here: Option<&str>, cards: &[usize]) -> Option<(String, Option<Then>)> {
    super::submenu::group("Move to Section", || {
        // By key: two sections may share a name (Worship before and after the message).
        let rows = list.sections().into_iter().filter(|s| s.at.is_some() && Some(s.key().as_str()) != here).map(|s| {
            let (ui, state, cards, src, target) = (ui.clone(), state.clone(), cards.to_vec(), format!("op:{}", list.id), format!("{}#{}", list.id, s.key()));
            item(&s.name, move |ws: &Workspace| super::drops::to_section(&ui, ws, &state, &src, &cards, &target, false))
        }).collect::<Vec<_>>();
        super::services::Seen::now(&format!("op:{}", list.id)).guard(rows)
    })
}

/// The group (and the slide of it) a service's right-click menu is for.
struct GroupMenu<'a> {
    list: crate::oplist::List,
    /// The group's place in the list.
    k: usize,
    /// The slide's place in the grid.
    card: usize,
    slide: &'a crate::deck::Slide,
    slides: &'a [crate::deck::Slide],
    name: String,
    src: String,
}

/// The right-click menu of a slide in a service, or of its whole group (`whole`: its title). What's used less is
/// under More. Every change can be undone.
fn service_item_menu(ui: &Ui, state: &Rc<RefCell<State>>, g: &GroupMenu, whole: bool, x: f32, y: f32) -> Vec<(String, Option<Then>)> {
    use super::submenu::group;
    let (k, i, id) = (g.k, g.card, g.list.id.clone());
    let op = format!("op:{id}");
    let song = g.src.starts_with("song:");
    let deck = service_clips::is_presentation(&g.src);
    // Items whose slides can be changed one by one, on the service's own copy.
    let by_slide = by_slide(&g.src);
    let cards: Vec<usize> = g.slides.iter().enumerate().filter(|(_, s)| s.item == g.slide.item).map(|(c, _)| c).collect();
    let picked = if whole || !by_slide { cards.clone() } else { vec![i] };
    let first = cards.first().copied().unwrap_or(i) as i32;
    let headed = g.list.items.iter().any(crate::oplist::Entry::is_section);
    let entry = g.list.items.get(k).cloned().unwrap_or_default();
    let seen = super::services::Seen::now(&op);
    let edit = |label: &str, how: SlideEdit| {
        let (ui, state) = (ui.clone(), state.clone());
        item(label, move |ws: &Workspace| edit_slide_as(&ui, ws, &state, i, how))
    };
    let rename = || item("Rename Group…", move |ws: &Workspace| ws.set_renaming_head(first));
    let slide_background = || {
        let (ui, state, op, seen) = (ui.clone(), state.clone(), op.clone(), seen.clone());
        item("This Slide…", move |ws: &Workspace| {
            choose_background(&ui.clone(), ws, move |ws, path| {
                // The file window can be open for a while.
                if !seen.still(ws) {
                    return;
                }
                super::drops::change_slide(&ui, ws, &state, &op, i, "Changed a slide's background in", |file, cue| ui.native_pres_media_at(file, &path, Some(cue)));
            });
        })
    };
    let group_background = |label: &str| {
        let (ui, state, op, name, seen) = (ui.clone(), state.clone(), op.clone(), g.name.clone(), seen.clone());
        item(label, move |ws: &Workspace| {
            choose_background(&ui.clone(), ws, move |ws, path| {
                if !seen.still(ws) {
                    return;
                }
                super::drops::set_group_background(&ui, ws, &state, &op, k, Some(&path), &format!("Changed the background of “{name}”"));
            });
        })
    };
    let no_background = |label: &str| {
        let (ui, state, op, name) = (ui.clone(), state.clone(), op.clone(), g.name.clone());
        item(label, move |ws: &Workspace| {
            let said = format!("Removed the background of “{name}”");
            super::drops::set_group_background(&ui, ws, &state, &op, k, None, &said);
        })
    };
    // Slides with words and a picture or video of their own behind them.
    let own_back = |s: &crate::deck::Slide| s.has_own_background() && !s.text.trim().is_empty();
    let no_slide_background = || {
        let (ui, state, op) = (ui.clone(), state.clone(), op.clone());
        item("Remove Background", move |ws: &Workspace| super::drops::remove_background(&ui, ws, &state, &op, i))
    };
    let duplicate_group = || {
        let (ui, state, op) = (ui.clone(), state.clone(), op.clone());
        item("Duplicate Group", move |ws: &Workspace| super::drops::duplicate_group(&ui, ws, &state, &op, k))
    };
    let take = |label: &str, cards: &[usize]| {
        let (ui, state, op, cards) = (ui.clone(), state.clone(), op.clone(), cards.to_vec());
        item(label, move |ws: &Workspace| super::drops::take_out(&ui, ws, &state, &op, &cards))
    };
    let mut out = Vec::new();
    if whole {
        if headed {
            out.push(rename());
        }
        if song || deck {
            out.push(edit("Edit Look…", SlideEdit::Look));
        }
        if g.slide.scene.is_some() {
            out.push(group_background("Change Background…"));
            if entry.background().is_some() || cards.iter().any(|c| own_back(&g.slides[*c])) {
                out.push(no_background("Remove Background"));
            }
        }
        out.push(duplicate_group());
    } else {
        if song {
            out.push(edit("Edit Look…", SlideEdit::Look));
        } else if g.slide.scene.is_some() && !g.src.starts_with("countdown:") {
            let label = if g.src.starts_with("trivia:") { "Trivia Options…" } else { "Edit Slide" };
            let (ui, state) = (ui.clone(), state.clone());
            out.push(item(label, move |ws: &Workspace| edit_playlist_slide(&ui, ws, &state, i)));
        }
        if g.slide.scene.is_some() {
            out.extend(group("Change Background", || {
                let mut rows = Vec::new();
                if by_slide {
                    rows.push(slide_background());
                }
                rows.push(group_background("Whole Group…"));
                // Once one slide was changed, the others can have the group's background as their own.
                if by_slide && (entry.background().is_some() || cards.iter().any(|c| own_back(&g.slides[*c]))) {
                    rows.push(no_background("Remove Group Background"));
                }
                seen.guard(rows)
            }));
            // What shows behind this slide: its own picture or video, or its group's.
            let groups = entry.background().is_some() && !g.slide.has_own_background();
            if own_back(g.slide) || (groups && by_slide) {
                out.push(no_slide_background());
            } else if groups {
                out.push(no_background("Remove Group Background"));
            }
        }
        if by_slide {
            let (ui, state, op) = (ui.clone(), state.clone(), op.clone());
            out.push(item("Duplicate Slide", move |ws: &Workspace| {
                super::drops::change_slide(&ui, ws, &state, &op, i, "Duplicated a slide in", |file, cue| ui.native_pres_change(file, |doc| doc.duplicate(cue)).map(|_| ()));
            }));
        } else {
            out.push(duplicate_group());
        }
    }
    let here = g.list.sections().into_iter().find(|s| s.items.contains(&k)).map(|s| s.key());
    out.extend(move_to_section(ui, state, &g.list, here.as_deref(), &picked));
    out.push(line());
    if !whole && by_slide {
        out.push(take("Remove This Slide", &[i]));
    }
    out.push(take(if whole { "Remove Group" } else { "Remove Whole Group" }, &cards));
    let more = group("More", || {
        let mut more = Vec::new();
        if !whole {
            if headed {
                more.push(rename());
            }
            if deck {
                more.push(edit("Edit Look…", SlideEdit::Look));
            }
        }
        // Edit Slide works on the service's own copy; this reaches the original.
        if deck && !ui.native_is_service_clip(std::path::Path::new(&path_of(&g.src))) {
            more.push(edit("Edit Library Presentation", SlideEdit::Original));
        }
        let default_look = |change: Box<dyn Fn(&mut crate::oplist::List) -> anyhow::Result<()>>| {
            let (ui, state, op, name) = (ui.clone(), state.clone(), op.clone(), g.name.clone());
            item("Use Default Look", move |ws: &Workspace| { super::services::change(&ui, ws, &state, &op, &format!("“{name}” has the default look"), |l| change(l)); })
        };
        if let Some(j) = g.src.strip_prefix("song:") {
            more.push(edit("Edit Lyrics…", SlideEdit::Original));
            // Back to the look songs have in Lyrics (the look's file stays, as an unused service clip).
            let style = super::panels::lyrics_style(ui);
            if let Ok(mut spec) = serde_json::from_str::<crate::deck::SongSpec>(j)
                && spec.template.as_deref().is_some_and(|t| Some(t) != style.as_deref())
                && let Ok(json) = serde_json::to_string(&{ spec.template = style; spec })
            {
                more.push(default_look(Box::new(move |l| {
                    l.items.get_mut(k).ok_or_else(|| anyhow::anyhow!("That group isn't there any more. Try again."))?.src = format!("song:{json}");
                    Ok(())
                })));
            }
        } else if entry.template().is_some() {
            more.push(default_look(Box::new(move |l| l.set_item_template(k, None))));
        }
        if g.src.starts_with("scripture:") {
            let (name, id) = (g.name.clone(), id.clone());
            more.push(item("Scripture Display…", move |ws: &Workspace| {
                ws.set_route_src(format!("item:{id}:{k}").into());
                ws.set_route_name(name.as_str().into());
                ws.invoke_open_pop("verses".into(), x, y);
            }));
        }
        if g.src.starts_with("file:") {
            more.push(export_item(ui, &g.src));
        }
        if !whole && by_slide {
            more.push(duplicate_group());
        }
        more.extend(super::services::item_loop_menu(ui, state, &id, k));
        more.extend(super::services::item_stage_menu(ui, state, &id, k));
        more.push(line());
        for (label, delta) in [("Move Up", -1), ("Move Down", 1)] {
            let (ui, state, op, id, name) = (ui.clone(), state.clone(), op.clone(), id.clone(), g.name.clone());
            more.push(item(label, move |ws: &Workspace| {
                super::services::recorded(&ui, ws, &state, &op, &format!("Moved “{name}”"), || {
                    ui.native_playlist_change("move", serde_json::json!({ "playlist": id, "index": k, "delta": delta }))?;
                    ui.invalidate(&op);
                    fill(&ui, ws, &state, true);
                    Ok(())
                });
            }));
        }
        seen.guard(more)
    });
    out.push(line());
    out.extend(more);
    seen.guard(out)
}

/// "Export Presentation…" for presentation `src`.
fn export_item(ui: &Ui, src: &str) -> (String, Option<Then>) {
    let (ui, src) = (ui.clone(), src.to_string());
    item("Export Presentation…", move |ws: &Workspace| {
        background(ws, move || ui.native_export_presentation(&src).map_err(|e| e.to_string()), |ws, r| match r {
            Ok(v) if v["cancelled"].as_bool() == Some(true) => {}
            Ok(v) => ws.set_status(format!("Exported “{}”", v["name"].as_str().unwrap_or("")).into()),
            Err(e) => super::fail(ws, format!("Presentation not exported: {e}")),
        });
    })
}

fn many_slides_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, slides: &[crate::deck::Slide], picks: Vec<usize>) -> Vec<(String, Option<Then>)> {
    if let Some(list) = src.strip_prefix("op:").and_then(crate::oplist::find).filter(|l| l.is_dated()) {
        let mut out: Vec<_> = move_to_section(ui, state, &list, None, &picks).into_iter().collect();
        out.push(line());
        let whole: Vec<usize> = {
            let groups: HashSet<usize> = picks.iter().filter_map(|&i| slides.get(i)).map(|s| s.item).collect();
            slides.iter().enumerate().filter(|(_, s)| groups.contains(&s.item)).map(|(i, _)| i).collect()
        };
        let mut remove = |label: String, cards: Vec<usize>| {
            let (ui, state, src) = (ui.clone(), state.clone(), src.to_string());
            out.push(item(&label, move |ws: &Workspace| super::drops::take_out(&ui, ws, &state, &src, &cards)));
        };
        let more = whole.len() > picks.len();
        // Part of a group that only goes as a whole (trivia, a PDF): only whole groups can go.
        if whole.iter().all(|i| picks.contains(i) || by_slide(&slides[*i].source)) {
            remove(format!("Remove {} Slides", picks.len()), picks);
        }
        if more {
            remove("Remove Their Whole Groups".into(), whole);
        }
        return super::services::Seen::now(src).guard(out);
    }
    if let Some(list) = src.strip_prefix("op:") {
        // Playlist items behind the picked slides (each once), removed last-first.
        let stored = super::playlists::listed_items(&ui.native_library(), list);
        let mut ks: Vec<usize> = picks
            .iter()
            .filter_map(|&i| slides.get(i))
            .filter_map(|slide| playlist_item_index(&stored, slides, slide))
            .collect();
        ks.sort_unstable();
        ks.dedup();
        ks.reverse();
        let (ui1, state1, list) = (ui.clone(), state.clone(), list.to_string());
        let count = ks.len();
        // Slides of one group in a presentation's own list: changed there, like the plain presentation's.
        let mut out = Vec::new();
        if let Some((path, cues)) = super::presentations::own_slides(ui, src, &picks) {
            let first = slides.get(picks[0]).map(|s| s.item);
            let total = slides.iter().filter(|s| Some(s.item) == first).count();
            out = own_slides_items(ui, state, &format!("file:{path}"), ws.get_title_text().as_str(), cues, total);
            out.push(line());
        }
        let from = if crate::oplist::find(&list).is_some_and(|l| l.presentation().is_some()) { "Presentation" } else { "Playlist" };
        out.push(item(&format!("Remove {count} from {from}"), move |ws: &Workspace| {
            state1.borrow_mut().slide_picks.clear();
            super::services::change(&ui1, ws, &state1, &format!("op:{list}"), &format!("Removed {count} items"), |l| {
                anyhow::ensure!(ks.iter().all(|k| *k < l.items.len()), "Those items changed. Try again.");
                for k in &ks {
                    l.items.remove(*k);
                }
                Ok(())
            });
        }));
        return out;
    }
    if !super::service_clips::is_presentation(src) {
        return vec![];
    }
    let add = super::service_clips::add_menu(ui, state, src, picks.clone());
    if !src.to_ascii_lowercase().ends_with(".bcog") {
        return vec![add];
    }
    let cues: Vec<String> = picks.iter().filter_map(|&i| slides.get(i).map(|s| s.uuid.clone())).collect();
    let mut out = vec![add, line()];
    out.extend(own_slides_items(ui, state, src, ws.get_title_text().as_str(), cues, slides.len()));
    out
}

/// Duplicate and Delete for several slides (`cues`) of a Church Show presentation (`src`) with `total` slides.
fn own_slides_items(ui: &Ui, state: &Rc<RefCell<State>>, src: &str, title: &str, cues: Vec<String>, total: usize) -> Vec<(String, Option<Then>)> {
    let n = cues.len();
    let (ui1, state1, s1, c1) = (ui.clone(), state.clone(), src.to_string(), cues.clone());
    let (ui2, state2, s2, c2) = (ui.clone(), state.clone(), src.to_string(), cues);
    let title = title.to_string();
    vec![
        item(&format!("Duplicate {n} Slides"), move |ws: &Workspace| slides_op_many(&ui1, ws, &state1, &s1, "duplicate", &c1)),
        item(&format!("Delete {n} Slides"), move |ws: &Workspace| {
            if n >= total {
                return ws.set_status("At least one slide has to stay.".into());
            }
            let (ui2, state2, s2, c2) = (ui2.clone(), state2.clone(), s2.clone(), c2.clone());
            ask(ws, &format!("Delete {n} slides from “{title}”?"), "Delete", move |ws| slides_op_many(&ui2, ws, &state2, &s2, "delete", &c2));
        }),
    ]
}

/// Duplicates or deletes several slides at once (one save).
fn slides_op_many(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, what: &str, cues: &[String]) {
    let result = ui
        .native_edit_open_saved(src)
        .and_then(|_| cues.iter().try_for_each(|c| ui.native_edit_change(what, serde_json::json!({ "cue": c, "element": 0 })).map(|_| ())))
        .and_then(|_| ui.native_edit_save());
    state.borrow_mut().slide_picks.clear();
    match result {
        Ok(()) => {
            ui.invalidate(src);
            let name = ws.get_title_text().to_string();
            let shown = state.borrow().current.clone().unwrap_or_else(|| src.to_string());
            load_slides(ui, ws, state, &shown, &name);
        }
        Err(e) => super::fail(ws, e.to_string()),
    }
}

thread_local! {
    /// Pictures/videos and audio files picked with ⌘ or Shift: (list → (rows, anchor)).
    static FILE_PICKS: RefCell<std::collections::HashMap<String, (Vec<usize>, Option<usize>)>> = RefCell::new(Default::default());
}

/// The paths picked in a list ("media" or "audio").
pub(super) fn file_picks(list: &str) -> Vec<String> {
    FILE_PICKS.with(|f| f.borrow().get(list).map(|(rows, _)| rows.clone()).unwrap_or_default())
        .into_iter()
        .filter_map(|i| PATHS.with(|p| p.borrow().get(list).and_then(|v| v.get(i).cloned())))
        .collect()
}
thread_local! {
    /// The paths shown in each list (row → path), as last painted.
    static PATHS: RefCell<std::collections::HashMap<String, Vec<String>>> = RefCell::new(Default::default());
}

/// Marks the picked files in both lists (and forgets picks whose rows changed).
pub(super) fn paint_file_picks(ws: &Workspace) {
    let media = ws.get_media();
    let audio = ws.get_audio();
    let mpaths: Vec<String> = media.iter().map(|m| m.path.to_string()).collect();
    let apaths: Vec<String> = audio.iter().map(|a| a.path.to_string()).collect();
    let changed = PATHS.with(|p| {
        let mut p = p.borrow_mut();
        let c = (p.get("media") != Some(&mpaths), p.get("audio") != Some(&apaths));
        p.insert("media".into(), mpaths);
        p.insert("audio".into(), apaths);
        c
    });
    FILE_PICKS.with(|f| {
        let mut f = f.borrow_mut();
        if changed.0 {
            f.remove("media");
        }
        if changed.1 {
            f.remove("audio");
        }
        let m = f.get("media").map(|x| x.0.clone()).unwrap_or_default();
        for i in 0..media.row_count() {
            if let Some(mut r) = media.row_data(i).filter(|r| r.picked != m.contains(&i)) {
                r.picked = m.contains(&i);
                media.set_row_data(i, r);
            }
        }
        let a = f.get("audio").map(|x| x.0.clone()).unwrap_or_default();
        for i in 0..audio.row_count() {
            if let Some(mut r) = audio.row_data(i).filter(|r| r.picked != a.contains(&i)) {
                r.picked = a.contains(&i);
                audio.set_row_data(i, r);
            }
        }
    });
}
/// A plain click: no more picks in that list; the file clicked is where Shift picks from.
pub(super) fn clear_file_picks(ws: &Workspace, list: &str) {
    clicked_file(ws, list, "");
}
pub(super) fn clicked_file(ws: &Workspace, list: &str, path: &str) {
    paint_file_picks(ws);
    let anchor = PATHS.with(|p| p.borrow().get(list).and_then(|v| v.iter().position(|x| x == path)));
    FILE_PICKS.with(|f| {
        f.borrow_mut().insert(list.to_string(), (Vec::new(), anchor));
    });
    paint_file_picks(ws);
}

/// The rows picked in a list ("media" or "audio") and the one Shift picks from.
pub(super) fn file_state(list: &str) -> (Vec<usize>, Option<usize>) {
    FILE_PICKS.with(|f| f.borrow().get(list).cloned().unwrap_or_default())
}
/// Picks these rows in a list (keys: Ctrl+A, Ctrl+arrows, Shift+arrows).
pub(super) fn set_file_picks(ws: &Workspace, list: &str, rows: Vec<usize>, anchor: Option<usize>) {
    paint_file_picks(ws);
    FILE_PICKS.with(|f| {
        f.borrow_mut().insert(list.to_string(), (rows, anchor));
    });
    paint_file_picks(ws);
}
/// The path shown in a row of a list.
pub(super) fn file_path(list: &str, row: usize) -> Option<String> {
    PATHS.with(|p| p.borrow().get(list).and_then(|v| v.get(row).cloned()))
}

/// Does the first item of the right-click menu of the library item selected (the one picked, or
/// the one shown) whose label starts with one of `starts`. False when it has none.
pub(super) fn library_action(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, starts: &[&str]) -> bool {
    let src = {
        let st = state.borrow();
        st.lib_picks.first().cloned().or_else(|| st.current.as_deref().map(super::presentations::row_of))
    };
    let Some(src) = src else { return false };
    // The menu may build submenus: they're not wanted here.
    super::submenu::begin();
    let items = entry_menu(ui, ws, state, &src);
    super::submenu::begin();
    let found = items.into_iter().find(|(l, _)| starts.iter().any(|s| l.split('\t').next().unwrap_or("").starts_with(s)));
    match found {
        Some((_, Some(then))) => {
            then(ws);
            true
        }
        _ => false,
    }
}

pub(super) fn wire_file_picks(ws: &Workspace) {

    let weak = ws.as_weak();
    ws.on_file_pick(move |list, i, toggle, range| {
        let Some(ws) = weak.upgrade() else { return };
        super::keys::set_area(if list == "media" { super::shortcuts::Area::Media } else { super::shortcuts::Area::Audio });
        paint_file_picks(&ws);
        let n = if list == "media" { ws.get_media().row_count() } else { ws.get_audio().row_count() };
        let all: Vec<usize> = (0..n).collect();
        FILE_PICKS.with(|f| {
            let mut f = f.borrow_mut();
            let (set, anchor) = f.entry(list.to_string()).or_default();
            pick(set, anchor, &all, i.max(0) as usize, toggle, range);
        });
        paint_file_picks(&ws);
    });
}

/// Shared files copied into your own Library (by type: Backgrounds, Videos or Slide decks).
fn add_to_library(ui: &Ui, ws: &Workspace, paths: &[String]) {
    let mut done = 0;
    for p in paths {
        match ui.native_add_to_library(p) {
            Ok(()) => done += 1,
            Err(e) => return super::fail(ws, e.to_string()),
        }
    }
    ws.set_status(if done == 1 { "Added to your Library".into() } else { format!("Added {done} files to your Library").into() });
}

fn many_files_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, list: &str) -> Vec<(String, Option<Then>)> {
    let paths = file_picks(list);
    let n = paths.len();
    let named: Vec<(String, String)> = paths.iter().map(|p| (std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), format!("media:{p}"))).collect();
    let items = named.iter().map(|(name, src)| (name.clone(), src.clone())).collect();
    let mut out = vec![places::add_menu(state, &format!("Add {n} to Service"), true, places::putting(ui, state, items))];
    // Shared with you: they can be added to your Library, not taken off a list.
    if list == "media" && paths.iter().all(|p| crate::sharedsync::is_shared(std::path::Path::new(p))) {
        let (ui, paths) = (ui.clone(), paths.clone());
        out.push(line());
        out.push(item(&format!("Add {n} to My Library"), move |ws: &Workspace| add_to_library(&ui, ws, &paths)));
        return out;
    }
    // Imported here: they can come off the list (the files stay).
    let lib = ui.native_library();
    let (local, folder) = if list == "media" {
        let bin = &lib["media"][ws.get_folder().max(0) as usize];
        (bin["local"].as_bool() == Some(true) || bin["items"].as_array().is_some_and(|items| paths.iter().all(|p| items.iter().any(|i| i["path"] == p.as_str() && i["local"].as_bool() == Some(true)))), bin["id"].as_str().map(str::to_string))
    } else {
        (lib["audio"][ws.get_audio_bin().max(0) as usize]["local"].as_bool() == Some(true), None)
    };
    if local {
        let (ui, list) = (ui.clone(), list.to_string());
        out.push(line());
        out.push(item(&format!("Remove {n} from This List"), move |ws: &Workspace| {
            let ui2 = ui.clone();
            super::panels::confirm_remove(&ui, ws, &format!("{n} files"), move |ws| {
                for p in &paths {
                    // Media: off the view shown (a built-in file folder takes it off every folder).
                    let done = if list == "media" { super::panels::unimport_shown(&ui2, p) } else { ui2.native_unimport(p, folder.as_deref()) };
                    if let Err(e) = done {
                        super::fail(ws, e.to_string());
                        break;
                    }
                }
                clear_file_picks(ws, &list);
                if list == "media" {
                    ws.invoke_tab_changed(0);
                } else {
                    ws.invoke_audio_bin_changed();
                }
            });
        }));
    }
    out
}

/// "Add to Quick Actions": a button in the live pane that shows this item.
pub(super) fn add_to_quick_actions(ui: &Ui, name: &str, src: &str) -> (String, Option<Then>) {
    let (ui, name, src) = (ui.clone(), name.to_string(), src.to_string());
    item("Add to Quick Actions", move |ws: &Workspace| match super::settings::quick::add_item(&ui, &name, &src) {
        Ok(()) => {
            super::quick::paint(&ui, ws);
            let where_ = if ui.native_settings().show_quick_actions { "under Clear all" } else { "hidden in the live pane (Settings → Quick Actions)" };
            ws.set_status(format!("“{name}” is now a quick action, {where_}.").into());
        }
        Err(e) => super::fail(ws, e),
    })
}

#[cfg(test)]
mod tests {
    use crate::updates::{Kind, View};

    fn view(kind: Kind) -> View {
        View { kind, version: "0.36.4".into(), notes: String::new(), size: 10, done: 0, message: String::new(), failed_check: false, asked: false, quiet: false }
    }

    #[test]
    fn dropped_files_say_where_they_went() {
        assert_eq!(super::added_to_library(&["image"]).as_deref(), Some("Added 1 picture to Library > Backgrounds"));
        assert_eq!(super::added_to_library(&["image"; 3]).as_deref(), Some("Added 3 pictures to Library > Backgrounds"));
        assert_eq!(super::added_to_library(&["image", "video"]).as_deref(), Some("Added 2 files to the Library"));
        assert_eq!(super::added_to_library(&[]), None);
    }

    #[test]
    fn the_profile_menu_offers_an_update_only_while_there_is_one() {
        assert_eq!(super::update_item(&view(Kind::Available)).as_deref(), Some("Update to 0.36.4…"));
        assert_eq!(super::update_item(&view(Kind::Waiting)).as_deref(), Some("Restart to Update to 0.36.4…"));
        for k in [Kind::Idle, Kind::Checking, Kind::UpToDate, Kind::Failed] {
            assert_eq!(super::update_item(&view(k)), None, "{k:?}");
        }
    }
}
