//! Services in the native workspace. A service opens in the sidebar to show its sections;
//! picking one shows only its slides, opens what its kind needs in the bottom panel, and
//! new things go into it. The section on screen gets a red dot, and the shown section
//! follows it. Loop sections go round in the show itself (loops.rs).

use super::settings::pending;
use super::{menus, Entry, SettingsData, State, SvcSection, Workspace};
use crate::oplist::{List, Section, SectionKind};
use crate::ui::Ui;
use slint::{ComponentHandle, Model};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    /// Services opened or closed by hand (source → open); the rest follow the default.
    static OPEN: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
    /// What's on screen: (service source, section key, slide).
    static LIVE: RefCell<Option<(String, String, usize)>> = const { RefCell::new(None) };
    /// Presenting now (the sidebar's LIVE marks show only then).
    static PRESENTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The service layout: items listed in the sidebar (false, Items A) or as groups in the grid (true, Items B).
    static GRID_GROUPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Grid groups closed up: (service source, item's place in the list).
    static COLLAPSED: RefCell<std::collections::HashSet<(String, String)>> = RefCell::new(std::collections::HashSet::new());
}

/// Services show their items as groups in the grid (Items B). Sidebar lists
/// (Items A) are kept, switched off: set this to true and the Layout button in the slide area's header comes
/// back (with "service_layout" saved per computer), so people can go back to them.
pub(super) const SIDEBAR_LISTS: bool = false;

pub(super) fn grid_groups() -> bool {
    GRID_GROUPS.with(|g| g.get())
}

pub(super) fn set_grid_groups(on: bool) {
    GRID_GROUPS.with(|g| g.set(on));
}

/// A service item as closed groups remember it: its source and name, so it stays closed when items
/// before it are added, removed or moved (and the same song twice closes together).
fn item_key(x: &crate::deck::ServiceItem) -> String {
    x.list.items.get(x.position).map(|e| format!("{}\u{1}{}", e.src, e.name)).unwrap_or_default()
}

pub(super) fn is_collapsed(src: &str, item: &crate::deck::ServiceItem) -> bool {
    COLLAPSED.with(|c| c.borrow().contains(&(src.to_string(), item_key(item))))
}

/// Opens or closes an item's group in the grid (Items B).
pub(super) fn toggle_collapsed(src: &str, item: &crate::deck::ServiceItem) {
    COLLAPSED.with(|c| {
        let mut c = c.borrow_mut();
        let key = (src.to_string(), item_key(item));
        if !c.remove(&key) {
            c.insert(key);
        }
    });
}

/// Whether a service shows its sections (by hand, else `default`: the next one up).
pub(super) fn is_open(src: &str, default: bool) -> bool {
    OPEN.with(|o| o.borrow().get(src).copied().unwrap_or(default))
}

pub(super) fn set_open(src: &str, open: bool) {
    OPEN.with(|o| o.borrow_mut().insert(src.to_string(), open));
}

/// A service source with a section: "op:abc#3" → ("op:abc", Some("3")).
pub(super) fn split(src: &str) -> (&str, Option<&str>) {
    match src.split_once('#') {
        Some((s, k)) => (s, Some(k)),
        None => (src, None),
    }
}

fn list_of(src: &str) -> Option<List> {
    src.strip_prefix("op:").and_then(crate::oplist::find)
}

/// An item's icon in the sidebar: what kind of thing it is.
pub(super) fn item_icon(src: &str) -> &'static str {
    match src.split(':').next().unwrap_or_default() {
        "song" => "music_note",
        "scripture" => "menu_book",
        "trivia" => "quiz",
        "qr" => "qr_code_2",
        "countdown" => "timer",
        "media" => {
            let lower = src.to_ascii_lowercase();
            if [".mp4", ".mov", ".m4v", ".webm", ".avi", ".mkv"].iter().any(|e| lower.ends_with(e)) { "movie" } else { "image" }
        }
        _ => "description",
    }
}

/// The rows under an open service: a row per section, then Add section…. An open section lists its items (and its
/// lanes' items, under each lane's name), each its own row (Items A).
pub(super) fn section_rows(src: &str, items: &serde_json::Value, row: impl Fn(&str, &str, i32) -> Entry) -> Vec<Entry> {
    let Ok(items) = serde_json::from_value::<Vec<crate::oplist::Entry>>(items.clone()) else { return Vec::new() };
    let list = List { items, ..Default::default() };
    let live = LIVE.with(|l| l.borrow().clone());
    let mut rows: Vec<Entry> = Vec::new();
    for s in list.sections() {
        let key = format!("{src}#{}", s.key());
        let live = PRESENTING.with(|p| p.get()) && live.as_ref().is_some_and(|(ls, lk, _)| ls == src && *lk == s.key());
        // Grid groups (Items B): the sidebar keeps only the sections; the items are groups in the grid.
        let open = !grid_groups() && is_open(&key, false);
        let starts = list.section_start(&s.key()).map(|t| crate::oplist::clock_label(&t)).unwrap_or_default();
        rows.push(Entry { count: s.items.len() as i32, live, open, starts: starts.into(), icon: s.kind.icon().into(), ..row(&s.name, &key, 15) });
        if !open {
            continue;
        }
        for pos in s.items.clone() {
            let e = &list.items[pos];
            rows.push(Entry { icon: item_icon(&e.src).into(), ..row(&e.name, &format!("it:{key}|{pos}"), 17) });
        }
        for lane in s.lanes.iter().filter(|l| !l.items.is_empty()) {
            let name = crate::lanelist::read().into_iter().find(|d| d.id == lane.lane).map_or_else(|| lane.lane.clone(), |d| d.name);
            rows.push(Entry { icon: "view_carousel".into(), ..row(&name, "", 17) });
            for (i, e) in lane.items.iter().enumerate() {
                rows.push(Entry { icon: item_icon(&e.src).into(), ..row(&e.name, &format!("lt:{key}@{}|{i}", lane.lane), 18) });
            }
        }
    }
    rows.push(row("Add section…", &format!("addsec:{src}"), 16));
    rows
}

