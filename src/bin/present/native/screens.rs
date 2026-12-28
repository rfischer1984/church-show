//! Screens, lanes, alerts and stage messages in the native workspace: the tabs over a service
//! section and a screen's lane, the QR code window, the live area's screen list, and the
//! Alerts menu (alerts and stage messages). The rules are in lanes.rs and alerts.rs.

use super::{fail, menus, services, LaneRow, LaneTab, LaneTone, ScreenRow, State, Workspace};
use super::service_clips::{clip_for, EditKind};
use crate::deck::{QrSpec, QR_BACKGROUNDS};
use crate::oplist::{lane_for, Entry, Lane, LaneMode, List, Screen};
use crate::team_live::LibraryScope;
use crate::proxy::Proxy;
use crate::ui::Ui;
use crate::Ev;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static LANE_PREVIEWS: AtomicU64 = AtomicU64::new(0);

fn view_pref(screen: &str) -> String {
    format!("lane_view:{screen}")
}

fn lane_previews(
    ui: &Arc<Ui>, ws: &Workspace, list: Arc<List>, scope: LibraryScope, lane: Lane, generation: u64,
) {
    let (ui, weak) = (ui.clone(), ws.as_weak());
    std::thread::spawn(move || {
        if LANE_PREVIEWS.load(Ordering::Relaxed) != generation {
            return;
        }
        let id = list.id.clone();
        let Ok(slides) = ui.native_lane_deck(list, scope, &lane) else { return };
        // A tile for each slide: which item it's from, and the part of the song or presentation it is.
        let mut parts: Vec<Vec<String>> = vec![Vec::new(); lane.items.len()];
        for slide in &slides {
            if let Some(of) = slide.service_item.as_ref().and_then(|item| parts.get_mut(item.position)) {
                of.push(slide.group.clone());
            }
        }
        let (tiles, items, wk) = (parts.clone(), lane.items.clone(), weak.clone());
        if slint::invoke_from_event_loop(move || {
            let Some(ws) = wk.upgrade().filter(|_| LANE_PREVIEWS.load(Ordering::Relaxed) == generation) else { return };
            if ws.get_lane_open() && !ws.get_lane_list_view() {
                LANE_PARTS.with_borrow_mut(|known| {
                    known.clear();
                    known.extend(items.iter().zip(&tiles).map(|(e, t)| (e.src.clone(), t.clone())));
                });
                let rows = lane_rows(&items, &tiles);
                let now = ws.get_lane_rows();
                // The same tiles as already shown stay, so nothing flickers.
                if !now.iter().map(|r| (r.item, r.slide, r.count, r.detail)).eq(rows.iter().map(|r| (r.item, r.slide, r.count, r.detail.clone()))) {
                    ws.set_lane_rows(ModelRc::new(VecModel::from(rows)));
                    mark_picked(&ws);
                }
            }
        }).is_err() {
            return;
        }
        let mut drawn = vec![0usize; parts.len()];
        for slide in slides {
            if LANE_PREVIEWS.load(Ordering::Relaxed) != generation {
                return;
            }
            let Some(item) = slide.service_item.as_ref().map(|item| item.position).filter(|i| *i < parts.len()) else { continue };
            let index = parts[..item].iter().map(|p| p.len().max(1)).sum::<usize>() + drawn[item];
            drawn[item] += 1;
            if slide.source.starts_with("countdown:") {
                continue;
            }
            let Ok(png) = ui.render_thumbnail(&slide, 320) else { continue };
            let Some(pixels) = super::png_pixels(&png) else { continue };
            let (weak, id) = (weak.clone(), id.clone());
            if slint::invoke_from_event_loop(move || {
                if LANE_PREVIEWS.load(Ordering::Relaxed) != generation {
                    return;
                }
                let Some(ws) = weak.upgrade() else { return };
                if !ws.get_lane_open() || ws.get_lane_list_view() {
                    return;
                }
                if scope == LibraryScope::Team && crate::teams::team_of(&id).is_none() {
                    clear_lanes(&ws);
                    return;
                }
                let rows = ws.get_lane_rows();
                if let Some(mut row) = rows.row_data(index) {
                    row.thumb = slint::Image::from_rgba8(pixels);
                    rows.set_row_data(index, row);
                }
            }).is_err() {
                return;
            }
        }
    });
}

thread_local! {
    /// Each lane item's slides as last read (by source), so its tiles are there at once when the lane is shown again.
    static LANE_PARTS: RefCell<std::collections::HashMap<String, Vec<String>>> = RefCell::default();
}

