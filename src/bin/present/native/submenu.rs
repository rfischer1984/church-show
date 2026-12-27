//! Submenus beside a right-click menu (up to two deep), and the Screens submenu that says which
//! screens an item goes to. A submenu opens when the pointer is over its row or Right is pressed,
//! and closes with the menu. Its rows can be ticks that keep it open, so several can be ticked.

use super::menus::Ui;
use super::{MenuItem, State, Workspace};
use slint::{Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Makes a submenu's rows (again, after a tick, so the ticks show what's saved).
pub(super) type Build = Rc<dyn Fn(&Workspace) -> Vec<Row>>;

/// A row of a submenu: an item, a tick, a line, or something that opens another submenu.
#[derive(Clone)]
pub(super) struct Row {
    pub label: String,
    /// 0 an item, 1 a line, 4 opens a submenu.
    pub kind: i32,
    pub checkable: bool,
    pub checked: bool,
    /// Picking it leaves the submenu open (ticks).
    pub keep_open: bool,
    pub run: Option<Rc<dyn Fn(&Workspace)>>,
    pub sub: Option<Build>,
}

impl Row {
    pub fn line() -> Row {
        Row { label: String::new(), kind: 1, checkable: false, checked: false, keep_open: false, run: None, sub: None }
    }
    /// A line with a tick that can be on or off; picking it keeps the submenu open.
    pub fn tick(label: &str, checked: bool, run: impl Fn(&Workspace) + 'static) -> Row {
        Row { label: label.into(), kind: 0, checkable: true, checked, keep_open: true, run: Some(Rc::new(run)), sub: None }
    }
    pub fn note(label: &str) -> Row {
        Row { label: label.into(), kind: 2, checkable: false, checked: false, keep_open: false, run: None, sub: None }
    }
    pub fn action(label: &str, run: impl Fn(&Workspace) + 'static) -> Row {
        Row { label: label.into(), kind: 0, checkable: false, checked: false, keep_open: false, run: Some(Rc::new(run)), sub: None }
    }
    pub fn opens(label: &str, build: Build) -> Row {
        Row { label: label.into(), kind: 4, checkable: true, checked: false, keep_open: false, run: None, sub: Some(build) }
    }
}

struct Level {
    rows: Vec<Row>,
    build: Build,
}

#[derive(Default)]
struct Sub {
    /// Submenus the menu being built has asked for, in the order of their rows.
    pending: Vec<Build>,
    /// The open menu's submenus, by the row they open from.
    main: HashMap<usize, Build>,
    /// What's open: levels[0] is the first submenu, levels[1] the one beside it.
    levels: Vec<Level>,
}

thread_local! {
    static SUB: RefCell<Sub> = RefCell::new(Sub::default());
}

/// A menu row that opens a submenu (give the menu's items to `open_menu` as usual).
pub(super) fn parent(label: &str, build: Build) -> (String, Option<super::menus::Then>) {
    SUB.with(|s| s.borrow_mut().pending.push(build));
    (format!(">{label}"), None)
}

/// Rows as the items of a menu of its own.
pub(super) fn as_menu(rows: Vec<Row>) -> Vec<(String, Option<super::menus::Then>)> {
    rows.into_iter()
        .map(|r| match (r.kind, r.sub, r.run) {
            (_, Some(build), _) => parent(&r.label, build),
            (_, _, Some(run)) => (r.label, Some(Box::new(move |ws: &Workspace| run(ws)) as super::menus::Then)),
            (1, ..) => super::menus::line(),
            _ => (format!("#{}", r.label), None),
        })
        .collect()
}