/// An item row clicked: its section shows and its slides are picked (a lane's item: that lane opens with it picked).
pub(super) fn click_item(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, row: &str) {
    let lane_item = row.starts_with("lt:");
    let Some((place, index)) = row.get(3..).and_then(|r| r.rsplit_once('|')) else { return };
    let Ok(index) = index.parse::<usize>() else { return };
    let (section_row, lane) = match place.split_once('@') {
        Some((s, l)) if lane_item => (s, Some(l)),
        _ => (place, None),
    };
    let (src, Some(key)) = split(section_row) else { return };
    let Some(list) = list_of(src) else { return };
    let Some(s) = list.section(key) else { return };
    if state.borrow().current.as_deref() != Some(src) {
        super::load_slides(ui, ws, state, src, &list.label());
    }
    show_section(ui, ws, state, &list, &s, true);
    if let Some(lane) = lane {
        ws.invoke_lane_tab(lane.into());
        ws.invoke_lane_do("pick".into(), index.to_string().into());
    } else if let Ok((_, _, deck)) = ui.native_deck(src) {
        // That item's slides, picked and scrolled into view.
        let cards: Vec<usize> = deck.iter().enumerate().filter(|(_, x)| x.service_item.as_ref().is_some_and(|i| i.position == index)).map(|(n, _)| n).collect();
        if let Some(first) = cards.first().copied() {
            {
                let mut st = state.borrow_mut();
                st.slide_picks = cards.iter().copied().collect();
                st.slide_lead = Some(first);
                st.slide_anchor = Some(first);
            }
            menus::paint_picks(ws, state);
            ws.invoke_reveal_slide(first as i32);
        }
    }
    menus::fill(ui, ws, state, false);
}

/// Where new things go in the service on show: "id#key" when a section is shown, else "id".
pub(super) fn target(state: &Rc<RefCell<State>>) -> Option<String> {
    // A screen's lane is open: things go into it ("id#key@screen").
    if let Some(t) = super::screens::lane_target(state) {
        return Some(t);
    }
    let st = state.borrow();
    let id = st.current.as_deref()?.strip_prefix("op:")?;
    Some(match &st.focus {
        Some(k) => format!("{id}#{k}"),
        None => id.to_string(),
    })
}

/// Everything in the list on show (no section on its own).
pub(super) fn show_all(ws: &Workspace) {
    ws.set_loop_on(false);
    ws.set_loop_bar_on(false);
    ws.set_lane_bar_on(false);
    ws.set_lane_open(false);
    ws.set_focus_on(false);
    ws.set_focus_block(-1);
    ws.set_focus_next(Default::default());
    ws.set_selected_section(Default::default());
}

/// Main's settings bar and Loop Options show the section's own settings (a screen's tab shows its lane's instead).
pub(super) fn show_settings(ws: &Workspace, list: &List, s: &Section) {
    ws.set_loop_bar_on(s.at.is_some());
    ws.set_loop_on(s.kind == SectionKind::Loop);
    ws.set_loop_every(s.every as i32);
    ws.set_loop_shuffle(s.opts.shuffle);
    ws.set_loop_countdown(s.countdown);
    ws.set_loop_videos_timed(s.opts.videos_timed);
    ws.set_loop_at_end(s.opts.at_end as i32);
    ws.set_loop_cd_at(s.opts.countdown_at as i32);
    ws.set_loop_at_start(s.opts.at_start as i32);
    let start = list.time.as_deref().and_then(crate::oplist::clock).and_then(|t| chrono::NaiveTime::parse_from_str(&t, "%H:%M").ok());
    ws.set_loop_countdown_ok(start.is_some() && list.date.is_some());
    ws.set_loop_countdown_label(match start {
        Some(t) => format!("Countdown to {}", t.format("%-I:%M %p")),
        None => "Countdown (needs a start time)".into(),
    }.into());
}

/// Shows one section of the service on show. `picked`: chosen by hand, so the bottom
/// panel opens what the section needs (not when it follows what's on screen, and not when
/// the Library is open: its pictures may be about to be dragged).
fn show_section(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, list: &List, s: &Section, picked: bool) {
    let current = state.borrow().current.clone().unwrap_or_default();
    let block = state.borrow().block_sections.iter().position(|b| *b == s.key()).map_or(-1, |b| b as i32);
    state.borrow_mut().focus = Some(s.key());
    ws.set_focus_on(true);
    ws.set_focus_block(block);
    let sections = list.sections();
    let next = sections.iter().skip_while(|x| x.key() != s.key()).nth(1);
    ws.set_focus_next(next.map(|n| format!("Up next: {}", n.name)).unwrap_or_default().into());
    ws.set_selected_section(format!("{current}#{}", s.key()).into());
    ws.set_title_text(format!("{} · {}", s.name, list.label()).into());
    show_settings(ws, list, s);
    super::lay_out_blocks(ws, ws.get_grid_cols());
    // The screen tabs over this section (and a screen's lane, if one is open).
    super::screens::refresh(ui, ws, state);
    const LIBRARY: i32 = 0;
    if picked && ws.get_tab() != LIBRARY {
        let tab = match s.kind {
            SectionKind::Worship => Some(2),
            SectionKind::Message => Some(1),
            SectionKind::Announcements => Some(LIBRARY),
            SectionKind::Loop | SectionKind::Other => None,
        };
        if let Some(t) = tab.filter(|t| *t != ws.get_tab()) {
            ws.set_tab(t);
            ws.invoke_tab_changed(t);
        }
    }
}