/// The open lane's tiles: one for each slide of each item (`parts`: the name of the part each slide is in).
/// An item with nothing read yet has one tile.
fn lane_rows(items: &[Entry], parts: &[Vec<String>]) -> Vec<LaneRow> {
    let mut rows = Vec::new();
    for (i, entry) in items.iter().enumerate() {
        let of = parts.get(i).map(Vec::as_slice).unwrap_or_default();
        let count = of.len().max(1);
        for k in 0..count {
            let detail = match of.get(k).filter(|_| count > 1) {
                Some(part) if part.is_empty() => format!("Slide {} of {count}", k + 1),
                Some(part) => format!("{part} · {} of {count}", k + 1),
                None => item_detail(entry),
            };
            rows.push(LaneRow { name: entry.name.as_str().into(), detail: detail.into(), thumb: Default::default(), item: i as i32, slide: k as i32, count: count as i32 });
        }
    }
    rows
}

/// Outlines the picked tile.
fn mark_picked(ws: &Workspace) {
    let open = open_lane();
    let picked = LANE_PICKED.with_borrow(|p| p.clone()).filter(|p| open.as_ref().is_some_and(|o| o.0 == p.0 && o.1 == p.1));
    let at = picked.and_then(|(_, _, item, slide)| {
        let rows = ws.get_lane_rows();
        rows.iter().position(|r| r.item == item as i32 && r.slide == slide as i32).or_else(|| rows.iter().position(|r| r.item == item as i32))
    });
    ws.set_lane_picked(at.map_or(-1, |i| i as i32));
}

/// Where a new QR code item goes.
#[derive(Clone)]
pub(super) enum QrTarget {
    /// A screen's lane in a service section.
    Lane { list: String, key: String, screen: String },
    /// A service section's own items.
    Section { list: String, key: String },
    /// A starting section in Settings → Services (by place), and its starting lane for a screen.
    Start { index: usize, screen: String },
}

thread_local! {
    static QR: RefCell<Option<QrTarget>> = const { RefCell::new(None) };
    /// The section and screen whose lane is open (reset when another section is shown).
    static LANE: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// The lane tile clicked last: (section key, lane id, item number). Edit works on it.
    static LANE_PICKED: RefCell<Option<(String, String, usize, usize)>> = const { RefCell::new(None) };
    /// The Team service whose lane rows are displayed, independent of the toolbar's access badge.
    static LANE_TEAM_SERVICE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The live area's screen list, changed in place (see `set_screen_rows`).
    static SCREEN_ROWS: RefCell<Option<Rc<VecModel<ScreenRow>>>> = const { RefCell::new(None) };
    /// The tabs over the section shown, in order, and what each needs for its status chip.
    static TAB_WATCH: RefCell<Vec<TabWatch>> = const { RefCell::new(Vec::new()) };
}

fn item_detail(e: &Entry) -> String {
    let s = e.src.as_str();
    let kind = if s.starts_with("qr:") {
        "QR code"
    } else if s.starts_with("countdown:") {
        "Countdown"
    } else if s.starts_with("song:") {
        "Song"
    } else if s.starts_with("scripture:") {
        "Bible"
    } else if s.starts_with("trivia:") {
        "Trivia"
    } else if s.starts_with("media:") {
        "Media"
    } else {
        "Presentation"
    };
    match e.loop_secs() {
        Some(n) => format!("{kind} · {n} s"),
        None => kind.into(),
    }
}

/// A lane tab: the lane, and the ids of this computer's screens in it with their colours (the dots on its
/// tab; the first one is the lane's colour).
struct TabLane {
    lane: crate::lanelist::LaneDef,
    ids: Vec<String>,
    dots: Vec<slint::Color>,
}

/// What a lane tab needs to say what its lane is doing now (see `tab_status`).
struct TabWatch {
    /// The lane's screens on this computer; empty for Main.
    ids: Vec<String>,
    /// Main's tab, a lane with its own items or blank here, or one that shows Main here.
    main: bool,
    has_lane: bool,
    /// Where its lane comes from: "service#section".
    from: String,
}

fn screen_color(st: &crate::settings::Settings, id: &str) -> slint::Color {
    st.screen(id).and_then(|s| super::hex(s.color)).unwrap_or_default()
}

/// The screens a section can give a lane (everything in Settings → Screens; Stage only shows text).
fn lane_screens(st: &crate::settings::Settings, here: &[Screen]) -> Vec<TabLane> {
    crate::lanelist::read()
        .into_iter()
        .map(|lane| {
            let mine: Vec<&Screen> = here.iter().filter(|s| s.lane == lane.id).collect();
            TabLane { ids: mine.iter().map(|s| s.id.clone()).collect(), dots: mine.iter().map(|s| screen_color(st, &s.id)).collect(), lane }
        })
        .collect()
}


pub(super) fn clear_lanes(ws: &Workspace) {
    LANE_PREVIEWS.fetch_add(1, Ordering::Relaxed);
    LANE.with(|lane| lane.borrow_mut().take());
    LANE_TEAM_SERVICE.with(|service| service.borrow_mut().take());
    ws.set_lane_open(false);
    ws.set_lane_bar_on(false);
    ws.set_lane_rows(ModelRc::default());
    ws.set_lane_tabs(ModelRc::default());
    TAB_WATCH.with(|w| w.borrow_mut().clear());
}