/// A menu row that opens a submenu with the items `make` gives ("More"). None when it gives none.
pub(super) fn group(label: &str, make: impl FnOnce() -> Vec<(String, Option<super::menus::Then>)>) -> Option<(String, Option<super::menus::Then>)> {
    // Submenus asked for while making the items are theirs, not the menu's.
    let before = SUB.with(|s| std::mem::take(&mut s.borrow_mut().pending));
    let items = make();
    let mut builds = SUB.with(|s| std::mem::replace(&mut s.borrow_mut().pending, before)).into_iter();
    let mut rows: Vec<Row> = Vec::new();
    for (label, then) in items {
        let label = label.split('\t').next().unwrap_or_default();
        rows.push(match then {
            Some(then) => {
                let then = RefCell::new(Some(then));
                let checked = label.starts_with("✓ ");
                let row = Row::action(label.trim_start_matches("✓ "), move |ws| {
                    let then = then.borrow_mut().take();
                    if let Some(then) = then {
                        then(ws);
                    }
                });
                Row { checkable: checked, checked, ..row }
            }
            None if label == "-" => {
                // Never two lines together, nor one at the top.
                if rows.last().is_none_or(|r| r.kind == 1) {
                    continue;
                }
                Row::line()
            }
            None => match (label.strip_prefix('>'), label.strip_prefix('#')) {
                (Some(name), _) => match builds.next() {
                    Some(build) => Row::opens(name, build),
                    None => continue,
                },
                (_, Some(name)) => Row::note(name),
                _ => continue,
            },
        });
    }
    while rows.last().is_some_and(|r| r.kind == 1) {
        rows.pop();
    }
    if rows.is_empty() {
        return None;
    }
    Some(parent(label, Rc::new(move |_| rows.clone())))
}

/// A menu is being built: forget submenus asked for by one that never opened.
pub(super) fn begin() {
    SUB.with(|s| s.borrow_mut().pending.clear());
}

/// The menu opened with these rows: its submenus are the ones asked for, row by row.
pub(super) fn opened(ws: &Workspace, rows: &[MenuItem]) {
    SUB.with(|s| {
        let mut s = s.borrow_mut();
        let pending = std::mem::take(&mut s.pending);
        s.main = rows.iter().enumerate().filter(|(_, r)| r.kind == 4).map(|(i, _)| i).zip(pending).collect();
        s.levels.clear();
    });
    clear_below(ws, 0);
    ws.set_ctx_level(0);
}

fn menu_items(rows: &[Row]) -> Vec<MenuItem> {
    rows.iter().map(|r| MenuItem { label: r.label.as_str().into(), kind: r.kind, detail: "".into(), keys: "".into(), icon: Default::default(), checkable: r.checkable, checked: r.checked }).collect()
}

fn show(ws: &Workspace, level: usize) {
    let rows = SUB.with(|s| s.borrow().levels.get(level).map(|l| menu_items(&l.rows))).unwrap_or_default();
    let model = ModelRc::new(VecModel::from(rows));
    if level == 0 { ws.set_sub_items(model) } else { ws.set_sub2_items(model) }
}

/// Closes the submenus below `level` (0: the menu's own submenus too).
fn clear_below(ws: &Workspace, level: usize) {
    SUB.with(|s| s.borrow_mut().levels.truncate(level));
    if level == 0 {
        ws.set_sub_items(ModelRc::default());
        ws.set_sub_open(-1);
        ws.set_sub_focus(-1);
    }
    ws.set_sub2_items(ModelRc::default());
    ws.set_sub2_open(-1);
    ws.set_sub2_focus(-1);
    if ws.get_ctx_level() as usize > level {
        ws.set_ctx_level(level as i32);
    }
}

/// The menu (or submenu) closed.
pub(super) fn closed(ws: &Workspace) {
    SUB.with(|s| *s.borrow_mut() = Sub::default());
    clear_below(ws, 0);
    ws.set_ctx_level(0);
}

/// Opens the submenu of row `row` at `level` (0 the menu, 1 the first submenu). False if it has none.
fn open(ws: &Workspace, level: usize, row: usize) -> bool {
    let build = SUB.with(|s| {
        let s = s.borrow();
        if level == 0 { s.main.get(&row).cloned() } else { s.levels.get(level - 1).and_then(|l| l.rows.get(row)).and_then(|r| r.sub.clone()) }
    });
    let Some(build) = build else { return false };
    // The submenu starts level with the row it opens from.
    let offset: f32 = items(ws, level).iter().take(row).map(|m| match m.kind { 1 => 9.0, 2 => 24.0, 3 => 46.0, _ => 31.0 }).sum();
    if level == 0 {
        ws.set_sub_dy(offset);
    } else {
        ws.set_sub2_dy(offset);
    }
    clear_below(ws, level);
    let rows = build(ws);
    SUB.with(|s| s.borrow_mut().levels.push(Level { rows, build }));
    show(ws, level);
    if level == 0 {
        ws.set_sub_open(row as i32);
    } else {
        ws.set_sub2_open(row as i32);
    }
    true
}