/// After the slides are listed again: the same section on its own, if it's still there.
/// Lays the cards out either way (show_section does it for a section).
pub(super) fn reshow(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, key: &str) {
    if let Some(list) = list_of(src)
        && let Some(section) = list.section(key)
    {
        show_section(ui, ws, state, &list, &section, false);
    } else {
        super::screens::clear_lanes(ws);
        super::lay_out_blocks(ws, ws.get_grid_cols());
    }
}

/// A click on a service's row: shows all of it (opening it), or closes it when it's
/// already showing all of it.
pub(super) fn click_service(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, name: &str, default_open: bool) {
    let (current, focus) = {
        let st = state.borrow();
        (st.current.clone().unwrap_or_default(), st.focus.clone())
    };
    if current == src && focus.is_none() {
        set_open(src, !is_open(src, default_open));
    } else {
        set_open(src, true);
        if current == src {
            state.borrow_mut().focus = None;
            show_all(ws);
            ws.invoke_slides_top();
            super::screens::clear_lanes(ws);
            if let Some(l) = list_of(src) {
                ws.set_title_text(l.title().into());
            }
            super::lay_out_blocks(ws, ws.get_grid_cols());
        } else {
            super::load_slides(ui, ws, state, src, name);
        }
    }
    menus::fill(ui, ws, state, false);
}

/// A click on a section's row ("op:id#key").
pub(super) fn click_section(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, row: &str) {
    let (src, Some(key)) = split(row) else { return };
    let Some(list) = list_of(src) else { return };
    let Some(s) = list.section(key) else { return };
    // Its list in the sidebar opens; clicking the section shown again closes it.
    let shown = state.borrow().current.as_deref() == Some(src) && state.borrow().focus.as_deref() == Some(key);
    set_open(row, !(shown && is_open(row, false)));
    if state.borrow().current.as_deref() != Some(src) {
        super::load_slides(ui, ws, state, src, &list.label());
    }
    show_section(ui, ws, state, &list, &s, true);
    if !shown {
        ws.invoke_slides_top();
    }
    menus::fill(ui, ws, state, false);
}

/// The section a slide of the list on show is in.
fn section_of_slide(ws: &Workspace, state: &Rc<RefCell<State>>, slide: usize) -> Option<String> {
    let block = ws.get_slides().iter().find(|c| c.index as usize == slide)?.block;
    state.borrow().block_sections.get(usize::try_from(block).ok()?).cloned()
}


/// What's on screen changed: the red dot moves and the shown section follows. True if that opened another section.
pub(super) fn follow_live(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, words: Option<usize>, index: usize, main_item: &(String, u64), presenting: bool) -> bool {
    let here = state.borrow().current.as_deref() == Some(src) && src.starts_with("op:");
    // Main's place in the service. A picture or video leaves the words of an earlier slide up over it, so
    // those words (`words`) only say where Main is when the slide it went to is on other screens.
    let shown = {
        let st = state.borrow();
        let on_main = st.current.as_deref() == Some(main_item.0.as_str()) && st.slide_items.get(index) == Some(&main_item.1);
        if on_main { Some(index) } else { words }
    };
    // What's up on Main in the service shown; the sidebar marks it LIVE only while presenting.
    let now = shown.filter(|_| here).and_then(|n| section_of_slide(ws, state, n).map(|k| (src.to_string(), k, n)));
    let moved = LIVE.with(|l| {
        let mut l = l.borrow_mut();
        let moved = l.as_ref().map(|x| (&x.0, &x.1)) != now.as_ref().map(|x| (&x.0, &x.1));
        *l = now.clone();
        moved
    });
    let list = now.as_ref().and_then(|_| list_of(src));
    let section = now.as_ref().zip(list.as_ref()).and_then(|((_, k, _), l)| l.section(k));
    let was_presenting = PRESENTING.with(|p| p.replace(presenting));
    let mut opened = false;
    if moved {
        // The shown section follows what's on screen when that changes. Present on or off alone doesn't move it:
        // the operator stays on the section they were looking at (0.77.3).
        let focus = state.borrow().focus.clone();
        if let (Some(_), Some(l), Some(s)) = (focus.filter(|f| Some(f) != now.as_ref().map(|n| &n.1)), list.as_ref(), section.as_ref()) {
            show_section(ui, ws, state, l, s, false);
            ws.invoke_slides_top();
            opened = true;
        }
    }
    if moved || was_presenting != presenting {
        // LIVE marks in the sidebar show only while presenting.
        menus::fill(ui, ws, state, false);
    }
    opened
}