pub(super) fn clear_revoked_lane(ws: &Workspace) -> bool {
    let revoked = LANE_TEAM_SERVICE.with(|service| {
        service.borrow().as_deref().is_some_and(|id| crate::teams::team_of(id).is_none())
    });
    if revoked {
        clear_lanes(ws);
    }
    revoked
}

/// The tabs over a service section and the open lane, for the section shown (called whenever it is shown again).
pub(super) fn refresh(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let generation = LANE_PREVIEWS.fetch_add(1, Ordering::Relaxed) + 1;
    let (current, focus) = {
        let st = state.borrow();
        (st.current.clone().unwrap_or_default(), st.focus.clone())
    };
    let list = current.strip_prefix("op:").and_then(crate::oplist::find_scoped).filter(|(list, _)| list.is_service());
    let (Some((list, scope)), Some(key)) = (list, focus) else { return clear_lanes(ws) };
    if scope == LibraryScope::Team && crate::teams::team_of(&list.id).is_none() {
        return clear_lanes(ws);
    }
    let Some(section) = list.section(&key).filter(|s| s.at.is_some()) else { return clear_lanes(ws) };
    let st = ui.native_settings();
    let here = st.screens_here();
    let screens = lane_screens(&st, &here);
    if screens.is_empty() {
        return clear_lanes(ws);
    }
    // Another section: back to the Main tab.
    let open = LANE.with(|l| l.borrow().clone()).filter(|(k, s)| *k == key && screens.iter().any(|x| x.lane.id == *s)).map(|x| x.1);
    LANE.with(|l| *l.borrow_mut() = open.clone().map(|s| (key.clone(), s)));
    // The picked tile belongs to the lane open now (or none).
    mark_picked(ws);
    let lane_of = |id: &str| lane_for(&section.lanes, id);
    // Which of this computer's screens show Main in this section: the ones with no lane in force (or an empty one).
    let sections = list.sections();
    let at = sections.iter().position(|s| s.key() == key).unwrap_or(0);
    // What each screen here does in this section, as the player works it out (kept lanes included).
    let plans = crate::lanes::plan(&sections, at, &here);
    let own_lane = |id: &str| plans.get(id).filter(|p| p.mode != LaneMode::Main);
    let shows_main: Vec<&Screen> = here.iter().filter(|screen| own_lane(&screen.id).is_none()).collect();
    let count = |n: usize| if n == 1 { "1 item".to_string() } else { format!("{n} items") };
    let mut tabs = vec![LaneTab {
        id: "".into(),
        name: "Main".into(),
        card: format!("All screens · {}", count(section.items.len())).into(),
        color: super::hex("#4f8dff").unwrap_or_default(),
        on: open.is_none(),
        dots: ModelRc::new(VecModel::from(shows_main.iter().map(|s| screen_color(&st, &s.id)).collect::<Vec<_>>())),
        ..Default::default()
    }];
    let mut watch = vec![TabWatch { ids: Vec::new(), main: true, has_lane: true, from: String::new() }];
    for t in &screens {
        let (id, name) = (&t.lane.id, &t.lane.name);
        // The lane in force here: this section's, or one kept from an earlier section.
        let in_force = crate::oplist::effective_lane(&sections, at, id);
        let plan = t.ids.iter().find_map(|i| own_lane(i));
        let card = match (in_force, t.ids.is_empty()) {
            (_, true) => "No screens on this computer".to_string(),
            // A lane with no items yet: its screens show Main, same as a section without this lane.
            (Some((_, l)), false) if l.is_empty() => "Shows Main here".into(),
            (Some((j, l)), false) if j != at => format!("{} · kept from {}", l.summary(), sections[j].name),
            (Some((_, l)), false) => l.summary(),
            (None, false) => "Shows Main here".into(),
        };
        watch.push(TabWatch { ids: t.ids.clone(), main: false, has_lane: plan.is_some(), from: plan.map(|p| format!("{}#{}", list.id, p.section_key)).unwrap_or_default() });
        tabs.push(LaneTab {
            id: id.as_str().into(),
            name: name.as_str().into(),
            words: name.trim().contains(char::is_whitespace),
            card: card.into(),
            color: t.dots.first().copied().or_else(|| super::hex("#a46bff")).unwrap_or_default(),
            on: open.as_deref() == Some(id.as_str()),
            dots: ModelRc::new(VecModel::from(t.dots.clone())),
            ..Default::default()
        });
    }
    drop(st);
    TAB_WATCH.with(|x| *x.borrow_mut() = watch);
    ws.set_lane_tabs(ModelRc::new(VecModel::from(tabs)));
    // Each tab says what its lane is doing now; the live tick keeps it current.
    lane_status(ws, &ui.native_state());
    ws.set_lane_bar_on(true);
    match open.as_deref().and_then(|s| screens.iter().find(|x| x.lane.id == s)).map(|t| (&t.lane.id, &t.lane.name)) {
        Some((id, name)) => {
            let lane = lane_of(id);
            ws.set_lane_screen_name(name.as_str().into());
            ws.set_lane_mode(lane.map_or(0, |l| match l.mode {
                LaneMode::Items => 0,
                LaneMode::Main => 1,
                LaneMode::Blank => 2,
            }));
            ws.set_lane_keep(lane.is_some_and(|l| l.keep));
            // The service's lane template, else the lane's own from Settings → Lanes (what the screens use).
            let tpl = lane.as_ref().map(|l| l.template.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| crate::lanelist::template(id));
            let name = if tpl == crate::deck::NO_TEMPLATE { "None".to_string() } else { services::template_name(ui, &tpl).unwrap_or_default() };
            ws.set_lane_template(name.into());
            // The bar and Options show this lane's own settings (the same controls Main's section uses).
            let l = lane.cloned().unwrap_or_else(|| crate::oplist::Lane::new(id));
            ws.set_loop_every(l.every as i32);
            ws.set_loop_shuffle(l.shuffle);
            ws.set_loop_countdown(l.countdown);
            ws.set_loop_videos_timed(l.videos_timed);
            ws.set_loop_at_end(u8::from(l.at_end).into());
            ws.set_loop_cd_at(l.countdown_at as i32);
            ws.set_loop_at_start(0);
            ws.set_lane_list_view(ui.native_pref(&view_pref(id)).as_deref() == Some("list"));
            // The list has a row for each item; the tiles show every slide.
            let known: Vec<Vec<String>> = if ws.get_lane_list_view() { Vec::new() } else {
                LANE_PARTS.with_borrow(|k| l.items.iter().map(|e| k.get(&e.src).cloned().unwrap_or_default()).collect())
            };
            ws.set_lane_items(l.items.len() as i32);
            ws.set_lane_rows(ModelRc::new(VecModel::from(lane_rows(&l.items, &known))));
            mark_picked(ws);
            ws.set_lane_open(true);
            LANE_TEAM_SERVICE.with(|service| {
                *service.borrow_mut() = (scope == LibraryScope::Team).then(|| list.id.clone());
            });
            if !ws.get_lane_list_view() && l.mode != LaneMode::Blank && !l.items.is_empty() {
                lane_previews(ui, ws, Arc::new(list), scope, l, generation);
            }
        }
        None => {
            // Main's tab: the bar shows the section's own settings again (not the lane last shown).
            services::show_settings(ws, &list, &section);
            LANE_TEAM_SERVICE.with(|service| service.borrow_mut().take());
            ws.set_lane_open(false);
        }
    }
}