fn items(ws: &Workspace, level: usize) -> Vec<MenuItem> {
    match level {
        0 => ws.get_ctx_items().iter().collect(),
        1 => ws.get_sub_items().iter().collect(),
        _ => ws.get_sub2_items().iter().collect(),
    }
}

fn focus(ws: &Workspace, level: usize) -> i32 {
    match level {
        0 => ws.get_ctx_focus(),
        1 => ws.get_sub_focus(),
        _ => ws.get_sub2_focus(),
    }
}

fn set_focus(ws: &Workspace, level: usize, i: i32) {
    match level {
        0 => ws.set_ctx_focus(i),
        1 => ws.set_sub_focus(i),
        _ => ws.set_sub2_focus(i),
    }
}

/// Opens the submenu of row `row` and puts the arrow keys in it, on its first row.
pub(super) fn enter(ws: &Workspace, level: usize, row: usize) {
    if open(ws, level, row) {
        let next = level + 1;
        ws.set_ctx_level(next as i32);
        let first = items(ws, next).iter().position(|m| m.kind == 0 || m.kind == 4).map_or(-1, |i| i as i32);
        set_focus(ws, next, first);
    }
}

/// The pointer is over a row: its submenu opens, or the submenus below it close.
pub(super) fn hover(ws: &Workspace, level: usize, row: usize) {
    let Some(m) = items(ws, level).get(row).cloned() else { return };
    set_focus(ws, level, row as i32);
    ws.set_ctx_level(level as i32);
    if m.kind == 4 {
        // Already open from this row: leave it (and what's open beside it).
        let open_row = if level == 0 { ws.get_sub_open() } else { ws.get_sub2_open() };
        if open_row != row as i32 {
            open(ws, level, row);
        }
    } else if m.kind == 0 {
        clear_below(ws, level);
    }
}

/// A row of a submenu was picked (level 1 or 2).
pub(super) fn run(ws: &Workspace, level: usize, row: usize) {
    let picked = SUB.with(|s| s.borrow().levels.get(level - 1).and_then(|l| l.rows.get(row)).cloned());
    let Some(r) = picked else { return };
    if r.sub.is_some() {
        return enter(ws, level, row);
    }
    let Some(run) = r.run.clone() else { return };
    if r.keep_open {
        run(ws);
        refresh(ws);
    } else {
        ws.set_ctx_items(ModelRc::default());
        closed(ws);
        run(ws);
    }
}

/// After a tick: every open submenu is made again, so its ticks show what's now saved.
fn refresh(ws: &Workspace) {
    let n = SUB.with(|s| s.borrow().levels.len());
    for level in 0..n {
        let build = SUB.with(|s| s.borrow().levels.get(level).map(|l| l.build.clone()));
        let Some(build) = build else { break };
        let rows = build(ws);
        SUB.with(|s| {
            if let Some(l) = s.borrow_mut().levels.get_mut(level) {
                l.rows = rows;
            }
        });
        show(ws, level);
    }
}