/// A Loop setting changed (from the settings bar or Loop Options).
pub(super) fn wire_loop(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
    ws.on_loop_set(move |field, value| {
        let Some(ws) = weak.upgrade() else { return };
        let (src, key) = {
            let st = state.borrow();
            (st.current.clone().unwrap_or_default(), st.focus.clone().unwrap_or_default())
        };
        let (field, value) = (field.to_string(), value.to_string());
        // A screen's tab is open: the same bar and Options change that screen's lane.
        if let Some((lane_key, screen)) = super::screens::open_lane().filter(|(k, _)| *k == key) {
            let s = crate::lanelist::known(&screen);
            let v = serde_json::from_str(&value).unwrap_or_else(|_| serde_json::Value::String(value.clone()));
            change(&ui, &ws, &state, &src, "Changed the lane's settings", |l| l.edit_lane(&lane_key, &s, |x| x.set_opt(&field, &v)));
            return;
        }
        let every_now = list_of(&src).and_then(|l| l.section(&key)).map_or(crate::oplist::LOOP_EVERY, |s| s.every);
        change(&ui, &ws, &state, &src, "Changed the section's settings", |l| match field.as_str() {
            "step" => l.set_section(&key, None, None, Some(crate::oplist::step_every(every_now, value == "1")), None),
            "countdown" => l.set_section(&key, None, None, None, Some(value == "true")),
            "loop" => l.set_looping(&key, value == "true"),
            _ => l.set_loop_opt(&key, &field, serde_json::from_str(&value).unwrap_or(serde_json::Value::Null)),
        });
    });
}

/// The right-click lines for an item in a Loop section: how long it shows, or skip it.
pub(super) fn item_loop_menu(ui: &Arc<Ui>, state: &Rc<RefCell<State>>, list: &str, k: usize) -> Vec<(String, Option<menus::Then>)> {
    let Some(l) = crate::oplist::find(list) else { return Vec::new() };
    let Some(sec) = l.sections().into_iter().find(|s| s.items.contains(&k) && s.kind == SectionKind::Loop) else { return Vec::new() };
    let Some(e) = l.items.get(k) else { return Vec::new() };
    let (secs, skip) = (e.loop_secs(), e.loop_skip());
    let src = format!("op:{}", l.id);
    let act = |s: Option<Option<u32>>, sk: Option<bool>| -> Option<menus::Then> {
        let (ui, state, src) = (ui.clone(), state.clone(), src.clone());
        Some(Box::new(move |ws: &Workspace| { change(&ui, ws, &state, &src, "Changed how long it shows", |l| l.set_item_loop(k, s, sk)); }))
    };
    let mark = |on: bool| if on { "✓ " } else { "" };
    let mut out = vec![menus::line(), (format!("{}Show for Loop Time ({} s)", mark(secs.is_none()), sec.every), act(Some(None), None))];
    for t in [15u32, 30, 60] {
        let label = if t == 60 { "1 Minute".to_string() } else { format!("{t} Seconds") };
        out.push((format!("{}Show for {label}", mark(secs == Some(t))), act(Some(Some(t)), None)));
    }
    out.push((format!("{}Skip in Loop", mark(skip)), act(None, Some(!skip))));
    out
}

/// The right-click line "Don't Show on Stage" for an item of a service (the Stage screen leaves its words out).
pub(super) fn item_stage_menu(ui: &Arc<Ui>, state: &Rc<RefCell<State>>, list: &str, k: usize) -> Vec<(String, Option<menus::Then>)> {
    let Some(l) = crate::oplist::find(list) else { return Vec::new() };
    if !l.is_service() {
        return Vec::new();
    }
    let Some(e) = l.items.get(k).filter(|e| !e.is_section()) else { return Vec::new() };
    let on = e.no_stage();
    let (ui, state, src) = (ui.clone(), state.clone(), format!("op:{}", l.id));
    vec![(
        format!("{}Don't Show on Stage", if on { "✓ " } else { "" }),
        Some(Box::new(move |ws: &Workspace| {
            change(&ui, ws, &state, &src, if on { "Shown on Stage" } else { "Hidden on Stage" }, |l| l.set_item_no_stage(k, !on));
        })),
    )]
}

/// What Undo puts back in a service or playlist: its name, day, time and items (lanes and sections included).
#[derive(Clone, PartialEq)]
struct Kept {
    name: String,
    date: Option<String>,
    time: Option<String>,
    items: Vec<crate::oplist::Entry>,
}

impl Kept {
    fn of(l: &List) -> Kept {
        Kept { name: l.name.clone(), date: l.date.clone(), time: l.time.clone(), items: l.items.clone() }
    }
    fn put(&self, l: &mut List) {
        let k = self.clone();
        (l.name, l.date, l.time, l.items) = (k.name, k.date, k.time, k.items);
    }
}

/// Why Undo or Redo didn't happen.
pub(super) const CHANGED_SINCE: &str = "This service was changed since then, so Undo would lose that work. Change it by hand instead.";

/// A service as it was when a menu or a question opened. Menus name slides and groups by their place, so what was
/// picked is only done if nothing moved since (a teammate's change arriving, say).
pub(super) struct Seen {
    src: String,
    items: Vec<crate::oplist::Entry>,
}

impl Seen {
    pub(super) fn now(src: &str) -> Rc<Seen> {
        Rc::new(Seen { src: src.to_string(), items: list_of(src).map(|l| l.items).unwrap_or_default() })
    }

    /// Whether the service is still the same. Says so when it isn't.
    pub(super) fn still(&self, ws: &Workspace) -> bool {
        let same = list_of(&self.src).is_some_and(|l| l.items == self.items);
        if !same {
            super::fail(ws, "This service just changed, so nothing was done. Try again.");
        }
        same
    }

    /// Menu rows that check first.
    pub(super) fn guard(self: &Rc<Self>, rows: Vec<(String, Option<menus::Then>)>) -> Vec<(String, Option<menus::Then>)> {
        rows.into_iter().map(|(label, then)| {
            let seen = self.clone();
            (label, then.map(|then| -> menus::Then { Box::new(move |ws: &Workspace| if seen.still(ws) { then(ws) }) }))
        }).collect()
    }
}