/// Edit on a lane tile (the one clicked last): the service's own copy of a presentation, Bible passage or
/// picture takes the item's place in the lane and opens in the slide editor (docs/screen-lanes.md).
pub(super) fn edit_picked(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let Some((key, lane, i, slide)) = LANE_PICKED.with(|p| p.borrow().clone()).filter(|(k, l, _, _)| open_lane().is_some_and(|(ok, ol)| ok == *k && ol == *l)) else {
        return ws.set_status("Click a tile first, then Edit.".into());
    };
    let Some(id) = state.borrow().current.as_deref().and_then(|c| c.strip_prefix("op:")).map(str::to_string) else { return };
    if crate::teams::team_of(&id).is_some() {
        return ws.set_status("Lane items of a team service are edited in the team library.".into());
    }
    let Some(entry) = crate::oplist::find(&id).and_then(|l| l.lane(&key, &lane)).and_then(|l| l.items.get(i).cloned()) else {
        return ws.set_status("That item isn't there any more.".into());
    };
    if EditKind::of(&entry.src) != EditKind::Clip {
        return ws.set_status(format!("“{}” has no slides to edit here. Use its own options in the service.", entry.name).into());
    }
    let new_src = match clip_for(ui, &entry.src, &entry.name) {
        Ok((src, _)) => src,
        Err(e) => return fail(ws, format!("Can't edit “{}”: {e}", entry.name)),
    };
    if new_src != entry.src {
        let src_for = new_src.clone();
        services::change(ui, ws, state, &format!("op:{id}"), "Made this lane's own copy", move |l| {
            l.edit_lane(&key, &lane, |x| {
                let item = x.items.get_mut(i).ok_or_else(|| anyhow::anyhow!("that item isn't there any more"))?;
                item.src = src_for;
                Ok(())
            })
        });
        ws.set_status(format!("Editing this lane's own copy of “{}”. The original doesn't change.", entry.name).into());
    }
    super::open_editor(ui, ws, state, &new_src, slide, None);
}

/// The lane open now: (section key, screen id).
pub(super) fn open_lane() -> Option<(String, String)> {
    LANE.with(|l| l.borrow().clone())
}