/// An arrow, Home, End or Return in a menu.
pub(super) fn key(ws: &Workspace, k: &str) {
    let level = (ws.get_ctx_level().max(0) as usize).min(2);
    let rows = items(ws, level);
    let usable: Vec<i32> = rows.iter().enumerate().filter(|(_, m)| m.kind == 0 || m.kind == 4).map(|(i, _)| i as i32).collect();
    let at = focus(ws, level);
    match k {
        "down" | "up" | "home" | "end" => {
            if usable.is_empty() {
                return;
            }
            let p = usable.iter().position(|i| *i == at);
            let next = match (k, p) {
                ("home", _) => 0,
                ("end", _) => usable.len() - 1,
                ("down", None) => 0,
                ("up", None) => usable.len() - 1,
                (_, None) => 0,
                ("down", Some(p)) => (p + 1) % usable.len(),
                (_, Some(p)) => (p + usable.len() - 1) % usable.len(),
            };
            set_focus(ws, level, usable[next]);
        }
        "right" => {
            if at >= 0 && rows.get(at as usize).is_some_and(|m| m.kind == 4) {
                enter(ws, level, at as usize);
            }
        }
        "left" => {
            if level > 0 {
                clear_below(ws, level - 1);
                ws.set_ctx_level(level as i32 - 1);
            }
        }
        "run" => {
            if at < 0 {
                return;
            }
            if level == 0 {
                ws.invoke_ctx_run(at);
            } else {
                run(ws, level, at as usize);
            }
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ the Screens submenu

/// What the Screens submenu is for.
#[derive(Clone)]
pub(super) enum Target {
    /// Scripture (its own place to go).
    Scripture,
    /// A presentation or playlist in the library ("file:…", "op:…").
    Source(String),
    /// The `k`-th item of a playlist or service.
    Item { list: String, k: usize },
}

/// The screens an item can go to: (id, name), Main first, then the other enabled screens.
fn picks(ui: &Ui) -> Vec<(String, String)> {
    let st = ui.native_settings();
    let mut picks = vec![("main".to_string(), if st.main_name.is_empty() { "Main".to_string() } else { st.main_name.clone() })];
    picks.extend(st.outputs.iter().filter(|o| o.enabled).map(|o| (o.id.clone(), o.name.clone())));
    picks
}

/// Which screens (None: all) the target goes to now.
fn route_of(ui: &Ui, t: &Target) -> Option<Vec<String>> {
    match t {
        Target::Item { list, k } => {
            let it = super::playlists::listed_items(&ui.native_library(), list).get(*k).cloned().unwrap_or_default();
            serde_json::from_value::<Option<Vec<String>>>(it["screens"].clone()).ok().flatten()
        }
        Target::Source(src) => ui.native_route(src),
        Target::Scripture => ui.native_route("scripture"),
    }
}

/// What the ticks in the Screens submenu come to: the screens to save (None: all of them), or
/// None when that wouldn't leave a screen ticked.
pub(super) fn after_toggle(all: &[String], now: Option<&[String]>, id: &str) -> Option<Option<Vec<String>>> {
    let mut cur: Vec<String> = now.map(<[String]>::to_vec).unwrap_or_else(|| all.to_vec());
    // Screens since turned off (or removed) don't count: a route of only those would show nowhere.
    cur.retain(|x| all.contains(x));
    if let Some(p) = cur.iter().position(|x| x == id) {
        cur.remove(p);
    } else {
        cur.push(id.to_string());
    }
    // In the order of the screens.
    cur.sort_by_key(|x| all.iter().position(|a| a == x));
    cur.dedup();
    if cur.is_empty() {
        return None;
    }
    Some((cur.len() < all.len()).then_some(cur))
}

const LAST_ONE: &str = "At least one screen has to stay ticked.";
const ADD_A_SCREEN: &str = "Add another screen in Settings → Screens first (a display or NDI screen), then choose where each presentation goes.";

/// Saves where the target goes, then shows it: the dots, and the lists that draw them.
fn save(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, t: &Target, name: &str, screens: Option<Vec<String>>) {
    let result = match t {
        Target::Item { list, k } => ui.native_playlist_change("screens", serde_json::json!({ "playlist": list, "index": k, "screens": screens })),
        Target::Source(src) => ui.native_set_route(src, screens.clone()),
        Target::Scripture => ui.native_set_route("scripture", screens.clone()),
    };
    match result {
        Ok(()) => {
            let all = picks(ui);
            let names: Vec<String> = all.iter().filter(|(id, _)| screens.as_ref().is_none_or(|s| s.contains(id))).map(|(_, n)| n.clone()).collect();
            let what = if matches!(t, Target::Scripture) { "Scripture".to_string() } else { name.to_string() };
            ws.set_status(format!("“{what}” → {}", if screens.is_none() { "all screens".into() } else { names.join(" + ") }).into());
            match t {
                // A playlist or service item: its slide cards' dots (and the library's) are drawn from the stored entries, so list them again.
                Target::Item { .. } => super::menus::fill(ui, ws, state, true),
                Target::Scripture => super::panels::scripture_dots(ui, ws),
                // The dots in the library.
                Target::Source(_) => ws.invoke_lib_filter_changed(),
            }
        }
        Err(e) => super::fail(ws, e.to_string()),
    }
}

/// Whether there's anything to choose: another screen.
fn screens_to_choose(ui: &Ui) -> bool {
    picks(ui).len() > 1
}

/// The Scripture pane's Screens button: a menu with the Screens submenu already open.
pub(super) fn open_screens_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, x: f32, y: f32, t: Target, name: &str) {
    begin();
    // Only Main: nothing to open, so say what to do first.
    if !screens_to_choose(ui) {
        return ws.set_status(ADD_A_SCREEN.into());
    }
    let screens = screens_parent(ui, state, t, name);
    super::menus::open_menu(ws, x, y, vec![screens]);
    enter(ws, 0, 0);
}

/// "Screens ▸": All screens and each enabled screen. Ticks save at once.
pub(super) fn screens_parent(ui: &Ui, state: &Rc<RefCell<State>>, t: Target, name: &str) -> (String, Option<super::menus::Then>) {
    // Only Main: nothing to choose yet, so say what to do first.
    if !screens_to_choose(ui) {
        return super::menus::item("Screens…", |ws: &Workspace| ws.set_status(ADD_A_SCREEN.into()));
    }
    let (ui, state, name) = (ui.clone(), state.clone(), name.to_string());
    parent("Screens", Rc::new(move |_ws| screens_rows(&ui, &state, &t, &name)))
}

fn screens_rows(ui: &Ui, state: &Rc<RefCell<State>>, t: &Target, name: &str) -> Vec<Row> {
    let screens = picks(ui);
    let route = route_of(ui, t);
    let ids: Vec<String> = screens.iter().map(|(id, _)| id.clone()).collect();
    let on = |id: &str| route.as_ref().is_none_or(|r| r.iter().any(|x| x == id));
    let all_on = ids.iter().all(|id| on(id));
    let mut rows = Vec::new();
    {
        let (ui, state, t, name) = (ui.clone(), state.clone(), t.clone(), name.to_string());
        rows.push(Row::tick("All screens", all_on, move |ws| {
            if all_on {
                return ws.set_status(LAST_ONE.into());
            }
            save(&ui, ws, &state, &t, &name, None);
        }));
    }
    rows.push(Row::line());
    for (id, label) in &screens {
        let (ui, state, t, name, ids, id) = (ui.clone(), state.clone(), t.clone(), name.to_string(), ids.clone(), id.clone());
        rows.push(Row::tick(label, on(&id), move |ws| {
            // Read again: the ticks may have changed since the submenu was made.
            let route = route_of(&ui, &t);
            match after_toggle(&ids, route.as_deref(), &id) {
                Some(screens) => save(&ui, ws, &state, &t, &name, screens),
                None => ws.set_status(LAST_ONE.into()),
            }
        }));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::after_toggle;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn unticking_one_of_all_screens_leaves_the_rest() {
        let all = v(&["main", "left", "lobby"]);
        assert_eq!(after_toggle(&all, None, "left"), Some(Some(v(&["main", "lobby"]))));
    }

    #[test]
    fn ticking_the_last_missing_screen_means_all_screens_again() {
        let all = v(&["main", "left"]);
        assert_eq!(after_toggle(&all, Some(&v(&["main"])), "left"), Some(None));
    }

    #[test]
    fn the_last_screen_cannot_be_unticked() {
        let all = v(&["main", "left"]);
        assert_eq!(after_toggle(&all, Some(&v(&["left"])), "left"), None);
    }

    #[test]
    fn a_screen_turned_off_since_does_not_count_as_ticked() {
        let all = v(&["main", "left"]);
        // Saved for Main + Lobby; Lobby was turned off. Unticking Main must not leave "Lobby" alone.
        assert_eq!(after_toggle(&all, Some(&v(&["main", "lobby"])), "main"), None);
        // Saved for Lobby only (now off): ticking Left gives Left, not Left + Lobby.
        assert_eq!(after_toggle(&all, Some(&v(&["lobby"])), "left"), Some(Some(v(&["left"]))));
        // Ticking the one that is left gives all screens again.
        assert_eq!(after_toggle(&all, Some(&v(&["main", "lobby"])), "left"), Some(None));
    }

    #[test]
    fn ticked_screens_stay_in_the_order_of_the_screens() {
        let all = v(&["main", "left", "lobby"]);
        assert_eq!(after_toggle(&all, Some(&v(&["lobby"])), "main"), Some(Some(v(&["main", "lobby"]))));
    }
}