/// Changes the service or playlist `src`, with Undo and Redo under the name `label`. Undo refuses when it was
/// changed since (here or on another computer), so nobody's later work is lost.
pub(super) fn change(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, label: &str, f: impl FnOnce(&mut List) -> anyhow::Result<()>) -> bool {
    recorded(ui, ws, state, src, label, || apply(ui, ws, state, src, f))
}

/// Runs `change` (which changes the list `src` and shows it again) and makes it something Undo can take back.
/// Says why when it fails.
pub(super) fn recorded(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, label: &str, change: impl FnOnce() -> anyhow::Result<()>) -> bool {
    let id = crate::oplist::split_key(src.trim_start_matches("op:")).0;
    let read = || crate::oplist::find(id).map(|l| Kept::of(&l));
    let before = read();
    if let Err(e) = change() {
        super::fail(ws, e.to_string());
        return false;
    }
    let (Some(before), Some(after)) = (before, read()) else { return true };
    if before == after {
        return true;
    }
    let swap = |from: Kept, to: Kept| {
        let (ui, state, src) = (ui.clone(), state.clone(), format!("op:{id}"));
        move |ws: &Workspace| apply(&ui, ws, &state, &src, |l| {
            anyhow::ensure!(Kept::of(l) == from, CHANGED_SINCE);
            to.put(l);
            Ok(())
        })
    };
    menus::with_undo_result(ws, label, swap(after.clone(), before.clone()), swap(before, after));
    true
}

/// Changes the service or playlist `src` and shows it again, with nothing for Undo (its callers keep their own).
pub(super) fn apply(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, f: impl FnOnce(&mut List) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let Some(id) = src.strip_prefix("op:") else { return Ok(()) };
    let step = std::time::Instant::now();
    ui.native_service_change(id, f)?;
    crate::slow("service change: saved", step);
    let step = std::time::Instant::now();
    if state.borrow().current.as_deref() == Some(src) {
        let name = list_of(src).map(|l| l.label()).unwrap_or_default();
        super::load_slides(ui, ws, state, src, &name);
    }
    crate::slow("service change: slides shown", step);
    let step = std::time::Instant::now();
    menus::fill(ui, ws, state, true);
    crate::slow("service change: lists shown", step);
    Ok(())
}

/// A template's name as Settings → Templates shows it (its file name if it isn't listed; "": None).
pub(super) fn template_name(ui: &Ui, path: &str) -> Option<String> {
    if path.is_empty() || path == crate::deck::NO_TEMPLATE {
        return None;
    }
    ui.native_templates().iter().find(|t| t["path"].as_str() == Some(path)).and_then(|t| t["name"].as_str().map(str::to_string))
        .or_else(|| std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()))
}

/// Opens section `key` and the panel to add from, and says how.
fn open_to_add(ui: &Arc<Ui>, state: &Rc<RefCell<State>>, src: &str, key: &str, name: &str, tab: i32, what: &'static str) -> menus::Then {
    let (ui, state, row, name) = (ui.clone(), state.clone(), format!("{src}#{key}"), name.to_string());
    Box::new(move |ws: &Workspace| {
        click_section(&ui, ws, &state, &row);
        ws.set_tab(tab);
        ws.invoke_tab_changed(tab);
        ws.set_status(format!("Drag {what} into {name}, or right-click it and choose Add to Service.").into());
    })
}