/// Where new things go when a lane is open: "list#section@screen"; else None.
pub(super) fn lane_target(state: &Rc<RefCell<State>>) -> Option<String> {
    let (key, screen) = LANE.with(|l| l.borrow().clone())?;
    let st = state.borrow();
    let id = st.current.as_deref()?.strip_prefix("op:")?;
    (st.focus.as_deref() == Some(key.as_str())).then(|| format!("{id}#{key}@{screen}"))
}

/// The QR code window, for a place it will go.
pub(super) fn open_qr(ws: &Workspace, target: QrTarget) {
    QR.with(|q| *q.borrow_mut() = Some(target));
    ws.set_qr_link("".into());
    ws.set_qr_caption("".into());
    ws.set_qr_bg(0);
    ws.set_qr_note("".into());
    ws.set_qr_bg_names(ModelRc::new(VecModel::from(QR_BACKGROUNDS.iter().map(|(n, _)| (*n).into()).collect::<Vec<slint::SharedString>>())));
    ws.set_qr_open(true);
}

pub(super) fn wire(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    {
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        ws.on_lane_view_changed(move || {
            let (Some(ws), Some((_, screen))) = (weak.upgrade(), open_lane()) else { return };
            ui.native_set_pref(&view_pref(&screen), if ws.get_lane_list_view() { "list" } else { "tiles" });
            refresh(&ui, &ws, &state);
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_lane_tab(move |id| {
            let Some(ws) = weak.upgrade() else { return };
            let key = state.borrow().focus.clone().unwrap_or_default();
            LANE.with(|l| *l.borrow_mut() = (!id.is_empty()).then(|| (key, id.to_string())));
            refresh(&ui, &ws, &state);
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_edit_lanes(move || {
            if let Some(ws) = weak.upgrade() {
                super::settings::open_at(&ws, super::settings::page::LANES);
            }
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_lane_do(move |what, value| {
            let Some(ws) = weak.upgrade() else { return };
            lane_do(&ui, &ws, &state, &what, &value);
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_qr_done(move |ok| {
            let Some(ws) = weak.upgrade() else { return };
            if !ok {
                QR.with(|q| q.borrow_mut().take());
                return ws.set_qr_open(false);
            }
            let bg = QR_BACKGROUNDS.get(ws.get_qr_bg().max(0) as usize).map_or(QR_BACKGROUNDS[0].1, |b| b.1);
            let mut spec = QrSpec { link: ws.get_qr_link().to_string(), caption: ws.get_qr_caption().to_string(), background: bg.into() };
            // This computer's Lyrics page: kept as "the Lyrics page", not as today's network address.
            if spec.link.trim() == crate::remote::lyrics_url() {
                spec.link = crate::deck::LYRICS_LINK.into();
            }
            if let Err(e) = spec.check() {
                return ws.set_qr_note(e.to_string().into());
            }
            let Some(target) = QR.with(|q| q.borrow_mut().take()) else { return ws.set_qr_open(false) };
            ws.set_qr_open(false);
            add_qr(&ui, &ws, &state, target, Entry::new(&spec.title(), &spec.source()));
        });
    }
    {
        let proxy = proxy.clone();
        ws.on_screen_act(move |id, act| {
            let ev = match (id.as_str(), act.as_str()) {
                ("stage", "clear") => Ev::StageMessageClear,
                ("stage", _) => return,
                // Show Main ends the screen's lane (on the main screen, when it is in one that is playing).
                (id, "main") => Ev::ScreenMain(id.to_string()),
                (id, _) => Ev::ScreenClear(id.to_string()),
            };
            let _ = proxy.send_event(ev);
        });
    }
}

fn add_qr(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, target: QrTarget, entry: Entry) {
    match target {
        QrTarget::Lane { list, key, screen } => {
            let lane = crate::lanelist::known(&screen);
            services::change(ui, ws, state, &format!("op:{list}"), "Added the QR code", |l| l.lane_add(&key, &lane, entry));
        }
        QrTarget::Section { list, key } => {
            services::change(ui, ws, state, &format!("op:{list}"), "Added the QR code", |l| l.add_in(entry, Some(&key)));
        }
        QrTarget::Start { index, screen } => {
            super::screens_settings::edit_start(ws, index, &screen, |l| {
                l.mode = LaneMode::Items;
                l.items.push(entry);
            });
            ws.set_status("Added the QR code".into());
        }
    }
}

/// A button in the open lane's panel.
fn lane_do(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, what: &str, value: &str) {
    let Some((key, screen)) = LANE.with(|l| l.borrow().clone()) else { return };
    let Some(id) = state.borrow().current.as_deref().and_then(|c| c.strip_prefix("op:")).map(str::to_string) else { return };
    let src = format!("op:{id}");
    let i: usize = value.parse().unwrap_or(0);
    let s = crate::lanelist::known(&screen);
    let k = key.clone();
    match what {
        "qr" => open_qr(ws, QrTarget::Lane { list: id, key, screen }),
        "lyricsqr" => {
            open_qr(ws, QrTarget::Lane { list: id, key, screen });
            ui.native_menu("lyrics_link");
        }
        // A tile click ("item,slide") picks it (Edit works on it) and plays that slide on the lane's screens: in the
        // preview, and on the screens too while presenting.
        "pick" => {
            let (i, slide) = value.split_once(',').map_or((i, 0), |(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(0)));
            LANE_PICKED.with(|p| *p.borrow_mut() = Some((key.clone(), screen.clone(), i, slide)));
            mark_picked(ws);
            ui.native_lane_play(&id, &key, &screen, i, slide);
        }
        // Show Main / Clear stop the lane.
        "stop" => ui.native_lane_stop(&screen, value == "clear"),
        // Clear slide / Clear media on the lane's tab: this lane's screens only.
        "laneclear" => ui.native_lane_clear(&screen, value == "media"),
        "countdown" => {
            services::change(ui, ws, state, &src, "Added the countdown", |l| l.lane_add(&k, &s, Entry::new("Countdown", "countdown:")));
        }
        "template" => {
            let (ui1, state, src, k, s) = (ui.clone(), state.clone(), src.clone(), k.clone(), s.clone());
            super::menus::pick_template(ui, ws, "Template for this lane", "Restyles every slide this lane shows. Same as Settings uses the lane's template from Settings → Lanes; None keeps each slide's own look.", "Use", &[("Same as Settings", ""), ("None", crate::deck::NO_TEMPLATE)], move |ws, path| {
                services::change(&ui1, ws, &state, &src, "Changed the lane's template", |l| l.edit_lane(&k, &s, |x| {
                    x.template = path;
                    Ok(())
                }));
            });
        }
        "mode" => {
            let mode = match value {
                "main" => LaneMode::Main,
                "blank" => LaneMode::Blank,
                _ => LaneMode::Items,
            };
            services::change(ui, ws, state, &src, "Changed the lane", |l| l.edit_lane(&k, &s, |x| {
                x.mode = mode;
                Ok(())
            }));
        }
        "keep" => {
            services::change(ui, ws, state, &src, "Changed the lane", |l| l.edit_lane(&k, &s, |x| {
                x.keep = value == "1";
                Ok(())
            }));
        }
        "remove" => {
            // The tile picked is no longer where it was: Edit waits for a new click.
            LANE_PICKED.with(|p| p.borrow_mut().take());
            ws.set_lane_picked(-1);
            services::change(ui, ws, state, &src, "Removed from the lane", |l| l.edit_lane(&k, &s, |x| {
                anyhow::ensure!(i < x.items.len(), "that item isn't there any more");
                x.items.remove(i);
                Ok(())
            }));
        }
        "up" | "down" => {
            LANE_PICKED.with(|p| p.borrow_mut().take());
            ws.set_lane_picked(-1);
            let j = if what == "up" { i.wrapping_sub(1) } else { i + 1 };
            services::change(ui, ws, state, &src, "Moved in the lane", |l| l.edit_lane(&k, &s, |x| {
                anyhow::ensure!(i < x.items.len() && j < x.items.len(), "can't move further");
                x.items.swap(i, j);
                Ok(())
            }));
        }
        "clear" => {
            // Asked first, like Remove Section: the lane's items go with it.
            let (ui, state) = (ui.clone(), state.clone());
            let name = crate::lanelist::read().into_iter().find(|d| d.id == s).map_or_else(|| "this".to_string(), |d| d.name);
            menus::ask(ws, &format!("Remove the {name} lane in this section?\nIts items go with it, and its screens show Main here."), "Remove", move |ws| {
                LANE.with(|l| l.borrow_mut().take());
                services::change(&ui, ws, &state, &src, "Removed the lane", |l| l.remove_lane(&k, &s));
            });
        }
        _ => {}
    }
}

/// A tab's status chip: what its lane is doing now, and its tone.
fn tab_status(w: &TabWatch, s: &serde_json::Value) -> (&'static str, LaneTone) {
    let presenting = s["output"].as_bool() == Some(true);
    if w.main {
        return match (presenting, s["up"].as_bool() == Some(true)) {
            (true, true) => ("On air", LaneTone::Live),
            (true, false) => ("Nothing up", LaneTone::Quiet),
            (false, _) => ("Not presenting", LaneTone::Quiet),
        };
    }
    if w.ids.is_empty() || !w.has_lane {
        return ("Shows Main", LaneTone::Quiet);
    }
    let chans = s["channels"].as_array();
    // What this section's lane is doing on its screens. None: another section is up, and this lane starts with its own.
    let playing = w.ids.iter().filter_map(|id| {
        let now = if id == crate::settings::MAIN_SCREEN { &s["main_lane_now"] } else { &chans.into_iter().flatten().find(|c| c["id"] == id.as_str())?["lane_now"] };
        (now["from"] == w.from.as_str()).then(|| now["playing"] == true)
    }).reduce(|a, b| a || b);
    match (presenting, playing) {
        (true, Some(true)) => ("Playing", LaneTone::Live),
        (true, Some(false)) => ("Stopped", LaneTone::Stopped),
        // Not presenting: the lane plays in the preview only.
        (false, Some(true)) => ("In preview", LaneTone::Quiet),
        (false, Some(false)) => ("Stopped", LaneTone::Quiet),
        (_, None) => ("Ready", LaneTone::Quiet),
    }
}

/// Keeps the tabs' status chips current, changing only the tabs whose status changed (called with
/// the live state a few times a second).
fn lane_status(ws: &Workspace, s: &serde_json::Value) {
    let tabs = ws.get_lane_tabs();
    TAB_WATCH.with(|watch| {
        let watch = watch.borrow();
        if watch.len() != tabs.row_count() {
            return;
        }
        for (i, w) in watch.iter().enumerate() {
            let Some(mut tab) = tabs.row_data(i) else { continue };
            let (status, tone) = tab_status(w, s);
            if tab.status.as_str() != status || tab.tone != tone {
                (tab.status, tab.tone) = (status.into(), tone);
                tabs.set_row_data(i, tab);
            }
        }
    });
}

/// The live area's screen list: every screen and what it shows now (called a few times a second).
pub(super) fn live_rows(ws: &Workspace, s: &serde_json::Value, main_name: &str, main_color: &str) {
    let chans = s["channels"].as_array().cloned().unwrap_or_default();
    let mut rows = Vec::new();
    let main_what = if s["black"].as_bool() == Some(true) {
        "Black".to_string()
    } else if s["up"].as_bool() != Some(true) {
        "Nothing showing".to_string()
    } else if s["at_cleared"].as_bool() == Some(true) || s["at"].is_null() {
        // A picture or video up on its own.
        s["media"]["name"].as_str().unwrap_or_default().to_string()
    } else {
        let item = s["items"].as_array().and_then(|a| a.get(s["item"].as_u64().unwrap_or(0) as usize)).and_then(|v| v.as_str()).unwrap_or_else(|| s["title"].as_str().unwrap_or(""));
        item.to_string()
    };
    let alert = |on: bool| if on { " · alert" } else { "" };
    // The main screen playing a lane it is in.
    let (main_what, main_lane) = match s["main_lane"].as_str() {
        Some("blank") => ("Blank (lane)".to_string(), true),
        Some(item) => (format!("{item} (lane)"), true),
        // Cleared by itself while other screens show Main.
        None if s["main_channel"].is_object() => ("Nothing showing".to_string(), false),
        None => (main_what, false),
    };
    rows.push(ScreenRow { id: crate::settings::MAIN_SCREEN.into(), name: main_name.into(), color: super::hex(main_color).unwrap_or_default(), what: format!("{main_what}{}", alert(!s["main_alert"].is_null())).into(), lane: main_lane });
    for o in s["outputs"].as_array().into_iter().flatten() {
        let id = o["id"].as_str().unwrap_or_default();
        let c = chans.iter().find(|c| c["id"] == id);
        let (what, lane) = match c {
            None => ("Not running".to_string(), false),
            Some(c) => {
                let item = c["items"].as_array().and_then(|a| a.get(c["item"].as_u64().unwrap_or(0) as usize)).and_then(|v| v.as_str()).unwrap_or_default();
                match c["lane"].as_str() {
                    Some(_) if c["black"].as_bool() == Some(true) => ("Black (lane)".to_string(), true),
                    Some("blank") => ("Blank (lane)".to_string(), true),
                    Some(_) => (format!("{item} (lane)"), true),
                    None if c["black"].as_bool() == Some(true) => ("Black".into(), false),
                    None if super::live::only_media(c).is_some() => (super::live::only_media(c).unwrap_or_default(), false),
                    None if c["at_cleared"].as_bool() == Some(true) || c["at"].is_null() => ("Nothing showing".into(), false),
                    None if c["follow"].as_bool() == Some(true) => ("Shows Main".into(), false),
                    None => (format!("{item} (own slides)"), false),
                }
            }
        };
        let alert = alert(c.is_some_and(|c| !c["alert"].is_null()));
        rows.push(ScreenRow { id: id.into(), name: o["name"].as_str().unwrap_or_default().into(), color: super::hex(o["color"].as_str().unwrap_or_default()).unwrap_or_default(), what: format!("{what}{alert}").into(), lane });
    }
    if s["stage"].as_bool() == Some(true) || !s["stage_message"].is_null() {
        let what = match s["stage_message"].as_str() {
            Some(m) => format!("Message: {m}"),
            None => "Text only".to_string(),
        };
        rows.push(ScreenRow { id: "stage".into(), name: "Stage".into(), color: super::hex("#ffc21f").unwrap_or_default(), what: what.into(), lane: false });
    }
    set_screen_rows(ws, rows);
    lane_status(ws, s);
    ws.set_alerts_on(!s["alert"].is_null() || !s["stage_message"].is_null());
}

/// Puts the screen list up, changing only the rows that changed: replacing the list a few
/// times a second would remake its Show Main and Clear buttons and drop a click mid-press.
fn set_screen_rows(ws: &Workspace, rows: Vec<ScreenRow>) {
    use slint::Model;
    SCREEN_ROWS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(model) = m.as_ref().filter(|x| x.row_count() == rows.len()) {
            for (i, r) in rows.into_iter().enumerate() {
                if model.row_data(i).as_ref() != Some(&r) {
                    model.set_row_data(i, r);
                }
            }
            return;
        }
        let model = Rc::new(VecModel::from(rows));
        ws.set_screen_rows(ModelRc::from(model.clone()));
        *m = Some(model);
    });
}

/// The Alerts button's menu: alert kinds, stage messages, and taking them down.
pub(super) fn alerts_menu(ui: &Arc<Ui>, ws: &Workspace, proxy: &Proxy, x: f32, y: f32) {
    let store = crate::alerts::read();
    let st = ui.native_state();
    let mut items: Vec<(String, Option<menus::Then>)> = Vec::new();
    if !store.kinds.is_empty() || !st["alert"].is_null() {
        items.push(("#Alert".into(), None));
    }
    for kind in store.kinds.iter().cloned() {
        let proxy = proxy.clone();
        let label = kind.name.clone();
        items.push(menus::item(&label, move |ws: &Workspace| {
            let send = move |text: String| {
                let _ = proxy.send_event(Ev::Alert { text, screens: kind.screens.clone(), seconds: kind.seconds });
            };
            if crate::alerts::has_blank(&kind.text) {
                menus::prompt(ws, &format!("{}: fill in the blank", kind.name), "", move |ws, v| match crate::alerts::fill(&kind.text, &v) {
                    Some(text) => send(text),
                    None => fail(ws, "Nothing was shown: the blank was empty."),
                });
            } else {
                send(kind.text.clone());
            }
        }));
    }
    if !st["alert"].is_null() {
        let proxy = proxy.clone();
        items.push(menus::item("Clear Alert", move |_| {
            let _ = proxy.send_event(Ev::AlertClear);
        }));
    }
    if !items.is_empty() {
        items.push(menus::line());
    }
    items.push(("#Stage message".into(), None));
    for m in &store.stage_messages {
        let (proxy, seconds) = (proxy.clone(), store.stage_seconds);
        let text = m.clone();
        items.push(menus::item(m, move |_| {
            let _ = proxy.send_event(Ev::StageMessage { text, seconds });
        }));
    }
    {
        let (proxy, seconds) = (proxy.clone(), store.stage_seconds);
        items.push(menus::item("Type a Message…", move |ws: &Workspace| {
            menus::prompt(ws, "Message for the Stage screen:", "", move |ws, text| {
                if text.trim().is_empty() {
                    return fail(ws, "Nothing was sent: the message was empty.");
                }
                let _ = proxy.send_event(Ev::StageMessage { text, seconds });
            });
        }));
    }
    if !st["stage_message"].is_null() {
        let proxy = proxy.clone();
        items.push(menus::item("Clear Stage Message", move |_| {
            let _ = proxy.send_event(Ev::StageMessageClear);
        }));
    }
    items.push(menus::line());
    items.push(menus::item("Alert and Stage Settings…", |ws: &Workspace| super::settings::open_at(ws, super::settings::page::ALERTS)));
    menus::open_menu(ws, x, y, items);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_tab_says_what_its_own_sections_lane_is_doing() {
        let tab = |from: &str| TabWatch { ids: vec!["right".into()], main: false, has_lane: true, from: from.into() };
        let state = |presenting: bool, now: serde_json::Value| serde_json::json!({ "output": presenting, "channels": [{ "id": "right", "lane_now": now }] });
        let playing = serde_json::json!({ "from": "sun#pre", "playing": true });
        assert_eq!(tab_status(&tab("sun#pre"), &state(true, playing.clone())).0, "Playing");
        assert_eq!(tab_status(&tab("sun#pre"), &state(false, playing.clone())).0, "In preview");
        assert_eq!(tab_status(&tab("sun#pre"), &state(true, serde_json::json!({ "from": "sun#pre", "playing": false }))).0, "Stopped");
        // Another section is up, or none yet: this lane starts with its own section.
        assert_eq!(tab_status(&tab("sun#worship"), &state(true, playing)).0, "Ready");
        assert_eq!(tab_status(&tab("sun#pre"), &state(true, serde_json::Value::Null)).0, "Ready");
    }
}