/// The right-click menu of a section's row.
pub(super) fn section_menu(ui: &Arc<Ui>, _ws: &Workspace, state: &Rc<RefCell<State>>, row: &str) -> Vec<(String, Option<menus::Then>)> {
    use super::submenu::group;
    let (src, Some(key)) = split(row) else { return Vec::new() };
    let Some(list) = list_of(src) else { return Vec::new() };
    let Some(s) = list.section(key).filter(|s| s.at.is_some()) else { return Vec::new() };
    let (src, key, name) = (src.to_string(), key.to_string(), s.name.clone());
    type Change = Box<dyn Fn(&mut List, &str) -> anyhow::Result<()>>;
    let act = |label: String, f: Change| -> Option<menus::Then> {
        let (ui, state, src, key) = (ui.clone(), state.clone(), src.clone(), key.clone());
        Some(Box::new(move |ws: &Workspace| { change(&ui, ws, &state, &src, &label, |l| f(l, &key)); }))
    };
    let mark = |on: bool| if on { "✓ " } else { "" };
    let mut out: Vec<(String, Option<menus::Then>)> = Vec::new();
    out.extend(group("Add", || {
        let mut add = vec![
            ("Song…".to_string(), Some(open_to_add(ui, state, &src, &key, &name, 2, "a song"))),
            ("Scripture…".into(), Some(open_to_add(ui, state, &src, &key, &name, 1, "verses"))),
            ("Picture or Video…".into(), Some(open_to_add(ui, state, &src, &key, &name, 0, "a picture or video"))),
        ];
        if list.is_dated() {
            add.push(("Countdown to Start".into(), act(format!("Added a countdown to “{name}”"), Box::new(|l, key| l.add_in(crate::oplist::Entry::new("Countdown", "countdown:"), Some(key))))));
        }
        add.push(menus::line());
        if s.kind == SectionKind::Loop {
            let (ui, src, key) = (ui.clone(), src.clone(), key.clone());
            add.push(("Bible Trivia…".into(), Some(Box::new(move |ws: &Workspace| super::trivia::add(&ui, ws, &src, &key)))));
        }
        {
            let (list, key) = (list.id.clone(), key.clone());
            add.push(("QR Code…".into(), Some(Box::new(move |ws: &Workspace| super::screens::open_qr(ws, super::screens::QrTarget::Section { list, key })))));
        }
        {
            // A code for the congregation's Lyrics page (the songs in the service, on their phones).
            let (ui, list, key) = (ui.clone(), list.id.clone(), key.clone());
            add.push(("Lyrics QR Code…".into(), Some(Box::new(move |ws: &Workspace| {
                super::screens::open_qr(ws, super::screens::QrTarget::Section { list, key });
                ui.native_menu("lyrics_link");
            }))));
        }
        add
    }));
    out.push(menus::line());
    {
        let (ui, state, src, key, name) = (ui.clone(), state.clone(), src.clone(), key.clone(), name.clone());
        out.push(menus::item("Rename…", move |ws: &Workspace| {
            menus::prompt(ws, "Section name", &name.clone(), move |ws, n| {
                change(&ui, ws, &state, &src, &format!("Renamed “{name}” to “{n}”"), |l| l.set_section(&key, Some(&n), None, None, None));
            });
        }));
    }
    if list.is_dated() {
        let starts = list.section_start(&key).map(|t| crate::oplist::clock_label(&t));
        let (ui, state, src, key, name) = (ui.clone(), state.clone(), src.clone(), key.clone(), name.clone());
        let label = starts.as_ref().map_or("Start Time…".to_string(), |t| format!("Start Time: {t}…"));
        let has = starts.is_some();
        out.push(menus::item(&label, move |ws: &Workspace| {
            menus::prompt(ws, &format!("When does {name} start? This is for planning. The screens don't change by themselves."), starts.as_deref().unwrap_or("12:00 PM"), move |ws, typed| {
                change(&ui, ws, &state, &src, &format!("{name} starts at {typed}"), |l| l.set_section_start(&key, &typed));
            });
        }));
        if has {
            out.push(("Remove Start Time".into(), act(format!("Removed the start time of “{}”", s.name), Box::new(|l, key| l.set_section_start(key, "")))));
        }
    }
    out.extend(group("Section Type", || {
        SectionKind::ALL.iter().map(|k| {
            let k = *k;
            (format!("{}{}", mark(k == s.kind), k.label()), act(format!("“{name}” is now {}", k.label()), Box::new(move |l, key| l.set_section(key, None, Some(k), None, None))))
        }).collect()
    }));
    {
        let (ui, state, src, key, name) = (ui.clone(), state.clone(), src.clone(), key.clone(), name.clone());
        let own = list.section_template(&key);
        let label = if own == crate::deck::NO_TEMPLATE {
            "Template: None…".to_string()
        } else {
            // The words the picker uses. Main's own template is named only while it is in the Templates list.
            let main = crate::settings::main_template();
            match (template_name(&ui, &own), ui.native_templates().iter().find(|t| t["path"].as_str() == Some(main.as_str())).and_then(|t| t["name"].as_str())) {
                (Some(n), _) => format!("Template: {n}…"),
                (None, Some(n)) => format!("Template: Same as Main ({n})…"),
                (None, None) => "Template: Same as Main…".into(),
            }
        };
        out.push((label, Some(Box::new(move |ws: &Workspace| {
            let (ui1, state, src, key) = (ui.clone(), state.clone(), src.clone(), key.clone());
            menus::pick_template(&ui, ws, "Template for this section", "Restyles every slide in this section on Main. Same as Main uses Main's template from Settings → Lanes; None keeps each slide's own look.", "Use", &[("Same as Main", ""), ("None", crate::deck::NO_TEMPLATE)], move |ws, path| {
                change(&ui1, ws, &state, &src, &format!("Changed the template of “{name}”"), |l| l.set_section_template(&key, &path));
            });
        }))));
    }
    if s.kind == SectionKind::Loop {
        out.extend(group("Loop", || {
            let mut rows: Vec<_> = [5u32, 8, 10, 15, 20].iter().map(|secs| {
                let secs = *secs;
                (format!("{}Next Slide Every {secs} Seconds", mark(secs == s.every)), act(format!("Next slide every {secs} seconds"), Box::new(move |l, key| l.set_section(key, None, None, Some(secs), None))))
            }).collect();
            // Only a service has a start time to count down to.
            if list.is_dated() {
                let on = s.countdown;
                let label = if list.time.is_some() { format!("{}Countdown to Start", mark(on)) } else { "Countdown to Start (needs a start time)".into() };
                rows.push(menus::line());
                rows.push((label, act("Changed the countdown".into(), Box::new(move |l, key| l.set_section(key, None, None, None, Some(!on))))));
            }
            rows
        }));
    }
    // While presenting: start this section's lanes now (a section with nothing of its own on Main
    // never starts them by showing a slide).
    if !s.lanes.is_empty() && ui.native_state()["output"].as_bool() == Some(true) {
        let (ui, list, key) = (ui.clone(), list.id.clone(), key.clone());
        out.push(("Start This Section's Lanes".into(), Some(Box::new(move |ws: &Workspace| {
            ui.native_start_lanes(&list, &key);
            ws.set_status("Started this section's lanes".into());
        }))));
    }
    // This service's own vMix choice for the section (the Settings → vMix row otherwise).
    if crate::vmix::handle().get().software == crate::vmix::Software::Vmix {
        let (ui, state, src, key) = (ui.clone(), state.clone(), src.clone(), key.clone());
        out.push(super::submenu::parent("vMix", std::rc::Rc::new(move |_ws: &Workspace| vmix_rows(&ui, &state, &src, &key))));
    }
    out.push(menus::line());
    out.push(("Move Up".into(), act(format!("Moved “{name}” up"), Box::new(|l, key| l.move_section(key, -1)))));
    out.push(("Move Down".into(), act(format!("Moved “{name}” down"), Box::new(|l, key| l.move_section(key, 1)))));
    out.push(menus::line());
    let kept = if s.items.is_empty() { "" } else { ". Its items stay in the service" };
    out.push(("Remove Section".into(), act(format!("Removed “{name}”{kept}"), Box::new(|l, key| l.remove_section(key)))));
    out
}

/// The rows of a section's vMix submenu: its own choice of what vMix shows and the stream sound.
fn vmix_rows(ui: &Arc<Ui>, state: &Rc<RefCell<State>>, src: &str, key: &str) -> Vec<super::submenu::Row> {
    use super::submenu::Row;
    let own = list_of(src).and_then(|l| l.vmix_of(key).cloned());
    let (own_shows, own_sound) = (own.as_ref().and_then(|o| o["shows"].as_str()).map(str::to_string), own.as_ref().and_then(|o| o["sound"].as_bool()));
    let set = |field: &'static str, value: Option<serde_json::Value>| -> Option<Rc<dyn Fn(&Workspace)>> {
        let (ui, state, src, key) = (ui.clone(), state.clone(), src.to_string(), key.to_string());
        Some(Rc::new(move |ws: &Workspace| { change(&ui, ws, &state, &src, "Changed what vMix shows", |l| l.set_vmix(&key, field, value.clone())); }))
    };
    let row = |label: &str, checked: bool, run: Option<Rc<dyn Fn(&Workspace)>>| Row { label: label.into(), kind: 0, checkable: true, checked, keep_open: false, run, sub: None };
    let mut rows = vec![row("Use the Settings table", own.is_none(), {
        let (ui, state, src, key) = (ui.clone(), state.clone(), src.to_string(), key.to_string());
        Some(Rc::new(move |ws: &Workspace| {
            change(&ui, ws, &state, &src, "Changed what vMix shows", |l| {
                l.set_vmix(&key, "shows", None)?;
                l.set_vmix(&key, "sound", None)
            });
        }))
    })];
    rows.push(Row::line());
    for s in crate::vmix::Shows::ALL {
        rows.push(row(s.label(), own_shows.as_deref() == Some(s.key()), set("shows", Some(s.key().into()))));
    }
    rows.push(Row::line());
    rows.push(row("Stream sound on", own_sound == Some(true), set("sound", Some(true.into()))));
    rows.push(row("Stream sound off", own_sound == Some(false), set("sound", Some(false.into()))));
    rows
}

/// New trivia: the Bible picked in Scripture and the usual settings (no questions yet).
pub(super) fn new_trivia(ui: &Arc<Ui>) -> crate::deck::TriviaSpec {
    let prefs = ui.native_scripture_prefs();
    let bible: String = prefs.get("op.sc.bible").and_then(|v| v.as_str()).and_then(|s| serde_json::from_str(s).ok()).unwrap_or_else(|| "KJV".into());
    crate::deck::TriviaSpec::new(&bible)
}

/// Add section…: a name, then its kind (guessed from the name; changed by right-click).
pub(super) fn add_section(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str) {
    let after = state.borrow().focus.clone().filter(|_| state.borrow().current.as_deref() == Some(src));
    let (ui, state, src) = (ui.clone(), state.clone(), src.to_string());
    menus::prompt(ws, "New section", "", move |ws, name| {
        let kind = SectionKind::guess(&name);
        // A presentation's first section of its own: its slides become the section before it.
        let src = if src.starts_with("file:") {
            match super::presentations::list_for(&ui, &src) {
                Ok(list) => list,
                Err(e) => return super::fail(ws, e.to_string()),
            }
        } else {
            src.clone()
        };
        change(&ui, ws, &state, &src, &format!("Added “{}” ({})", name.trim(), kind.label()), |l| l.add_section(&name, kind, after.as_deref()).map(|_| ()));
    });
}

// ------------------------------------------------------------------ Settings → Services

/// Settings → Services: the sections new services start with.
pub(super) fn fill_settings(ws: &Workspace) {
    let rows: Vec<SvcSection> = pending::starts()
        .into_iter()
        .map(|s| SvcSection { name: s.name.clone().into(), kind: s.kind.label().into(), icon: s.kind.icon().into(), lanes: super::screens_settings::start_lanes_text(&s.lanes).into() })
        .collect();
    ws.global::<SettingsData>().set_svc_sections(slint::ModelRc::new(slint::VecModel::from(rows)));
}

/// The Trivia folder's Edit Questions: the church's own trivia questions.
pub(super) fn fill_trivia(ws: &Workspace) {
    let rows: Vec<super::TrivQ> = pending::trivia()
        .custom
        .into_iter()
        .map(|c| super::TrivQ { question: c.question.into(), answer: c.answer.into(), wrong: c.wrong.join(", ").into() })
        .collect();
    ws.global::<SettingsData>().set_triv(slint::ModelRc::new(slint::VecModel::from(rows)));
}

/// "Moses, Abraham , David" as up to three wrong answers.
fn wrong_list(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|w| !w.is_empty()).take(3).map(String::from).collect()
}

/// Changes the starting sections (Save writes them) and shows them again.
fn change_settings(ws: &Workspace, f: impl FnOnce(&mut Vec<crate::servicesections::StartSection>)) {
    pending::change_starts(ws, f);
    fill_settings(ws);
}

pub(super) fn wire_settings(ws: &Workspace) {
    super::screens_settings::wire(ws);
    let g = ws.global::<SettingsData>();
    let weak = ws.as_weak();
    g.on_triv_edit(move |i, field, value| {
        let Some(ws) = weak.upgrade() else { return };
        // Saved without filling the list again, so the field keeps the cursor. A
        // question or answer left empty isn't saved until it has words again.
        let i = i as usize;
        let ok = pending::trivia().custom.get(i).is_some()
            && match field.as_str() {
                "question" | "answer" => !value.trim().is_empty(),
                "wrong" => true,
                _ => false,
            };
        if ok {
            pending::change_trivia(&ws, |store| {
                let c = &mut store.custom[i];
                match field.as_str() {
                    "question" => c.question = value.trim().to_string(),
                    "answer" => c.answer = value.trim().to_string(),
                    _ => c.wrong = wrong_list(&value),
                }
            });
        }
    });
    let weak = ws.as_weak();
    g.on_triv_remove(move |i| {
        let Some(ws) = weak.upgrade() else { return };
        pending::change_trivia(&ws, |store| {
            if (i as usize) < store.custom.len() {
                store.custom.remove(i as usize);
            }
        });
        fill_trivia(&ws);
    });
    let weak = ws.as_weak();
    g.on_triv_add(move || {
        let Some(ws) = weak.upgrade() else { return };
        let g = ws.global::<SettingsData>();
        let (q, a) = (g.get_triv_q().trim().to_string(), g.get_triv_a().trim().to_string());
        if q.is_empty() || a.is_empty() {
            g.set_triv_note("Type a question and its answer, then click Add.".into());
            return;
        }
        let wrong = wrong_list(&g.get_triv_w());
        pending::change_trivia(&ws, |store| {
            store.custom.push(churchshow::trivia::Custom { id: crate::deck::new_seed().to_string(), question: q, answer: a, wrong })
        });
        g.set_triv_q("".into());
        g.set_triv_a("".into());
        g.set_triv_w("".into());
        g.set_triv_note("".into());
        fill_trivia(&ws);
    });
    let weak = ws.as_weak();
    g.on_svc_rename(move |i, name| {
        let Some(ws) = weak.upgrade() else { return };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        // Saved without filling the list again, so the field keeps the cursor.
        pending::change_starts(&ws, |list| {
            if let Some(row) = list.get_mut(i as usize) {
                row.name = name;
            }
        });
    });
    let weak = ws.as_weak();
    g.on_svc_kind(move |i| {
        let Some(ws) = weak.upgrade() else { return };
        change_settings(&ws, |l| {
            if let Some(row) = l.get_mut(i as usize) {
                let at = SectionKind::ALL.iter().position(|k| *k == row.kind).unwrap_or(0);
                row.kind = SectionKind::ALL[(at + 1) % SectionKind::ALL.len()];
            }
        });
    });
    let weak = ws.as_weak();
    g.on_svc_move(move |i, by| {
        let Some(ws) = weak.upgrade() else { return };
        change_settings(&ws, |l| {
            let (i, j) = (i as usize, (i + by) as usize);
            if i < l.len() && j < l.len() {
                l.swap(i, j);
            }
        });
    });
    let weak = ws.as_weak();
    g.on_svc_remove(move |i| {
        let Some(ws) = weak.upgrade() else { return };
        change_settings(&ws, |l| {
            if (i as usize) < l.len() {
                l.remove(i as usize);
            }
        });
    });
    let weak = ws.as_weak();
    g.on_svc_add(move |name| {
        let Some(ws) = weak.upgrade() else { return };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        change_settings(&ws, |l| l.push(crate::servicesections::StartSection::new(&name, SectionKind::guess(&name))));
    });
    let weak = ws.as_weak();
    g.on_svc_reset(move || {
        let Some(ws) = weak.upgrade() else { return };
        change_settings(&ws, |l| *l = crate::servicesections::defaults());
    });
}

// ------------------------------------------------------------------ one routing model in services

/// A service being opened for the first time since the screen tabs became the only routing: items set
/// to only some screens move into those screens' lanes (once; the service remembers), with a notice and Undo.
pub(super) fn convert_on_open(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, id: &str) {
    let Some(before) = crate::oplist::find(id).filter(|l| l.is_service() && l.extra.get("lanes_converted").and_then(|v| v.as_bool()) != Some(true)) else { return };
    let Some(c) = crate::oplist::conversion(&before, &crate::settings::Settings::load().screens_here()) else { return };
    let to_store = c.after.clone();
    if let Err(e) = ui.native_service_change(id, move |l| {
        *l = to_store;
        Ok(())
    }) {
        return eprintln!("warning: couldn't move items into lanes: {e}");
    }
    if c.moved == 0 {
        return;
    }
    // Undo puts the items back but keeps the marker, so it never converts again.
    let swap = |ui: Arc<Ui>, state: Rc<RefCell<State>>, id: String, from: List, to: List| {
        move |ws: &Workspace| {
            let Some(to) = crate::oplist::swap_if_unchanged(crate::oplist::find(&id).as_ref(), &from, &to) else {
                return ws.set_status("This service changed since, so that can't be undone or redone.".into());
            };
            match ui.native_service_change(&id, |l| {
                *l = to.clone();
                Ok(())
            }) {
                Ok(()) => super::load_slides(&ui, ws, &state, &format!("op:{id}"), ""),
                Err(e) => super::fail(ws, e.to_string()),
            }
        }
    };
    let n = c.moved;
    menus::with_undo(
        ws,
        &format!("{n} item{} moved into lanes: {}", if n == 1 { "" } else { "s" }, c.screens.join(", ")),
        swap(ui.clone(), state.clone(), id.to_string(), c.after.clone(), c.undone.clone()),
        swap(ui.clone(), state.clone(), id.to_string(), c.undone, c.after),
    );
}
