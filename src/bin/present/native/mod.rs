//! The native (Slint) workspace window. Milestone 2: playlists and
//! presentations, their slides, the live picture, the show controls, and
//! projects (New / Open / Save, and the save question when quitting).
//!
//! Slint owns the event loop. The show (`App`) runs inside it through a
//! `CustomApplicationHandler`: its own windows (outputs, stage) get their events,
//! the workspace window is Slint's, and events from other threads arrive through
//! `Proxy::Queue`, drained when the loop wakes. Project work that shows file
//! dialogs runs on a worker thread (the dialogs need the main loop).

use crate::{App, Ev};
use slint::winit_030::{CustomApplicationHandler, EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event_loop::{ActiveEventLoop, ControlFlow};

slint::include_modules!();

mod winplace;
mod assistant;
mod drops;
mod grid;
mod keys;
mod listen;
mod live;
mod menus;
mod multiview;
mod panels;
mod places;
mod playlists;
mod presentations;
mod ready;
mod remote;
mod quick;
mod scripture;
mod screens;
mod screens_settings;
mod account;
mod teststeps;
mod server;
mod service_clips;
mod services;
mod teams;
mod templates;
mod trivia;
mod gpu;
mod settings;
mod shortcuts;
mod slide_import;
mod submenu;
mod undo;
mod updates;
mod vmixui;
mod wheel;

type Queue = Arc<Mutex<VecDeque<Ev>>>;

/// What the live panel last showed (so it's only redrawn on a change).
#[derive(PartialEq, Clone, Default)]
struct LiveKey {
    src: String,
    shown: Option<usize>,
    /// Main's place in its deck (moves with Next and Previous, pictures and videos included).
    index: usize,
    cleared: bool,
    /// Next and Previous pressed so far.
    steps: u64,
    black: bool,
    presenting: bool,
    /// The audio playing (its name).
    audio: Option<String>,
    /// Main is on a screen now (presenting).
    main_on: bool,
    /// Other screens presenting: (source, slide shown).
    others: Vec<(String, usize)>,
    /// Items on a screen now: (source, item).
    items_on: Vec<(String, u64)>,
    /// The item Main shows (presenting or not): its source and index.
    main_item: (String, u64),
}

/// News from worker threads for the main thread: a message to show, and
/// whether the library changed (a project was opened).
#[derive(Default)]
pub(super) struct Mailbox {
    status: Mutex<Option<String>>,
    /// The computer's displays (names), for Settings.
    displays: Mutex<Vec<String>>,
    reload: AtomicBool,
}

impl Mailbox {
    fn say(&self, s: impl Into<String>) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = Some(s.into());
        let _ = slint::invoke_from_event_loop(|| {});
    }
}

#[derive(Default)]
pub(super) struct State {
    /// The playlist or presentation whose slides are shown.
    pub(super) current: Option<String>,
    /// The editor's slides picked with ⌘ / Shift (cues), and where Shift starts.
    pub(super) ed_picks: Vec<String>,
    pub(super) ed_anchor: Option<String>,
    /// Several-item lists: each heading's item.
    pub(super) block_items: Vec<u64>,
    /// The screen previewed and controlled in the live pane ("main" or a screen's id).
    pub(super) pv: String,
    /// The presentation open in the editor (as the editing code describes it).
    edit: Option<serde_json::Value>,
    /// The slide shown in the editor.
    cue: String,
    /// The presentation open in the editor (it may be one of a playlist's).
    pub(super) edit_src: Option<String>,
    /// The slide last clicked in the middle (Edit starts there for a playlist).
    pub(super) last_slide: Option<usize>,
    /// The slides were listed again: outline the live one again.
    relive: bool,
    /// Slides and presentations picked with ⌘ or Shift (indexes; presentation sources).
    pub(super) slide_picks: std::collections::BTreeSet<usize>,
    /// A selection box being drawn (see `menus::BoxSel`).
    pub(super) box_sel: Option<menus::BoxSel>,
    pub(super) slide_anchor: Option<usize>,
    /// Where the arrows are among the slides and library rows (the end Shift grows).
    pub(super) slide_lead: Option<usize>,
    pub(super) lib_lead: Option<String>,
    pub(super) lib_picks: Vec<String>,
    pub(super) lib_anchor: Option<String>,
    /// A service: the section shown on its own (`Section::key`; None = all of it), and
    /// each heading's section.
    pub(super) focus: Option<String>,
    pub(super) block_sections: Vec<String>,
    /// Each slide's item (a picture or video on screen is known by its item).
    pub(super) slide_items: Vec<u64>,
}

/// Opens `src` in the editor, at slide `cue` (or the `local`-th slide).
pub(super) fn open_editor(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, local: usize, cue: Option<String>) {
    match ui.native_edit_open(src) {
        Ok(doc) => {
            let cue = cue.or_else(|| doc["slides"][local]["cue"].as_str().map(str::to_string)).unwrap_or_default();
            {
                let mut st = state.borrow_mut();
                st.cue = cue;
                st.edit_src = Some(src.to_string());
            }
            ws.set_ed_fonts(ModelRc::new(VecModel::from(ui.native_fonts().into_iter().map(SharedString::from).collect::<Vec<_>>())));
            ws.set_ed_itab(0);
            ws.set_ed_typing(-1);
            ws.set_ed_selected(-1);
            // What Undo offered was about the service; in Edit it takes back changes to the slides.
            ui.native_edit_start_undo();
            ws.set_undo_label("".into());
            ws.set_editing(true);
            // Its recovered edits are in front of the operator now.
            if ws.get_recovery_src() == src {
                ws.set_recovery_text("".into());
            }
            ed_apply(ui, ws, state, doc);
            // Edits recovered after a crash are saved like any others (the copy before them is an earlier version).
            save_soon(ui, ws);
        }
        Err(e) => fail(ws, e.to_string()),
    }
}

// ------------------------------------------------------------------ editor

/// The slide `cue` in the editor's description of the presentation.
fn ed_slide<'a>(doc: &'a serde_json::Value, cue: &str) -> Option<&'a serde_json::Value> {
    doc["slides"].as_array()?.iter().find(|s| s["cue"].as_str() == Some(cue))
}

/// A picture box (a picture fill and no words).
fn is_picture(t: &serde_json::Value) -> bool {
    t["fill"]["type"].as_str() == Some("image") && t["text"].as_str().unwrap_or("").trim().is_empty()
}

/// "#rrggbb" (or "#rrggbbaa") as a color.
pub(super) fn hex(c: &str) -> Option<slint::Color> {
    let h = c.trim().trim_start_matches('#');
    let v = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some(slint::Color::from_rgb_u8(v(0)?, v(2)?, v(4)?)),
        8 => Some(slint::Color::from_argb_u8(v(6)?, v(0)?, v(2)?, v(4)?)),
        _ => None,
    }
}

/// Takes the editing code's latest description: the slide list, then the slide shown.
fn ed_apply(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, doc: serde_json::Value) {
    let groups = doc["groups"].as_array().cloned().unwrap_or_default();
    // Picks of slides that are gone are dropped.
    let picks: Vec<String> = {
        let mut st = state.borrow_mut();
        let all: Vec<&str> = doc["slides"].as_array().into_iter().flatten().filter_map(|s| s["cue"].as_str()).collect();
        st.ed_picks.retain(|c| all.contains(&c.as_str()));
        if st.ed_picks.len() < 2 { st.ed_picks.clear(); }
        st.ed_picks.clone()
    };
    let mut last_group = usize::MAX;
    let slides: Vec<EditSlide> = doc["slides"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let gi = s["group_index"].as_u64().unwrap_or(0) as usize;
            let g = groups.get(gi);
            let start = gi != last_group;
            last_group = gi;
            // Like the regular workspace: the first box with words (its first line), else the slide's label.
            let first = s["texts"].as_array().into_iter().flatten().filter_map(|t| t["text"].as_str()).find(|t| !t.is_empty());
            let label = first.unwrap_or(s["label"].as_str().unwrap_or("")).lines().next().unwrap_or("").to_string();
            let own = g.and_then(|g| g["color"].as_str()).and_then(hex);
            let cue = s["cue"].as_str().unwrap_or_default().to_string();
            EditSlide {
                picked: picks.contains(&cue),
                cue: cue.into(),
                label: label.into(),
                thumb: slint::Image::default(),
                group_start: start,
                group: g.and_then(|g| g["name"].as_str()).filter(|n| !n.is_empty()).or(s["group"].as_str()).unwrap_or("").to_uppercase().into(),
                group_color: own.unwrap_or(slint::Color::from_argb_u8(0x30, 0xd5, 0xea, 0xff)),
                has_bar: own.is_some(),
            }
        })
        .collect();
    ws.set_ed_doc_name(doc["name"].as_str().unwrap_or_default().into());
    ws.set_ed_dirty(doc["dirty"].as_bool() == Some(true));
    ws.set_ed_readonly(doc["lossless"].as_bool() == Some(false));
    let cues: Vec<String> = slides.iter().map(|s| s.cue.to_string()).collect();
    // Same slides: keep the rows (and their pictures) and change only what changed.
    let model = ws.get_ed_slides();
    if model.row_count() == slides.len() && slides.iter().enumerate().all(|(i, s)| model.row_data(i).is_some_and(|m| m.cue == s.cue)) {
        for (i, mut s) in slides.into_iter().enumerate() {
            if let Some(m) = model.row_data(i) {
                s.thumb = m.thumb.clone();
                if m != s {
                    model.set_row_data(i, s);
                }
            }
        }
    } else {
        ws.set_ed_slides(ModelRc::new(VecModel::from(slides)));
    }
    let cue = {
        let st = state.borrow();
        if cues.contains(&st.cue) { st.cue.clone() } else { cues.first().cloned().unwrap_or_default() }
    };
    state.borrow_mut().edit = Some(doc);
    ed_show(ui, ws, state, &cue);
    // The list's thumbnails, on a worker.
    let (ui, weak) = (ui.clone(), ws.as_weak());
    std::thread::spawn(move || {
        for (i, cue) in cues.into_iter().enumerate() {
            let Some(px) = ui.native_edit_thumb(&cue, 320).and_then(|png| png_pixels(&png)) else { continue };
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ws) = weak.upgrade() else { return };
                let slides = ws.get_ed_slides();
                if let Some(mut s) = slides.row_data(i).filter(|s| s.cue.as_str() == cue) {
                    s.thumb = slint::Image::from_rgba8(px);
                    slides.set_row_data(i, s);
                }
            });
        }
    });
}

/// Shows slide `cue` in the editor: its picture and its boxes.
fn ed_show(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, cue: &str) {
    let changed_slide = state.borrow().cue != cue;
    state.borrow_mut().cue = cue.to_string();
    ws.set_ed_cue(cue.into());
    let st = state.borrow();
    let Some(s) = st.edit.as_ref().and_then(|d| ed_slide(d, cue)) else { return };
    ws.set_ed_slide_w(s["width"].as_f64().unwrap_or(1920.0) as f32);
    ws.set_ed_slide_h(s["height"].as_f64().unwrap_or(1080.0) as f32);
    let boxes: Vec<EditBox> = s["texts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| EditBox {
            element: t["element"].as_i64().unwrap_or(0) as i32,
            name: t["name"].as_str().unwrap_or_default().into(),
            x: t["frame"]["x"].as_f64().unwrap_or(0.0) as f32,
            y: t["frame"]["y"].as_f64().unwrap_or(0.0) as f32,
            w: t["frame"]["w"].as_f64().unwrap_or(0.0) as f32,
            h: t["frame"]["h"].as_f64().unwrap_or(0.0) as f32,
            picture: is_picture(t),
            first_line: t["text"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(18).collect::<String>().into(),
        })
        .collect();
    let count = boxes.len() as i32;
    // Opening a slide with one box picks it (like the regular workspace).
    let only = (boxes.len() == 1).then(|| boxes[0].element);
    // Same boxes: change rows in place, so a box being typed into keeps its place.
    let model = ws.get_ed_boxes();
    if !changed_slide && model.row_count() == boxes.len() {
        for (i, b) in boxes.into_iter().enumerate() {
            if model.row_data(i).is_some_and(|m| m != b) {
                model.set_row_data(i, b);
            }
        }
    } else {
        ws.set_ed_boxes(ModelRc::new(VecModel::from(boxes)));
    }
    ws.set_ed_background(s["background"].as_str().unwrap_or("").into());
    ws.set_ed_background_swatch(s["background"].as_str().and_then(hex).unwrap_or(slint::Color::from_rgb_u8(0, 0, 0)));
    ws.set_ed_notes(s["notes"].as_str().unwrap_or("").into());
    drop(st);
    let sel = if changed_slide { only.unwrap_or(-1) } else if ws.get_ed_selected() >= count { -1 } else { ws.get_ed_selected() };
    ed_select(ui, ws, state, sel);
    ed_picture(ui, ws, cue);
}

/// The slide's picture (on a worker); while a box is typed into, without its words.
static ED_PIC_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The width the Edit slide is drawn at: what it is shown at, in screen pixels (before the
/// canvas is laid out: a fixed 1600).
fn ed_px(ws: &Workspace) -> u32 {
    let shown = ws.get_ed_canvas_w();
    if shown > 40.0 { sharp_px(shown, ws.window().scale_factor(), 416, 2560) } else { 1600 }
}

fn ed_picture(ui: &Arc<crate::ui::Ui>, ws: &Workspace, cue: &str) {
    use std::sync::atomic::Ordering;
    let hide = ws.get_ed_typing();
    let w = ed_px(ws);
    ED_PIC_AT.with(|c| c.set(w));
    // Only the newest request shows (an older render may finish later).
    let this = ED_PIC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let (ui, weak, cue) = (ui.clone(), ws.as_weak(), cue.to_string());
    std::thread::spawn(move || {
        let png = if hide >= 0 { ui.native_edit_thumb_hiding(&cue, w, hide as usize) } else { ui.native_edit_thumb(&cue, w) };
        let Some(px) = png.and_then(|png| png_pixels(&png)) else { return };
        let _ = slint::invoke_from_event_loop(move || {
            if ED_PIC_GEN.load(Ordering::SeqCst) != this {
                return;
            }
            if let Some(ws) = weak.upgrade().filter(|ws| ws.get_ed_cue().as_str() == cue && ws.get_ed_typing() == hide) {
                ws.set_ed_picture(slint::Image::from_rgba8(px));
            }
        });
    });
}

/// Selects box `element` (-1: none) and fills the inspector from it.
fn ed_select(ui: &crate::ui::Ui, ws: &Workspace, state: &Rc<RefCell<State>>, element: i32) {
    ws.set_ed_selected(element);
    let st = state.borrow();
    let Some(t) = st.edit.as_ref().and_then(|d| ed_slide(d, &st.cue)).and_then(|s| s["texts"].as_array()?.iter().find(|t| t["element"].as_i64() == Some(element as i64))) else {
        ws.set_ed_sel_w(-1.0);
        return;
    };
    // Its frame (for dragging and the readout) and margins (for typing on the slide).
    let f = |k: &str| t["frame"][k].as_f64().unwrap_or(0.0) as f32;
    ws.set_ed_sel_x(f("x"));
    ws.set_ed_sel_y(f("y"));
    ws.set_ed_sel_w(f("w"));
    ws.set_ed_sel_h(f("h"));
    let m = |i: usize| t["margins"][i].as_f64().unwrap_or(0.0) as f32;
    ws.set_ed_m_left(m(0));
    ws.set_ed_m_top(m(1));
    ws.set_ed_m_right(m(2));
    ws.set_ed_m_bottom(m(3));
    ws.set_ed_box_text(t["text"].as_str().unwrap_or_default().into());
    ws.set_ed_box_is_picture(is_picture(t));
    let l = &t["look"];
    ws.set_ed_font_size(l["size"].as_f64().unwrap_or(60.0) as f32);
    ws.set_ed_color(l["color"].as_str().unwrap_or("#ffffff").into());
    ws.set_ed_bold(l["bold"].as_bool() == Some(true));
    ws.set_ed_italic(l["italic"].as_bool() == Some(true));
    ws.set_ed_align(l["align"].as_str().unwrap_or("center").into());
    let font = l["font"].as_str().unwrap_or("");
    // A font from another computer isn't in this one's list: it's added, so the menu names it.
    let fonts = ws.get_ed_fonts();
    if !font.is_empty() && !fonts.iter().any(|f| f == font) {
        ws.set_ed_fonts(ModelRc::new(VecModel::from(std::iter::once(font.into()).chain(fonts.iter()).collect::<Vec<SharedString>>())));
    }
    ws.set_ed_font(font.into());
    // Looked up once a font: the renderer may be busy drawing.
    thread_local!(static FACES: RefCell<HashMap<String, String>> = RefCell::default());
    let face = FACES.with(|f| f.borrow_mut().entry(font.into()).or_insert_with(|| ui.native_font_face(font)).clone());
    ws.set_ed_font_face(face.into());
    ws.set_ed_swatch(l["color"].as_str().and_then(hex).unwrap_or(slint::Color::from_rgb_u8(255, 255, 255)));
    ws.set_ed_valign(l["valign"].as_str().unwrap_or("middle").into());
    ws.set_ed_autosize(l["autosize"].as_bool() == Some(true));
    let fill = if t["fill"]["type"].as_str() == Some("color") { t["fill"]["color"].as_str().unwrap_or("").chars().take(7).collect::<String>() } else { String::new() };
    ws.set_ed_fill_swatch(hex(&fill).unwrap_or(slint::Color::from_argb_u8(0, 0, 0, 0)));
    ws.set_ed_fill(fill.into());
    ws.set_ed_role(t["role"].as_str().unwrap_or("").into());
    // A picture: its file and scale.
    ws.set_ed_pic_name(t["fill"]["path"].as_str().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("").into());
    ws.set_ed_pic_scale(t["fill"]["scale"].as_str().unwrap_or("fit").into());
    // Fill's color when turned on: the last one this box had, else the workspace's.
    let key = fill_key(st.edit.as_ref(), &st.cue, element);
    if t["fill"]["type"].as_str() == Some("color") && let Some(c) = t["fill"]["color"].as_str() {
        FILL_COLORS.with(|m| m.borrow_mut().insert(key.clone(), c.chars().take(7).collect()));
    }
    let remembered = FILL_COLORS.with(|m| m.borrow().get(&key).cloned()).unwrap_or_else(|| "#202c3c".into());
    ws.set_ed_fill_default(hex(&remembered).unwrap_or_default());
}

thread_local! {
    /// The fill color each box had last (so turning Fill back on keeps it), like the regular workspace.
    static FILL_COLORS: RefCell<HashMap<String, String>> = RefCell::default();
}

fn fill_key(doc: Option<&serde_json::Value>, cue: &str, element: i32) -> String {
    format!("{}/{cue}/{element}", doc.and_then(|d| d["src"].as_str()).unwrap_or(""))
}

/// Hue (degrees), saturation and value as "#rrggbb".
fn hsv_hex(h: f32, s: f32, v: f32) -> String {
    let c = slint::Color::from_hsva(h, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0), 1.0);
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

/// Sends one editing change for the slide shown (and the selected box) and takes
/// the result. Returns the change's own answer (e.g. a new slide's cue).
fn ed_change(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, what: &str, mut body: serde_json::Value) -> Option<serde_json::Value> {
    let cue = state.borrow().cue.clone();
    if body.get("cue").is_none() {
        body["cue"] = cue.into();
    }
    if body.get("element").is_none() {
        body["element"] = ws.get_ed_selected().max(0).into();
    }
    match ui.native_edit_change(what, body) {
        Ok(mut v) => {
            let doc = v["doc"].take();
            if doc.is_object() {
                ed_apply(ui, ws, state, doc);
            }
            save_soon(ui, ws);
            Some(v)
        }
        Err(e) => {
            fail(ws, format!("Couldn't change that: {e}"));
            None
        }
    }
}

thread_local! {
    /// Saving shortly after the last change in the editor.
    static SAVE_SOON: slint::Timer = slint::Timer::default();
}

/// Church Show saves as you go: a second after the last change, the presentation is saved.
fn save_soon(ui: &Arc<crate::ui::Ui>, ws: &Workspace) {
    let (ui, weak) = (ui.clone(), ws.as_weak());
    SAVE_SOON.with(|t| {
        t.start(slint::TimerMode::SingleShot, Duration::from_millis(1000), move || {
            let Some(ws) = weak.upgrade() else { return };
            if !ws.get_editing() || !ws.get_ed_dirty() {
                return;
            }
            match ui.native_edit_save_quietly() {
                Ok(()) => ws.set_ed_dirty(false),
                Err(e) => fail(&ws, format!("Your change couldn't be saved: {e}. Church Show tries again with your next change.")),
            }
        })
    });
}

thread_local! {
    /// A box copied or cut in the editor: (the box, the slide size it was on). Kept while the app is open.
    static ED_CLIP: RefCell<Option<(serde_json::Value, serde_json::Value)>> = const { RefCell::new(None) };
}

/// Right-click on the slide (like the regular workspace): a box's menu, or Paste / Add.
fn ed_box_menu(ws: &Workspace, el: i32, x: f32, y: f32) {
    let picture = ws.get_ed_boxes().iter().find(|b| b.element == el).is_some_and(|b| b.picture);
    let act = |what: &'static str| move |ws: &Workspace| ws.invoke_ed_action(what.into(), SharedString::default());
    let items = if el >= 0 {
        let mut v = vec![
            menus::item("Cut", act("cut")),
            menus::item("Copy", act("copy")),
            menus::item("Paste", act("paste")),
            menus::item("Duplicate", act("duplicatebox")),
            menus::line(),
            menus::item("Bring to Front", |ws: &Workspace| ws.invoke_ed_action("order".into(), "front".into())),
            menus::item("Send to Back", |ws: &Workspace| ws.invoke_ed_action("order".into(), "back".into())),
        ];
        if picture {
            v.push(menus::item("Replace Picture…", act("replacepicture")));
        }
        v.push(menus::line());
        v.push(menus::item(if picture { "Delete Picture" } else { "Delete Text Box" }, act("deletebox")));
        v
    } else {
        vec![
            menus::item("Paste", act("paste")),
            menus::line(),
            menus::item("Add Text Box", |ws: &Workspace| ws.invoke_ed_add_text()),
            menus::item("Add Picture…", act("addpicture")),
        ]
    };
    menus::open_menu(ws, x, y, items);
}

/// The editor's picked slides (several), or the one shown.
fn ed_cues(state: &Rc<RefCell<State>>) -> Vec<String> {
    let st = state.borrow();
    if st.ed_picks.len() > 1 { st.ed_picks.clone() } else { vec![st.cue.clone()] }
}

fn ed_paint_picks(ws: &Workspace, state: &Rc<RefCell<State>>) {
    let picks = state.borrow().ed_picks.clone();
    let model = ws.get_ed_slides();
    for i in 0..model.row_count() {
        if let Some(mut s) = model.row_data(i) {
            let p = picks.len() > 1 && picks.iter().any(|c| c == s.cue.as_str());
            if s.picked != p {
                s.picked = p;
                model.set_row_data(i, s);
            }
        }
    }
}

/// Duplicates the picked slides (or the one shown); shows the last copy.
fn ed_duplicate(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let mut last = None;
    for cue in ed_cues(state) {
        if let Some(c) = ed_change(ui, ws, state, "duplicate", serde_json::json!({ "cue": cue })).and_then(|v| v["cue"].as_str().map(str::to_string)) {
            last = Some(c);
        }
    }
    state.borrow_mut().ed_picks.clear();
    ed_paint_picks(ws, state);
    if let Some(c) = last {
        ed_show(ui, ws, state, &c);
    }
}

/// Deletes the picked slides (or the one shown), after asking.
fn ed_delete(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let cues = ed_cues(state);
    if ws.get_ed_slides().row_count() <= cues.len() {
        return fail(ws, "A presentation needs at least one slide.");
    }
    let q = if cues.len() > 1 { format!("Delete {} slides?", cues.len()) } else { "Delete this slide?".into() };
    let (ui, state) = (ui.clone(), state.clone());
    menus::ask(ws, &q, "Delete", move |ws| {
        for cue in &cues {
            ed_change(&ui, ws, &state, "delete", serde_json::json!({ "cue": cue }));
        }
        state.borrow_mut().ed_picks.clear();
        ed_paint_picks(ws, &state);
    });
}

/// The selected box's look with one thing changed.
fn ed_look(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, f: impl FnOnce(&mut serde_json::Value)) {
    let look = {
        let st = state.borrow();
        let el = ws.get_ed_selected() as i64;
        st.edit.as_ref().and_then(|d| ed_slide(d, &st.cue)).and_then(|s| s["texts"].as_array()?.iter().find(|t| t["element"].as_i64() == Some(el)).map(|t| t["look"].clone()))
    };
    let Some(mut look) = look else { return };
    f(&mut look);
    ed_change(ui, ws, state, "look", serde_json::json!({ "look": look }));
}

struct Bridge {
    app: App,
    queue: Queue,
    ws: Rc<RefCell<Option<slint::Weak<Workspace>>>>,
    state: Rc<RefCell<State>>,
    mail: Arc<Mailbox>,
    last: LiveKey,
    action_seen: u64,
    /// When the network was last looked at, and what it looked like.
    live_checked: Instant,
    /// Files dropped on the window (imported together once they've all arrived).
    dropped: Vec<std::path::PathBuf>,
    drop_at: Option<Instant>,
    /// Windows: the hidden menu bar, opened from the Menu button or an Alt tap.
    #[cfg(windows)]
    win_menu: crate::menu::WinMenu,
    /// What the menus were last set for (`menu_usable`).
    menu_now: Option<crate::menu::Usable>,
}

/// Where the menu opens from the keyboard (logical pixels in the window).
const APP_MENU_HOME: (f32, f32) = (12.0, 52.0);

thread_local! {
    /// Where the Menu button asked for the menu.
    static APP_MENU_AT: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new(APP_MENU_HOME) };
}

impl Bridge {
    fn drain(&mut self, el: &ActiveEventLoop) {
        loop {
            let ev = self.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            let Some(ev) = ev else { break };
            if let Ev::PhoneAsk { id, name } = ev {
                if let Some(ws) = self.ws() {
                    remote::ask_phone(&ws, id, &name);
                }
                continue;
            }
            if let Ev::AssistantChanged(said) = ev {
                // The change is stored already (and the show told, through Routes): the lists show it.
                if let (Some(ws), Some(ui)) = (self.ws(), self.app.ui.clone()) {
                    menus::fill(&ui, &ws, &self.state, true);
                    ws.set_status(said.into());
                }
                continue;
            }
            if matches!(ev, Ev::ComeForward) {
                if let Some(ws) = self.ws() {
                    println!("started again: this window comes to the front");
                    winplace::to_front(ws.window());
                }
                continue;
            }
            if matches!(ev, Ev::ProjectOpened) {
                self.mail.reload.store(true, Ordering::Relaxed);
            }
            let team_playback = matches!(ev, Ev::TeamChanged);
            let playback = matches!(ev, Ev::TeamChanged | Ev::TeamApplyLive | Ev::PersonalLibraryChanged);
            self.app.user_event(el, ev);
            if playback && let (Some(ws), Some(ui)) = (self.ws(), self.app.ui.as_ref()) {
                teams::update_pending(ui, &ws);
                if !team_playback {
                    continue;
                }
                if ui.close_revoked_editor() {
                    SAVE_SOON.with(|timer| timer.stop());
                    let mut state = self.state.borrow_mut();
                    state.edit_src = None;
                    state.edit = None;
                    state.cue.clear();
                    ws.set_ed_picture(slint::Image::default());
                    ws.set_ed_slides(ModelRc::default());
                    ws.set_editing(false);
                    ws.set_status("This team presentation is no longer available.".into());
                }
                let current = self.state.borrow().current.clone();
                let showing_team = !ws.global::<TeamsData>().get_access().is_empty()
                    || current.as_deref().and_then(crate::deck::source_path)
                        .is_some_and(|path| crate::teams::is_cache_path(&path))
                    || current.as_deref().and_then(|source| source.strip_prefix("op:"))
                        .is_some_and(|id| crate::teams::team_of(id).is_some());
                let lane_revoked = screens::clear_revoked_lane(&ws);
                if lane_revoked || showing_team || crate::teams::active_team().is_some() {
                    menus::fill(ui, &ws, &self.state, lane_revoked || showing_team);
                }
                if ws.get_settings_open() {
                    templates::fill(&ws);
                }
                panels::service_templates_changed(&ws);
            }
        }
    }

    fn ws(&self) -> Option<Workspace> {
        self.ws.borrow().as_ref().and_then(|w| w.upgrade())
    }

    /// Grays out the menu items that have nothing to act on, when that changes.
    fn menu_usable(&mut self) {
        let (Some(ws), Some(ui), Some(menu)) = (self.ws(), &self.app.ui, &self.app.menu) else { return };
        let editing = ws.get_editing();
        let native = |src: &str| src.strip_prefix("file:").is_some_and(|p| churchshow::doc::is_native_path(std::path::Path::new(p)));
        let presentation = if editing {
            self.state.borrow().edit.as_ref().and_then(|d| d["src"].as_str()).is_some_and(native)
        } else {
            presentations::shown(&self.state).as_deref().is_some_and(native)
        };
        let project = ui.native_project_open().unwrap_or(self.menu_now.is_some_and(|m| m.project));
        let now = crate::menu::Usable { presentation, editing, text_box: ws.get_ed_selected() >= 0, project };
        if self.menu_now != Some(now) {
            crate::menu::set_usable(menu, now);
            self.menu_now = Some(now);
        }
    }

    /// Menu picks and quitting, which the web page used to handle.
    fn actions(&mut self) {
        self.menu_usable();
        if self.app.action.0 == self.action_seen {
            return;
        }
        self.action_seen = self.app.action.0;
        let Some(ws) = self.ws() else { return };
        let Some(ui) = self.app.ui.clone() else { return };
        let (mail, proxy) = (self.mail.clone(), self.app.proxy.clone());
        let action = self.app.action.1.clone();
        match action.as_str() {
            "close_project" => {
                ws.invoke_ed_flush();
                menus::background(&ws, move || ui.native_close_project().map_err(|e| e.to_string()), |ws, result| match result {
                    Ok(v) if v["closed"] == true => {
                        ws.set_editing(false);
                        ws.set_status("Project closed. Back in My Library.".into());
                    }
                    Ok(_) => ws.set_status("No project is open.".into()),
                    Err(e) => fail(ws, e),
                });
            }
            "save_project" | "save_project_as" | "save_open_project" => {
                if action == "save_open_project" && ui.native_project_status()["active"] != true {
                    ws.set_status("No project is open.".into());
                    return;
                }
                ws.invoke_ed_flush();
                let as_new = action == "save_project_as";
                ws.set_status("Saving…".into());
                std::thread::spawn(move || match ui.native_save_project(as_new) {
                    Ok(v) if v["cancelled"].as_bool() == Some(true) => mail.say("Save cancelled"),
                    Ok(v) => mail.say(format!("Saved “{}”", v["name"].as_str().unwrap_or_default())),
                    Err(e) => mail.say(format!("Project not saved: {e}")),
                });
            }
            "open_project" | "new_project" => {
                if ui.native_project_status()["dirty"].as_bool() == Some(true) {
                    ws.set_status("This project has unsaved changes — Save it first.".into());
                    return;
                }
                let open = action == "open_project";
                std::thread::spawn(move || {
                    let r = if open { ui.native_open_project() } else { ui.native_new_project() };
                    match r {
                        Ok(v) if v["cancelled"].as_bool() == Some(true) => {}
                        Ok(v) => mail.say(if open { format!("Opened “{}”", v["name"].as_str().unwrap_or_default()) } else { "New project".into() }),
                        Err(e) => mail.say(format!("Project not opened: {e}")),
                    }
                });
            }
            "imported" => menus::after_import(&ui, &ws, &self.state, &mail),
            "new_service" => ws.invoke_new_playlist(),
            "show_app_menu" => {
                #[cfg(windows)]
                if let Some(menu) = self.app.menu.as_ref() {
                    let (x, y) = APP_MENU_AT.with(|c| c.get());
                    self.win_menu.show(menu, x as f64, y as f64);
                }
            }
            "versions" => {
                let src = if ws.get_editing() { self.state.borrow().edit.as_ref().and_then(|d| d["src"].as_str().map(str::to_string)) } else { presentations::shown(&self.state) };
                match src {
                    Some(src) => menus::versions_menu(&ui, &ws, &self.state, &src, 380.0, 60.0),
                    None => fail(&ws, "Select a presentation first."),
                }
            }
            // The rest of the menu bar (like the regular workspace's runAction).
            "settings" => ws.invoke_open_settings(),
            "configure_screens" => {
                settings::open_at(&ws, settings::page::SCREENS);
            }
            "check_updates" => updates::show(&ui, &ws),
            // Edit menu: the same keys, to whatever has the keyboard (a text field, or the
            // slide boxes in Edit).
            "edit_undo" => send_shortcut(&ws, "z", false),
            "edit_redo" => send_shortcut(&ws, "z", true),
            "edit_cut" => send_shortcut(&ws, "x", false),
            "edit_copy" => send_shortcut(&ws, "c", false),
            "edit_paste" => send_shortcut(&ws, "v", false),
            "edit_select_all" => send_shortcut(&ws, "a", false),
            "about" | "changelog" => {
                settings::open_at(&ws, settings::page::ABOUT);
            }
            "import_media" => {
                ws.set_tab(0);
                ws.invoke_tab_changed(0);
                ws.invoke_import_media();
            }
            "import_audio" => ws.invoke_import_audio(),
            "import_pres" => slide_import::choose(&ws),
            "new_pres" => menus::new_presentation(&ui, &ws, &self.state),
            "import_bible" => scripture::import_bible(&ui, &ws),
            "apply_theme" => {
                if ws.get_editing() {
                    ws.invoke_ed_action("applytheme".into(), SharedString::default());
                } else {
                    let cur = presentations::shown(&self.state).unwrap_or_default();
                    match cur.strip_prefix("file:").filter(|p| p.to_ascii_lowercase().ends_with(".bcog")) {
                        Some(path) => menus::apply_template_to(&ui, &ws, &self.state, path.to_string(), ws.get_title_text().to_string(), cur.clone()),
                        None => fail(&ws, "Select a presentation first."),
                    }
                }
            }
            "save_theme" => {
                if ws.get_editing() && !self.state.borrow().cue.is_empty() {
                    ws.invoke_ed_action("savetheme".into(), SharedString::default());
                } else {
                    fail(&ws, &format!("Open the slide in Edit mode ({}), then choose Save Slide as Template.", keys::show("Ctrl+E")));
                }
            }
            "export_bundle" => {
                ws.invoke_ed_flush();
                ws.set_status("Making the bundle…".into());
                std::thread::spawn(move || match ui.native_export_bundle() {
                    Ok(v) if v["cancelled"].as_bool() == Some(true) => mail.say("Export cancelled"),
                    Ok(v) => mail.say(format!("Exported “{}”", v["name"].as_str().unwrap_or_default())),
                    Err(e) => mail.say(format!("Bundle not made: {e}")),
                });
            }
            "import_bundle" => {
                // A bundle replaces the services and settings here (and on your other
                // computers once it syncs): asked first.
                menus::ask(&ws, "Import a bundle? Its services, playlists and settings replace the ones here, and sync to your other computers. Your presentations stay.", "Import", move |_ws| {
                    let (ui, mail) = (ui.clone(), mail.clone());
                    std::thread::spawn(move || match ui.native_import_bundle() {
                        Ok(v) if v["cancelled"].as_bool() == Some(true) => {}
                        Ok(v) => mail.say(format!("Imported “{}”", v["name"].as_str().unwrap_or_default())),
                        Err(e) => mail.say(format!("Bundle not imported: {e}")),
                    });
                });
            }
            "export_pres" => {
                let src = if ws.get_editing() { self.state.borrow().edit.as_ref().and_then(|d| d["src"].as_str().map(str::to_string)) } else { presentations::shown(&self.state) };
                match src.filter(|s| s.starts_with("file:")) {
                    Some(src) => menus::background(&ws, move || ui.native_export_presentation(&src).map_err(|e| e.to_string()), |ws, r| match r {
                        Ok(v) if v["cancelled"].as_bool() == Some(true) => {}
                        Ok(v) => ws.set_status(format!("Exported “{}”", v["name"].as_str().unwrap_or("")).into()),
                        Err(e) => fail(ws, format!("Presentation not exported: {e}")),
                    }),
                    None => fail(&ws, "Select a presentation first."),
                }
            }
            "revert" => {
                if ws.get_editing() {
                    ws.invoke_ed_revert_ask();
                }
            }
            "reveal" => {
                let path = if ws.get_editing() {
                    self.state.borrow().edit.as_ref().and_then(|d| d["path"].as_str().map(str::to_string))
                } else {
                    presentations::shown(&self.state).as_deref().and_then(|c| c.strip_prefix("file:")).map(str::to_string)
                };
                match path {
                    Some(p) => churchshow::platform::reveal(std::path::Path::new(&p)),
                    None => fail(&ws, "Select a presentation first."),
                }
            }
            "library_synced" => {
                menus::fill(&ui, &ws, &self.state, true);
                ws.invoke_files_synced();
            }
            "reload_library" => {
                menus::fill(&ui, &ws, &self.state, true);
                ws.set_status("Library reloaded".into());
            }
            "find" => {
                if ws.get_editing() {
                    ws.invoke_ed_done();
                }
                ws.invoke_focus_filter();
            }
            "edit_selected" | "mode_edit" => {
                if !ws.get_editing() {
                    ws.invoke_edit();
                }
            }
            "mode_show" => {
                if ws.get_editing() {
                    ws.invoke_ed_done();
                }
            }
            "layout_reset" => {
                ws.invoke_reset_layout();
                ws.set_status("Panel sizes reset".into());
            }
            // Close Panel (the keys' Ctrl+W / ⌘W): the window or panel on top, never the main window.
            "close_panel" => {
                ws.invoke_close_top();
            }
            "edit_duplicate" => send_shortcut(&ws, "d", false),
            "normal" => {
                ws.set_thumb_width(220.0);
                ws.invoke_thumb_size_done();
            }
            "bigger" | "smaller" => {
                let w = (ws.get_thumb_width() + if action == "bigger" { 30.0 } else { -30.0 }).clamp(150.0, 420.0);
                ws.set_thumb_width(w);
                ws.invoke_thumb_size_done();
            }
            "help_keys" => ws.set_keys_open(true),
            "service_layout" => {
                // Sidebar lists (Items A) ↔ grid groups (Items B), kept on this computer.
                let on = !services::grid_groups();
                services::set_grid_groups(on);
                ui.native_set_pref("service_layout", if on { "grid" } else { "sidebar" });
                ws.set_item_groups(on);
                ws.set_status(if on { "Service layout: grid groups. Click an item's name to close or open it." } else { "Service layout: sidebar lists. Click a section in the sidebar to list its items." }.into());
                let current = self.state.borrow().current.clone();
                if let Some(src) = current {
                    let name = ws.get_title_text().to_string();
                    load_slides(&ui, &ws, &self.state, &src, &name);
                }
                menus::fill(&ui, &ws, &self.state, false);
            }
            a if a.starts_with("ed_") => {
                // Edit menu: opens Edit first when needed.
                if !ws.get_editing() {
                    ws.invoke_edit();
                }
                if !ws.get_editing() {
                    return;
                }
                let selected = ws.get_ed_selected() >= 0;
                match a {
                    "ed_duplicate" => ws.invoke_ed_duplicate_slide(),
                    "ed_delete" => ws.invoke_ed_delete_slide(),
                    "ed_up" => ws.invoke_ed_action("move".into(), "-1".into()),
                    "ed_down" => ws.invoke_ed_action("move".into(), "1".into()),
                    "ed_fill" if selected => ws.invoke_ed_action("fillscreen".into(), SharedString::default()),
                    "ed_autosize" if selected => ws.invoke_ed_set_look("autosize".into(), if ws.get_ed_autosize() { "0" } else { "1" }.into()),
                    "ed_fill" | "ed_autosize" => fail(&ws, "Select a text box first."),
                    "ed_apply_all" => ws.invoke_ed_action("apply_all".into(), SharedString::default()),
                    _ => {}
                }
            }
            "multiview" => ws.invoke_open_multiview(),
            "alerts" => {
                // Right under the Alerts button.
                screens::alerts_menu(&ui, &ws, &proxy, ws.get_alerts_x(), 52.0);
            }
            "lyrics_link" => {
                // The QR code window is open for a lyrics code: the server is started by now; its address goes in.
                match ui.native_state()["remote"]["url"].as_str() {
                    Some(url) => {
                        ws.set_qr_link(format!("{url}lyrics").into());
                        if ws.get_qr_caption().is_empty() {
                            ws.set_qr_caption("Follow the lyrics".into());
                        }
                    }
                    None => fail(&ws, "The phone server couldn't start because its port is taken, so the lyrics code can't be made. Quit other presentation apps and try again."),
                }
            }
            "remote" => {
                // Started by now (if it could be): show where phones go, or close it again.
                if ws.get_remote_open() {
                    return ws.set_remote_open(false);
                }
                let st = ui.native_state();
                let Some(url) = st["remote"]["url"].as_str() else {
                    return ws.set_status("The phone remote couldn't start (its port is taken).".into());
                };
                let pin = st["remote"]["pin"].as_str().unwrap_or_default();
                ws.set_remote_url(url.into());
                ws.set_remote_pin(pin.into());
                let link = crate::qr::remote_link(url, Some(pin));
                if let Some(img) = qr_image(&link) {
                    ws.set_remote_qr(img);
                }
                // The congregation's Lyrics page: no PIN in its code.
                if let Some(img) = qr_image(&format!("{url}lyrics")) {
                    ws.set_lyrics_qr(img);
                }
                ws.set_remote_open(true);
            }
            "quit" => {
                if ws.get_quit_asking() {
                    return; // the question is already up
                }
                // Typing that's waiting is saved; everything else already is.
                ws.invoke_ed_flush();
                // A change that can't be saved never traps you: it's kept for recovery (Church
                // Show offers it next time) and quitting is still one click.
                let unsaved = if ws.get_editing() && ws.get_ed_dirty() { ui.native_edit_save_quietly().err() } else { None };
                // Only something on a screen, or a change that couldn't be saved, is asked about.
                let live = self.app.output.is_some() || self.app.stage.is_some();
                if !live && unsaved.is_none() {
                    let _ = proxy.send_event(Ev::QuitDecision(true));
                    return;
                }
                ws.set_quit_has_changes(false);
                let mut note = String::new();
                if let Some(e) = unsaved {
                    note = format!("Your last change couldn't be saved ({e}). It's kept, and Church Show offers it back when it opens. ");
                }
                if live {
                    note.push_str("The screens and audio stop.");
                }
                ws.set_quit_note(note.trim().to_string().into());
                ws.set_quit_asking(true);
            }
            other => ws.set_status(format!("“{other}” isn't in the native window yet — use the regular workspace for it.").into()),
        }
    }

    /// Shows the show's state (what's live, presenting, black), the project, and
    /// news from workers in the window.
    fn refresh(&mut self) {
        let Some(ws) = self.ws() else { return };
        if let Some(s) = self.mail.status.lock().unwrap_or_else(|e| e.into_inner()).take() {
            ws.set_status(s.into());
        }
        if let Some(notice) = self.app.ui.as_ref().and_then(|ui| ui.native_take_recovery()) {
            ws.set_recovery_text(notice.text().into());
            ws.set_recovery_failed(notice.failed);
            ws.set_recovery_src(notice.recovered.map(|(src, _)| src).unwrap_or_default().into());
        }
        // Not while something is dragged or boxed: the lists under the pointer are replaced here, and a row
        // that goes away mid-drag never sees the button come up. It waits (the flag stays) for the next round.
        let in_hand = ws.get_drag_active() || !ws.global::<DragState>().get_box_list().is_empty();
        if !in_hand
            && self.mail.reload.swap(false, Ordering::Relaxed)
            && let Some(ui) = self.app.ui.clone()
        {
            fill_library(&ui, &ws, &self.state);
            // Another project: its media, audio, songs too.
            panels::fill_audio(&ui, &ws);
            ws.invoke_tab_changed(ws.get_tab());
        }
        // Dropped files: imported once no more have come for a moment.
        if self.drop_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(150))
            && let Some(ui) = self.app.ui.clone()
        {
            self.drop_at = None;
            let paths = std::mem::take(&mut self.dropped);
            ws.set_drop_note(SharedString::default());
            let (presentations, other): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| slide_import::is_office(path));
            if !other.is_empty() {
                ui.import_dropped(other);
            }
            slide_import::open(&ws, presentations);
        }
        // The update window follows every change at once (it skips unchanged states).
        if let Some(ui) = self.app.ui.clone() {
            updates::update(&ws, &ui.updater.view(), ui.live());
            let acct = ui.account.view();
            account::update(&ws, &acct);
            account::update_sync(&ws, &acct, &ui.sync);
        }
        // The live pane (a few times a second: video progress, other screens).
        if self.live_checked.elapsed() >= Duration::from_millis(250)
            && let Some(ui) = self.app.ui.clone()
        {
            self.live_checked = Instant::now();
            let t = Instant::now();
            server::list_nearby(&ui, &ws);
            live::update(&ui, &ws, &self.state);
            crate::slow("live pane", t);
            let t = Instant::now();
            menus::current_tick(&ui, &ws, &self.state);
            crate::slow("current tick", t);
            let t = Instant::now();
            teams::update(&ui, &ws, &self.state);
            account::update_planner(&ws);
            crate::slow("teams+planner", t);
        }
        // After an unplanned verse (Send to live): what Resume goes back to.
        let resume = match self.app.unplanned.as_ref() {
            Some((_, back, _)) if back.starts_with("op:") => "service",
            Some(_) => "presentation",
            None => "",
        };
        if ws.get_resume_name() != resume {
            ws.set_resume_name(resume.into());
        }
        let key = LiveKey {
            src: self.app.src.clone(),
            shown: self.app.place_up(),
            steps: self.app.steps,
            index: self.app.index,
            cleared: self.app.slide_cleared,
            black: self.app.black,
            presenting: self.app.output.is_some(),
            audio: self.app.audio_name.clone(),
            main_on: false,
            others: Vec::new(),
            items_on: Vec::new(),
            main_item: (self.app.main_src.0.clone(), self.app.main_src.1 as u64),
        };
        // Like the regular workspace: what's on each screen (only while presenting).
        let mut key = key;
        if key.presenting {
            let on = self.app.on_screens();
            key.main_on = on.iter().any(|e| e["screen"] == "main");
            key.items_on = on.iter().filter_map(|e| Some((e["src"].as_str()?.to_string(), e["item"].as_u64()?))).collect();
            let running: HashSet<&str> = on.iter().filter_map(|e| e["screen"].as_str()).collect();
            key.others = self.app.channels.iter().filter(|c| running.contains(c.id.as_str())).filter_map(|c| Some((c.src.clone(), c.place_up()?))).collect();
        }
        if key == self.last {
            if std::mem::take(&mut self.state.borrow_mut().relive) {
                mark_live(&ws, &self.state, &key);
            }
            return;
        }
        self.state.borrow_mut().relive = false;
        self.last = key.clone();
        ws.set_presenting(key.presenting);
        mark_live(&ws, &self.state, &key);
        if let Some(ui) = &self.app.ui {
            let opened = services::follow_live(ui, &ws, &self.state, &key.src, key.shown.filter(|_| !key.black), key.index, &key.main_item, key.presenting);
            reveal_live(&ws, &self.state, &key, opened);
            menus::mark_live(ui, &ws);
            panels::fill_audio_with(ui, &ws, key.audio.as_deref().unwrap_or(""));
        }
    }
}

thread_local! {
    /// Main's source and place the last time the cards were marked (to see Next and Previous).
    /// `LiveKey::steps` the last time the cards were marked.
    static LAST_STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static LAST_INDEX: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
}

/// The slide Edit opens: the one picked (arrow keys, ⌘ or Shift), else the one clicked last, else the one on Main
/// when this list is live (Next and Previous move it), else the first.
fn slide_to_edit(ui: &Arc<crate::ui::Ui>, state: &Rc<RefCell<State>>) -> usize {
    let st = state.borrow();
    if let Some(i) = st.slide_lead.or_else(|| st.slide_picks.iter().next().copied()).or(st.last_slide) {
        return i;
    }
    let live = ui.native_state();
    let here = st.current.as_deref().is_some_and(|c| live["src"].as_str() == Some(c));
    if here { live["index"].as_u64().unwrap_or(0) as usize } else { 0 }
}

/// Outlines slides like the regular workspace: red = on a screen; the current slide
/// gets a quiet outline when it isn't (not presenting).
fn mark_live(ws: &Workspace, state: &Rc<RefCell<State>>, key: &LiveKey) {
    let current = state.borrow().current.clone().unwrap_or_default();
    let live_here = current == key.src;
    // The slide clicked last is outlined too (quietly: after Clear all it isn't on a screen).
    // Next or Previous (keys, clicker, buttons) moving Main somewhere else ends that: only the slide
    // that's up is outlined then.
    if live_here {
        let moved = LAST_INDEX.with(|l| l.replace(Some((key.src.clone(), key.index))) != Some((key.src.clone(), key.index)));
        let mut st = state.borrow_mut();
        if moved && st.last_slide.is_some_and(|c| c != key.index) {
            st.last_slide = None;
        }
    }
    let clicked = state.borrow().last_slide;
    let slides = ws.get_slides();
    for i in 0..slides.row_count() {
        if let Some(mut c) = slides.row_data(i) {
            let n = c.index as usize;
            let cur = live_here && key.shown == Some(n) && !key.black;
            let other = key.others.iter().any(|(s, k)| *s == current && *k == n);
            let live = (cur && key.main_on) || other;
            let cur = (cur || clicked == Some(n)) && !live;
            if c.live != live || c.cur != cur {
                c.live = live;
                c.cur = cur;
                slides.set_row_data(i, c);
            }
        }
    }
    // Service items: a header says On screen while one of its slides is.
    let heads = ws.get_item_heads();
    for h in 0..heads.row_count() {
        if let Some(mut x) = heads.row_data(h) {
            let on = head_live(&slides, &x);
            if x.live != on {
                x.live = on;
                heads.set_row_data(h, x);
            }
        }
    }
    // Several-item lists: the heading of an item that's up says LIVE.
    let blocks = ws.get_blocks();
    // Each heading's item.
    let first_item = state.borrow().block_items.clone();
    for b in 0..blocks.row_count() {
        if let Some(mut x) = blocks.row_data(b) {
            let on = key.items_on.iter().any(|(s, it)| *s == current && Some(it) == first_item.get(b));
            if x.live != on {
                x.live = on;
                blocks.set_row_data(b, x);
            }
        }
    }
}

/// Next or Previous (not a Loop section moving on by itself), or a section that opened because Main went to it
/// (`opened`): the slide Main is on scrolls into view. Call it once that section is laid out.
fn reveal_live(ws: &Workspace, state: &Rc<RefCell<State>>, key: &LiveKey, opened: bool) {
    let stepped = LAST_STEPS.with(|l| l.replace(key.steps)) != key.steps;
    let live_here = state.borrow().current.as_deref() == Some(key.src.as_str());
    if (stepped || opened) && live_here && !ws.get_editing() && let Some(at) = ws.get_slides().iter().position(|c| c.index as usize == key.index) {
        ws.invoke_reveal_slide(at as i32);
    }
}

impl CustomApplicationHandler for Bridge {
    fn resumed(&mut self, el: &ActiveEventLoop) -> EventResult {
        *self.mail.displays.lock().unwrap_or_else(|e| e.into_inner()) = el
            .available_monitors()
            .enumerate()
            .map(|(i, m)| {
                let z = m.size();
                format!("{}: {} ({}×{})", i + 1, m.name().unwrap_or_else(|| "Display".into()), z.width, z.height)
            })
            .collect();
        self.app.resumed(el);
        EventResult::Propagate
    }

    fn window_event(
        &mut self,
        el: &ActiveEventLoop,
        window_id: winit::window::WindowId,
        winit_window: Option<&winit::window::Window>,
        slint_window: Option<&slint::Window>,
        event: &winit::event::WindowEvent,
    ) -> EventResult {
        // Multiview's own window: closing it closes only Multiview, and none of the rest is for it.
        if slint_window.is_some_and(multiview::owns) {
            return multiview::event(self.ws().as_ref(), event);
        }
        // Windows: the menu bar goes in the workspace window (hidden; see WinMenu), and an
        // Alt tap opens it.
        #[cfg(windows)]
        if slint_window.is_some() {
            if let (Some(w), Some(m)) = (winit_window, &self.app.menu) {
                self.win_menu.attach(m, w);
            }
            if self.win_menu.alt_tapped(event) {
                APP_MENU_AT.with(|c| c.set(APP_MENU_HOME));
                self.app.action = (self.app.action.0 + 1, "show_app_menu".to_string());
            }
        }
        #[cfg(not(windows))]
        let _ = winit_window;
        // Files from Finder / Explorer: imported (like the regular workspace).
        if slint_window.is_some() {
            match event {
                winit::event::WindowEvent::HoveredFile(_) => {
                    if let Some(ws) = self.ws() {
                        ws.set_drop_note("Drop to add to the Library".into());
                    }
                }
                winit::event::WindowEvent::HoveredFileCancelled => {
                    if let Some(ws) = self.ws() {
                        ws.set_drop_note(SharedString::default());
                    }
                }
                winit::event::WindowEvent::DroppedFile(path) => {
                    // Each file comes as its own event: gathered and imported together.
                    self.dropped.push(path.clone());
                    self.drop_at = Some(Instant::now());
                }
                _ => {}
            }
        }
        // Mouse wheel notches scroll smoothly (see wheel.rs); trackpads pass through.
        if let (Some(win), Some(ws)) = (slint_window, self.ws()) {
            match event {
                winit::event::WindowEvent::CursorMoved { position, .. } => {
                    let k = win.scale_factor();
                    wheel::cursor(slint::LogicalPosition::new(position.x as f32 / k, position.y as f32 / k));
                }
                winit::event::WindowEvent::MouseWheel { delta: winit::event::MouseScrollDelta::LineDelta(x, y), .. } => {
                    wheel::notch(&ws, (*x, *y));
                    return EventResult::PreventDefault;
                }
                _ => {}
            }
        }
        // A right-click while a menu is open: the old menu closes first, so the click reaches
        // what's under it and opens that menu (instead of only closing the old one).
        if slint_window.is_some()
            && matches!(event, winit::event::WindowEvent::MouseInput { state: winit::event::ElementState::Pressed, button: winit::event::MouseButton::Right, .. })
            && let Some(ws) = self.ws()
            && ws.get_ctx_items().row_count() > 0
        {
            ws.invoke_ctx_close();
        }
        // Back from minimized (or covered, or another window was in front): on Windows the
        // window's picture is gone by then, but only changed parts would be redrawn, so the
        // window behind showed through. The whole window is redrawn instead.
        if slint_window.is_some() && matches!(event, winit::event::WindowEvent::Focused(true) | winit::event::WindowEvent::Occluded(false) | winit::event::WindowEvent::Resized(_))
            && let Some(ws) = self.ws()
        {
            ws.set_repaint_tick(!ws.get_repaint_tick());
            if matches!(event, winit::event::WindowEvent::Focused(true))
                && ws.window().with_winit_window(|w| w.id() == window_id) == Some(true)
                && let Some(st) = &mut self.app.stage
            {
                st.front.workspace_focused(Instant::now());
            }
            if matches!(event, winit::event::WindowEvent::Resized(_)) {
                winplace::resized(self.app.ui.as_ref(), &ws);
            }
        }
        if slint_window.is_some() {
            // The workspace: closing it asks about unsaved changes first.
            if matches!(event, winit::event::WindowEvent::CloseRequested) {
                self.app.request_quit(el);
                return EventResult::PreventDefault;
            }
            return EventResult::Propagate;
        }
        // The show's own windows (outputs, stage).
        self.app.window_event(el, window_id, event.clone());
        EventResult::PreventDefault
    }

    fn new_events(&mut self, el: &ActiveEventLoop, _cause: winit::event::StartCause) -> EventResult {
        self.drain(el);
        EventResult::Propagate
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) -> EventResult {
        self.drain(el);
        self.app.about_to_wait(el);
        // The presenter sets how long to sleep (up to a second when nothing moves), and Slint only adds
        // its own wake-up when nobody has. So the workspace's timers (a wheel glide, the live picture,
        // anything animating in the window) waited for the presenter's next wake-up, up to a second late.
        // Wake for whichever comes first.
        if let Some(next) = slint::platform::duration_until_next_timer_update() {
            let slint_at = Instant::now() + next;
            if let ControlFlow::WaitUntil(at) = el.control_flow()
                && slint_at < at
            {
                el.set_control_flow(ControlFlow::WaitUntil(slint_at));
            }
        }
        self.actions();
        let t = Instant::now();
        self.refresh();
        crate::slow("refresh", t);
        EventResult::Propagate
    }
}

/// A PNG (a slide thumbnail) as pixels Slint can show (made off the main thread).
/// A QR code as a picture (white border included), drawn crisp at any size.
fn qr_image(text: &str) -> Option<slint::Image> {
    let rows = crate::qr::encode(text)?;
    let n = rows.len() + 8;
    let mut px = SharedPixelBuffer::<slint::Rgb8Pixel>::new(n as u32, n as u32);
    for (i, p) in px.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % n) as i64 - 4, (i / n) as i64 - 4);
        let dark = x >= 0 && y >= 0 && rows.get(y as usize).and_then(|r| r.get(x as usize)).copied().unwrap_or(false);
        let v = if dark { 0 } else { 255 };
        *p = slint::Rgb8Pixel { r: v, g: v, b: v };
    }
    Some(slint::Image::from_rgb8(px))
}

pub(super) fn png_pixels(png: &[u8]) -> Option<SharedPixelBuffer<slint::Rgba8Pixel>> {
    let img = image::load_from_memory(png).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Some(SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(img.as_raw(), w, h))
}

/// A problem to show (red, a little longer — like the regular workspace's error toasts).
pub(super) fn fail(ws: &Workspace, msg: impl Into<SharedString>) {
    let msg: SharedString = msg.into();
    ws.set_err_text(msg.clone());
    ws.set_status(msg);
}

/// Our renderer's premultiplied 0xAARRGGBB pixels as a Slint image.
/// A picture's pixels made to fit `size` (pixels; never made bigger), for a slint image.
fn live_pixels(img: &churchshow::render::Image, size: (f32, f32)) -> SharedPixelBuffer<slint::Rgba8Pixel> {
    let fit = (size.0 / img.width as f32).min(size.1 / img.height as f32);
    let small;
    let img = if fit > 0.0 && fit < 1.0 {
        let (w, h) = (((img.width as f32 * fit).round() as u32).max(1), ((img.height as f32 * fit).round() as u32).max(1));
        let mut out = churchshow::render::Image::new(w, h);
        let r = churchshow::render::PxRect::new(0.0, 0.0, w as f32, h as f32);
        out.draw_image(img, r, r, 1.0);
        small = out;
        &small
    } else {
        img
    };
    let mut buf = SharedPixelBuffer::<slint::Rgba8Pixel>::new(img.width, img.height);
    for (d, &p) in buf.make_mut_slice().iter_mut().zip(&img.pixels) {
        *d = slint::Rgba8Pixel { r: (p >> 16) as u8, g: (p >> 8) as u8, b: p as u8, a: (p >> 24) as u8 };
    }
    buf
}

/// The library on the left; keeps (or picks) what's shown in the middle.
pub(super) fn fill_library(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    menus::fill(ui, ws, state, true);
}

/// A screen's latest picture and its version: its own when it has one (a lane plays there, the main screen
/// too), else Main's for the main screen. The big preview and the screen menu both use this.
pub(super) fn screen_picture(ui: &crate::ui::Ui, id: &str) -> (u64, Option<Arc<churchshow::render::Image>>) {
    match ui.native_channel_preview(id) {
        Some((v, i)) => (v, Some(i)),
        None if id == "main" => ui.native_preview(),
        None => (0, None),
    }
}

/// Lists a presentation's or playlist's slides and loads their thumbnails in the background.
pub(super) fn load_slides(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, name: &str) {
    let opened = Instant::now();
    // A presentation with sections of its own opens as those.
    let list = presentations::sectioned(ui, src);
    let src = list.as_deref().unwrap_or(src);
    load_slides_now(ui, ws, state, src, name);
    ws.set_selected_row(presentations::row_of(src).into());
    crate::ui::took(&format!("opened {}", src.chars().take(60).collect::<String>()), opened);
}

/// Nothing is open (what was here was deleted): its slides, sections, times and tabs go too.
pub(super) fn empty_slides(ws: &Workspace, state: &Rc<RefCell<State>>) {
    screens::clear_lanes(ws);
    {
        let mut st = state.borrow_mut();
        st.focus = None;
        st.last_slide = None;
        st.slide_picks.clear();
        st.slide_anchor = None;
        st.slide_lead = None;
    }
    ws.set_focus_on(false);
    ws.set_focus_block(-1);
    ws.set_focus_next(Default::default());
    ws.set_selected_section(Default::default());
    ws.set_loop_bar_on(false);
    ws.set_renaming_head(-1);
    ws.set_blocks(ModelRc::new(VecModel::<SlideBlock>::default()));
    ws.set_item_heads(ModelRc::new(VecModel::<ItemHead>::default()));
    ws.set_block_rows(0);
    ws.set_block_heads(0);
    ws.set_slides(ModelRc::new(VecModel::<SlideCard>::default()));
    ws.set_is_playlist(false);
    ws.set_is_service(false);
    ws.set_is_presentation(false);
    ws.set_is_file(false);
    ws.set_can_edit(false);
    ws.set_title_live(false);
    ws.global::<TeamsData>().set_read_only(false);
    ws.set_grid_empty_title("Nothing is open".into());
    ws.set_grid_empty_text("Choose a presentation or service on the left.".into());
}

fn load_slides_now(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, name: &str) {
    // The same service again (something was added): the same section stays on its own.
    let keep_focus = state.borrow().focus.clone().filter(|_| state.borrow().current.as_deref() == Some(src));
    // The same list shown again (a Loop setting, a look or an added item): each slide that's still in the same
    // place keeps its picture until the new one is drawn, so the cards don't go blank for a frame.
    let old_thumbs: Vec<(SharedString, SharedString, slint::Image)> = if state.borrow().current.as_deref() == Some(src) {
        ws.get_slides().iter().map(|c| (c.label, c.detail, c.thumb)).collect()
    } else {
        Vec::new()
    };
    if let Some(id) = src.strip_prefix("op:") {
        services::convert_on_open(ui, ws, state, id);
    }
    let read_only = teams::row_access(src).0;
    ws.global::<TeamsData>().set_read_only(read_only);
    ws.set_selected_src(src.into());
    // A name being typed belongs to a group that may have moved.
    ws.set_renaming_head(-1);
    ws.set_blocks(ModelRc::new(VecModel::<SlideBlock>::default()));
    let (title, items, slides) = match ui.native_deck(src) {
        Ok(d) => d,
        Err(e) => {
            screens::clear_lanes(ws);
            ws.set_title_text(name.into());
            ws.set_grid_empty_title("Can't open this".into());
            ws.set_grid_empty_text(e.to_string().into());
            ws.set_is_file(false);
            ws.set_is_playlist(false);
            ws.set_item_heads(ModelRc::new(VecModel::<ItemHead>::default()));
            ws.set_slides(ModelRc::new(VecModel::<SlideCard>::default()));
            return;
        }
    };
    if state.borrow_mut().current.replace(src.to_string()).as_deref() != Some(src) {
        ws.invoke_slides_top();
    }
    ready::soon(ui, ws, state);
    let playlist = src.starts_with("op:");
    // Church Show presentations can be edited here (playlists are edited item by item).
    ws.set_can_edit(!read_only && src.starts_with("file:") && src.to_ascii_lowercase().ends_with(".bcog"));
    ws.set_is_playlist(playlist);
    ws.set_is_service(src.strip_prefix("op:").and_then(crate::oplist::find).is_some_and(|l| l.is_service()));
    ws.set_is_file(src.starts_with("file:"));
    {
        let mut st = state.borrow_mut();
        st.last_slide = None;
        st.relive = true;
        st.slide_picks.clear();
        st.slide_anchor = None;
        // The arrows were at a slide of the last list; this list has its own.
        st.slide_lead = None;
    }
    ws.set_title_text(if title.is_empty() { name.into() } else { title.into() });
    // A Church Show playlist or service: its stored entries (screens, and sections).
    let list = if playlist { src.strip_prefix("op:").and_then(crate::oplist::find) } else { None };
    let service = list.as_ref().is_some_and(|l| l.is_service());
    let presentation = list.as_ref().is_some_and(|l| l.presentation().is_some());
    ws.set_is_presentation(presentation);
    let (empty_title, empty_text) = if presentation {
        ("Nothing in this presentation yet", "Drag slides, songs, media or verses here. Select a section on the left to add to it.")
    } else if service {
        ("Nothing in this service yet", "Drag songs, presentations, media or verses here.")
    } else if playlist {
        ("This playlist is empty", "Drag presentations, pictures, videos or verses here, or right-click them and choose Add to Service, then Playlists.")
    } else {
        ("No slides", "This presentation is empty.")
    };
    ws.set_grid_empty_title(empty_title.into());
    ws.set_grid_empty_text(empty_text.into());
    let own = src.starts_with("file:") && src.to_ascii_lowercase().ends_with(".bcog");
    let stored: &[crate::oplist::Entry] = list.as_ref().map_or(&[], |l| &l.items);
    let sections = list.as_ref().filter(|_| stored.iter().any(|e| e.is_section())).map(|l| l.sections()).unwrap_or_default();
    let has_sections = !sections.is_empty();
    if has_sections {
        // Each section says what to do when it's empty.
        ws.set_grid_empty_title(Default::default());
    }
    let slide_entry: Vec<Option<(String, Option<Vec<String>>)>> = crate::oplist::entries_for_slides(stored, slides.iter().map(|s| (s.source.as_str(), s.item)))
        .into_iter()
        .map(|e| e.map(|(key, _, e)| {
            // A presentation's own slides go to the screens chosen for the presentation.
            let screens = list.as_ref().and_then(|l| if l.presentation().is_some() { ui.native_route(&e.src) } else { l.screens_of(e) });
            (key, screens)
        }))
        .collect();
    let block_sections: Vec<String> = sections.iter().map(|s| s.key()).collect();
    // A service whose items can take slides (its own copies of them can be made here).
    let joins_ok = service && src.strip_prefix("op:").is_some_and(service_clips::edits_clips);
    // Lists of several items (playlists), and services with sections: a
    // heading over each item's (or section's) slides.
    let multi = (!playlist && items.len() > 1) || has_sections;
    let screens = menus::screens(ui);
    let route_of = |i: usize| -> Option<Option<Vec<String>>> { (playlist && screens.len() > 1).then(|| slide_entry[i].as_ref().and_then(|e| e.1.clone())) };
    let media_icon = |s: &crate::deck::Slide| match s.media.as_ref().filter(|m| m.path.is_some()).map(|m| m.kind) {
        Some(churchshow::media::MediaKind::Audio) => "music_note",
        Some(churchshow::media::MediaKind::Video) => "videocam",
        Some(churchshow::media::MediaKind::Image) => "image",
        None => "",
    };
    // Services: each item is its own panel with a header (its name, icon and slide count) and its slides under it.
    // With the Grid groups layout (Items B) clicking the header closes the item down to the header alone.
    let groups = has_sections && services::grid_groups();
    let closed = |item: Option<&crate::deck::ServiceItem>| groups && item.is_some_and(|x| services::is_collapsed(src, x));
    // Every section has a heading, an empty one too: things can be dropped there.
    let mut blocks: Vec<SlideBlock> = sections
        .iter()
        .map(|s| SlideBlock {
            title: s.name.as_str().into(),
            icon: "bookmark_border".into(),
            src: format!("{src}#{}", s.key()).into(),
            empty: true,
            starts: list.as_ref().and_then(|l| l.section_start(&s.key())).map(|t| crate::oplist::clock_label(&t)).unwrap_or_default().into(),
            ..Default::default()
        })
        .collect();
    let mut block_items: Vec<u64> = vec![u64::MAX; blocks.len()];
    let mut block = 0;
    let mut pos = 0;
    let slides_change = list.as_ref().is_some_and(|l| service_clips::edits_clips(&l.id));
    // The items with words on a slide.
    let worded: std::collections::HashSet<usize> = slides.iter().filter(|s| !s.text.trim().is_empty()).map(|s| s.item).collect();
    let cards: Vec<SlideCard> = slides
        .iter()
        .enumerate()
        .map(|(i, s)| {
            if has_sections {
                let key = |j: usize| slide_entry[j].as_ref().map(|e| e.0.as_str()).unwrap_or_default();
                if i == 0 || key(i) != key(i - 1) {
                    block = block_sections.iter().position(|k| k == key(i)).unwrap_or(block);
                    blocks[block].empty = false;
                    block_items[block] = s.item as u64;
                    pos = 0;
                }
            } else if multi && (i == 0 || slides[i - 1].item != s.item) {
                let icon = if s.scene.is_some() { "description" } else if media_icon(s) == "music_note" { "music_note" } else { "videocam" };
                blocks.push(SlideBlock { title: items.get(s.item).cloned().unwrap_or_default().into(), icon: icon.into(), ..Default::default() });
                block = blocks.len() - 1;
                block_items.push(s.item as u64);
                pos = 0;
            }
            let item_start = playlist && (i == 0 || slides[i - 1].item != s.item);
            // In a playlist every card shows its item; otherwise the group (or the media's name).
            let media_name = s.media.as_ref().and_then(|m| m.path.as_deref()).map(crate::teams::media_name).unwrap_or_default();
            let label = if playlist {
                items.get(s.item).cloned().unwrap_or_default()
            } else if !s.group.is_empty() {
                s.group.clone()
            } else if s.scene.is_none() {
                media_name
            } else {
                String::new()
            };
            // Church Show presentations choose how each slide comes in.
            let trans = s.scene.is_some() && (own || presentation && list.as_ref().is_some_and(|l| l.edits_in_place(&s.source)));
            // 0 the default, then the transitions in their menu order.
            let effect = match s.effect {
                Some(e) => e.index() as i32 + 1,
                None if s.transition == Some(0.0) => 1,
                None => 0,
            };
            let usual = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
            let secs = usual.iter().position(|t| Some(*t) == s.transition.filter(|t| *t > 0.0)).unwrap_or(1) as i32;
            // Like the regular workspace: an unusual time is listed as itself.
            let odd_secs = s.transition.filter(|t| *t > 0.0 && !usual.contains(t)).map(|t| format!("{t}s")).unwrap_or_default();
            let dots: Vec<Dot> = match route_of(i) {
                Some(route) => screens.iter().map(|(id, color)| Dot { color: *color, main: id == "main", on: route.as_ref().is_none_or(|r| r.contains(id)) }).collect(),
                None => Vec::new(),
            };
            // Like the regular workspace: the group's color, fully opaque.
            let bar = s.group_color.map(|c| slint::Color::from_rgb_f32(c.0.clamp(0.0, 1.0), c.1.clamp(0.0, 1.0), c.2.clamp(0.0, 1.0)));
            let label = SharedString::from(label);
            let detail: SharedString = s.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(180).collect::<String>().into();
            let thumb = old_thumbs.get(i).filter(|(l, d, _)| *l == label && *d == detail).map(|(_, _, t)| t.clone()).unwrap_or_default();
            let card = SlideCard {
                index: i as i32,
                label,
                own_name: if playlist { crate::deck::own_name(&slides, i).unwrap_or_default().into() } else { SharedString::default() },
                detail,
                thumb,
                live: false,
                item_start,
                trans,
                effect,
                secs,
                picked: false,
                odd_secs: odd_secs.into(),
                cur: false,
                has_bar: bar.is_some(),
                bar: bar.unwrap_or_default(),
                badge: media_icon(s).into(),
                dots: ModelRc::new(VecModel::from(dots)),
                block: block as i32,
                pos,
                heads: 0,
                head_icon: services::item_icon(&s.source).into(),
                hidden: closed(s.service_item.as_ref()),
                // Services: the item's first card, and whether pictures dropped into its box join its slides.
                item_head: (0..=i).rev().take_while(|j| slides[*j].item == s.item).last().unwrap_or(i) as i32,
                item_joins: has_sections && joins_ok && drops::takes_slides(&s.source),
                alone: drops::takes_alone(s, slides_change),
                onto: drops::Onto::of(&s.source, s.scene.is_some(), worded.contains(&s.item)) as i32,
                head_count: slides.iter().filter(|x| x.item == s.item).count() as i32,
                // "John 3:16 (KJV)": the name, and the version as a small badge.
                head: if has_sections && item_start { head_name(items.get(s.item).map_or("", |n| n.as_str())).0.into() } else { SharedString::default() },
                head_badge: if has_sections && item_start { head_name(items.get(s.item).map_or("", |n| n.as_str())).1.into() } else { SharedString::default() },
            };
            pos += 1;
            card
        })
        .collect();
    ws.set_slides(ModelRc::new(VecModel::from(cards)));
    ws.set_blocks(ModelRc::new(VecModel::from(blocks)));
    {
        let mut st = state.borrow_mut();
        st.block_items = block_items;
        st.block_sections = block_sections;
        st.slide_items = slides.iter().map(|s| s.item as u64).collect();
        st.focus = None;
    }
    services::show_all(ws);
    // Laid out once: by the section shown again, or here for the whole list.
    if let Some(k) = keep_focus {
        services::reshow(ui, ws, state, src, &k);
    } else {
        screens::clear_lanes(ws);
        lay_out_blocks(ws, ws.get_grid_cols());
    }
    load_thumbs(ui, ws, src, slides.len());
}

/// An item's header name and badge: "John 3:16 (KJV)" → ("John 3:16", "KJV").
pub(super) fn head_name(name: &str) -> (String, String) {
    match name.rsplit_once(" (").filter(|(_, v)| v.ends_with(')') && v.len() <= 12) {
        Some((n, v)) => (n.to_string(), v.trim_end_matches(')').to_string()),
        None => (name.to_string(), String::new()),
    }
}

/// Several-item lists: how many rows of cards are above each heading, and the item panels (for these columns).
/// The places come from grid::lay_out; this writes them into the models (only what changed).
pub(super) fn lay_out_blocks(ws: &Workspace, cols: i32) {
    let blocks = ws.get_blocks();
    let slides = ws.get_slides();
    let cards: Vec<SlideCard> = (0..slides.row_count()).filter_map(|i| slides.row_data(i)).collect();
    let input: Vec<grid::CardIn> = cards
        .iter()
        .map(|c| grid::CardIn { block: c.block.max(0) as usize, head: (!c.head.is_empty()).then_some(c.head_count.max(0) as usize), hidden: c.hidden })
        .collect();
    let l = grid::lay_out(&input, blocks.row_count(), cols.max(1) as usize);
    for (i, (mut c, at)) in cards.into_iter().zip(&l.cards).enumerate() {
        if c.pos != at.pos as i32 || c.heads != at.heads as i32 {
            (c.pos, c.heads) = (at.pos as i32, at.heads as i32);
            slides.set_row_data(i, c);
        }
    }
    let focus = usize::try_from(ws.get_focus_block()).unwrap_or(usize::MAX);
    ws.set_focus_rows(l.rows.get(focus).copied().unwrap_or(0) as i32);
    ws.set_focus_heads(l.heads.get(focus).copied().unwrap_or(0) as i32);
    ws.set_block_heads(l.total_heads() as i32);
    for b in 0..blocks.row_count() {
        let (rb, hb) = (l.rows_before[b] as i32, l.heads_before[b] as i32);
        if let Some(mut x) = blocks.row_data(b).filter(|x| x.rows_before != rb || x.heads_before != hb) {
            (x.rows_before, x.heads_before) = (rb, hb);
            blocks.set_row_data(b, x);
        }
    }
    let item_heads: Vec<ItemHead> = l
        .panels
        .iter()
        .enumerate()
        .filter_map(|(k, p)| {
            let c = slides.row_data(p.card)?;
            let mut h = ItemHead {
                block: p.block as i32,
                rows: p.rows as i32,
                idx: p.idx as i32,
                span: p.span as i32,
                name: c.head.clone(),
                badge: c.head_badge.clone(),
                icon: c.head_icon.clone(),
                count: c.head_count,
                collapsed: c.hidden,
                live: false,
                card: c.index,
                joins: c.item_joins,
                // Any of its slides: the first one can be a picture.
                backs: slides.iter().any(|x| x.item_head == c.item_head && x.onto == drops::Onto::Group as i32),
                last_in_block: l.panels.get(k + 1).is_none_or(|n| n.block != p.block),
            };
            // The headers' live marks follow the cards (mark_live keeps them up to date).
            h.live = head_live(&slides, &h);
            Some(h)
        })
        .collect();
    ws.set_item_heads(ModelRc::new(VecModel::from(item_heads)));
    ws.set_block_rows(l.total_rows() as i32);
}

/// One of an item's slides is live (its cards are the rows from its first card on).
/// Saves a group's new name in its service or playlist. A Bible version shown as the header's badge
/// ("KJV") stays on the name. An empty or unchanged name leaves it as it was.
fn rename_group(ui: &Arc<crate::ui::Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, card: i32, typed: &str) {
    let Some(src) = state.borrow().current.clone() else { return };
    let Some(list) = src.strip_prefix("op:").map(str::to_string) else { return };
    if typed.is_empty() || teams::row_access(&src).0 {
        return;
    }
    let Ok((_, names, deck)) = ui.native_deck(&src) else { return };
    let Some(slide) = deck.get(card.max(0) as usize) else { return };
    let stored = playlists::listed_items(&ui.native_library(), &list);
    let Some(position) = menus::playlist_item_index(&stored, &deck, slide) else { return };
    let old = names.get(slide.item).cloned().unwrap_or_default();
    let (old_name, badge) = head_name(&old);
    if typed == old_name {
        return;
    }
    let name = if badge.is_empty() { typed.to_string() } else { format!("{typed} ({badge})") };
    services::recorded(ui, ws, state, &src, &format!("Renamed “{old_name}” to “{typed}”"), || {
        ui.native_playlist_change("rename_item", serde_json::json!({ "playlist": list, "index": position, "name": name }))?;
        ui.invalidate(&src);
        let title = ws.get_title_text().to_string();
        load_slides(ui, ws, state, &src, &title);
        Ok(())
    });
}

fn head_live(slides: &ModelRc<SlideCard>, h: &ItemHead) -> bool {
    let first = h.card.max(0) as usize;
    (first..first + h.count.max(0) as usize).filter_map(|i| slides.row_data(i)).any(|c| c.live && c.index >= h.card && c.index < h.card + h.count)
}

/// Thumbnails: rendered and decoded on a worker at the size shown, each as it arrives
/// (and dropped if another presentation was picked meanwhile).
static THUMB_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many pixels a picture shown `shown` logical px wide needs to be sharp on this display
/// (`scale` = Windows display scaling): rounded up to a step of 32, so a few pixels more or
/// less don't draw everything again.
fn sharp_px(shown: f32, scale: f32, lowest: u32, highest: u32) -> u32 {
    const STEP: f32 = 32.0;
    ((shown * scale / STEP).ceil().max(1.0) as u32 * STEP as u32).clamp(lowest, highest)
}

thread_local! {
    /// Waits for the window or the size slider to stop before the slide cards are drawn again.
    static THUMBS_SOON: slint::Timer = slint::Timer::default();
    /// Waits for the Edit canvas to stop changing size before its picture is drawn again.
    static ED_PIC_SOON: slint::Timer = slint::Timer::default();
    /// The width (px) the cards' pictures, and the Edit canvas's, were last drawn at.
    static THUMBS_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static ED_PIC_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}
const REDRAW_AFTER: Duration = Duration::from_millis(300);

/// The width the slide cards' pictures were last drawn at (480 before any): the live pane's Next picture
/// asks for the same size, so it comes from the same cache.
pub(super) fn cards_drawn_at() -> u32 {
    match THUMBS_AT.with(|c| c.get()) {
        0 => 480,
        w => w,
    }
}

/// The width the slide cards' pictures are drawn at: what they are shown at, in screen pixels
/// (before the grid is laid out: the size the slider says).
fn card_px(ws: &Workspace) -> u32 {
    let shown = if ws.get_card_w() > 40.0 { ws.get_card_w() } else { ws.get_thumb_width() };
    sharp_px(shown, ws.window().scale_factor(), 160, 1280)
}

fn load_thumbs(ui: &Arc<crate::ui::Ui>, ws: &Workspace, src: &str, n: usize) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let w = card_px(ws);
    THUMBS_AT.with(|c| c.set(w));
    // The pictures at other sizes aren't asked for any more.
    ui.native_thumbs_keep(src, w);
    // Only the newest load fills in pictures (an older one may still be running).
    let this_load = THUMB_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let (ui, src, weak) = (ui.clone(), src.to_string(), ws.as_weak());
    let started = Instant::now();
    // Several threads draw at once, each taking the next slide, so the cards still fill in from the top.
    let (next, done) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    for _ in 0..crate::ui::thumb_threads().min(n) {
        let (ui, src, weak, next, done) = (ui.clone(), src.clone(), weak.clone(), next.clone(), done.clone());
        std::thread::spawn(move || loop {
            let i = next.fetch_add(1, Ordering::SeqCst);
            if i >= n || THUMB_GEN.load(Ordering::SeqCst) != this_load {
                return;
            }
            let px = ui.native_thumb(&src, i, w).ok().and_then(|png| png_pixels(&png));
            let last = done.fetch_add(1, Ordering::SeqCst) + 1 == n;
            let (weak, src) = (weak.clone(), src.clone());
            let sent = slint::invoke_from_event_loop(move || {
                let Some(ws) = weak.upgrade() else { return };
                if ws.get_selected_src().as_str() != src || THUMB_GEN.load(Ordering::SeqCst) != this_load {
                    return;
                }
                let slides = ws.get_slides();
                if let Some(mut c) = slides.row_data(i) {
                    // A picture that can't be drawn leaves the card blank, not showing what it was before.
                    c.thumb = px.map(slint::Image::from_rgba8).unwrap_or_default();
                    slides.set_row_data(i, c);
                }
                // For measuring: OPENPRESENTER_TIMING=<file> appends how long the cards took (the
                // app has no console on Windows).
                if last && let Some(file) = std::env::var_os("OPENPRESENTER_TIMING") {
                    let line = format!("{n} cards at {w}px (shown {:.0}px): all filled {} ms after loading\n", ws.get_card_w() * ws.window().scale_factor(), started.elapsed().as_millis());
                    let _ = std::fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
                }
            });
            if sent.is_err() {
                return;
            }
        });
    }
}

/// Runs Church Show with the native workspace window.
pub fn run(app: App, queue: Queue) -> anyhow::Result<()> {
    let ui = app.ui.clone().ok_or_else(|| anyhow::anyhow!("no workspace"))?;
    let proxy = app.proxy.clone();
    // AI assistants (Claude, ChatGPT) on this computer; Settings decides what they may do.
    assistant::start(ui.clone(), proxy.clone());
    let ws_slot: Rc<RefCell<Option<slint::Weak<Workspace>>>> = Rc::new(RefCell::new(None));
    let state = Rc::new(RefCell::new(State::default()));
    let mail = Arc::new(Mailbox::default());
    let bridge = Bridge {
        app,
        queue,
        ws: ws_slot.clone(),
        state: state.clone(),
        mail: mail.clone(),
        last: LiveKey { src: "\u{0}".into(), ..Default::default() },
        action_seen: 0,
        live_checked: Instant::now(),
        dropped: Vec::new(),
        drop_at: None,
        #[cfg(windows)]
        win_menu: Default::default(),
        menu_now: None,
    };
    // Slint's winit backend, but without its own (empty) macOS menu bar: Church Show's menus stay.
    let builder = i_slint_backend_winit::Backend::builder().with_custom_application_handler(Box::new(bridge));
    // Settings → General → Hardware acceleration: the graphics card draws the window, unless
    // it's off or the last start with it didn't get as far as showing the window.
    let gpu = gpu::wanted();
    // Macs draw through Metal; Windows through OpenGL (NVIDIA, AMD and Intel drivers all have it).
    let gpu_renderer = if cfg!(target_os = "macos") { "femtovg-wgpu" } else { "femtovg" };
    let builder = builder.with_renderer_name(if gpu { gpu_renderer } else { "software" });
    #[cfg(target_os = "macos")]
    let builder = builder.with_default_menu_bar(false);
    // Windows: the logo in the taskbar too (the title bar's is the window's `icon`).
    #[cfg(windows)]
    let builder = builder.with_window_attributes_hook(|a| {
        use winit::platform::windows::WindowAttributesExtWindows;
        a.with_taskbar_icon(crate::web::app_icon())
    });
    slint::platform::set_platform(Box::new(builder.build()?)).map_err(|e| anyhow::anyhow!("{e}"))?;
    crate::terminate::attach();
    crate::open_files::attach();

    let ws = Workspace::new()?;
    // OPENPRESENTER_STALLS=1 (for measuring): logs each time the window stopped answering for over 50 ms.
    let _stalls = std::env::var_os("OPENPRESENTER_STALLS").map(|_| {
        let last = std::cell::Cell::new(std::time::Instant::now());
        let t = slint::Timer::default();
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(10), move || {
            let gap = last.replace(std::time::Instant::now()).elapsed();
            if gap > std::time::Duration::from_millis(50) {
                eprintln!("stall: {} ms", gap.as_millis());
            }
        });
        t
    });
    // Windows: a Menu button in the top bar instead of the menu bar.
    ws.set_app_menu_button(cfg!(windows));
    ws.global::<SettingsData>().set_mac(cfg!(target_os = "macos"));
    ws.global::<SettingsData>().set_show_in_files(crate::menu::FILE_BROWSER.into());
    {
        let proxy = proxy.clone();
        ws.on_app_menu(move |x, y| {
            APP_MENU_AT.with(|c| c.set((x, y)));
            let _ = proxy.send_event(Ev::Menu("show_app_menu".into()));
        });
    }
    *ws_slot.borrow_mut() = Some(ws.as_weak());
    fill_library(&ui, &ws, &state);

    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_pick(move |src, _kind| {
            let Some(ws) = weak.upgrade() else { return };
            let name = ws.get_entries().iter().find(|e| e.src == src).map(|e| e.name.to_string()).unwrap_or_default();
            load_slides(&ui, &ws, &state, &src, &name);
        });
    }
    {
        let (state, proxy, weak) = (state.clone(), proxy.clone(), ws.as_weak());
        ws.on_show_slide(move |i| {
            {
                let mut st = state.borrow_mut();
                st.slide_lead = None;
                keys::set_area(shortcuts::Area::Slides);
                st.last_slide = Some(i.max(0) as usize);
                st.slide_picks.clear();
                st.slide_anchor = Some(i.max(0) as usize);
            }
            if let Some(ws) = weak.upgrade() {
                menus::paint_picks(&ws, &state);
            }
            // Not presenting: outline the clicked slide now (a picture or video doesn't change which slide
            // is up). While presenting the slide goes live a moment later and mark_live outlines it then;
            // the quiet outline in between flashed on every slide change (most visible in a looping section).
            if let Some(ws) = weak.upgrade().filter(|ws| !ws.get_presenting()) {
                let slides = ws.get_slides();
                for r in 0..slides.row_count() {
                    if let Some(mut c) = slides.row_data(r) {
                        let cur = c.index == i && !c.live;
                        if c.cur != cur {
                            c.cur = cur;
                            slides.set_row_data(r, c);
                        }
                    }
                }
            }
            if let Some(src) = state.borrow().current.clone() {
                let _ = proxy.send_event(Ev::Open { src, slide: i as usize });
            }
        });
    }
    // A slide's transition: saved into the presentation, like the regular workspace does.
    // The default transition (Loop Options): this computer's, for every slide that doesn't pick its own.
    {
        const USUAL: [f32; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
        let show = |ws: &Workspace, st: &crate::settings::Settings| {
            ws.set_default_effect(st.transition_effect.index() as i32);
            ws.set_videos_wait(st.video_waits);
            ws.set_default_secs(USUAL.iter().position(|t| (*t - st.transition).abs() < 0.01).unwrap_or(1) as i32);
        };
        show(&ws, &ui.native_settings());
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        {
            let (ui, weak) = (ui.clone(), ws.as_weak());
            ws.on_set_videos_wait(move |on| {
                let Some(ws) = weak.upgrade() else { return };
                let mut st = ui.native_settings();
                st.video_waits = on;
                match ui.native_settings_save(st) {
                    Ok(_) => ws.set_videos_wait(on),
                    Err(e) => fail(&ws, e.to_string()),
                }
            });
        }
        ws.on_set_default_transition(move |effect, secs| {
            let Some(ws) = weak.upgrade() else { return };
            let mut st = ui.native_settings();
            st.transition_effect = churchshow::render::Transition::ALL.get(effect.max(0) as usize).map_or_else(Default::default, |(t, _, _)| *t);
            st.transition = USUAL.get(secs.max(0) as usize).copied().unwrap_or(0.5);
            match ui.native_settings_save(st) {
                Ok(_) => {
                    show(&ws, &ui.native_settings());
                    // The slides' menus name the new default.
                    let current = state.borrow().current.clone();
                    if let Some(src) = current {
                        let name = ws.get_title_text().to_string();
                        load_slides(&ui, &ws, &state, &src, &name);
                    }
                }
                Err(e) => fail(&ws, e.to_string()),
            }
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_set_transition(move |i, effect, secs| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(src) = state.borrow().current.clone() else { return };
            let Ok((_, _, slides)) = ui.native_deck(&src) else { return };
            // The presentation file the slide is in (its own list shows several).
            let Some((path, _)) = presentations::own_slides(&ui, &src, &[i as usize]) else { return };
            let file = format!("file:{path}");
            let Some(cue) = slides.get(i as usize).map(|s| s.uuid.clone()) else { return };
            // 0: back to the default; then the transitions in their menu order.
            let kind = (effect as usize).checked_sub(1).and_then(|i| churchshow::render::Transition::ALL.get(i)).map_or("", |(_, name, _)| *name);
            // -1: keep the slide's own time (an unusual one).
            let seconds = if secs < 0 { slides.get(i as usize).and_then(|s| s.transition).unwrap_or(0.5) } else { [0.25, 0.5, 0.75, 1.0, 1.5, 2.0].get(secs as usize).copied().unwrap_or(0.5) };
            // Other edits waiting in this presentation (e.g. recovered after a crash) aren't
            // saved along with the transition: they're reviewed in Edit first.
            let result = ui.native_edit_open_saved(&file).and_then(|_| ui.native_edit_change("transition", serde_json::json!({ "cue": cue, "element": 0, "text": kind, "seconds": seconds }))).and_then(|_| ui.native_edit_save());
            match result {
                Ok(()) => {
                    ui.invalidate(&file);
                    let name = ws.get_title_text().to_string();
                    load_slides(&ui, &ws, &state, &src, &name);
                }
                Err(e) => fail(&ws, e.to_string()),
            }
        });
    }
    let send = |ev: fn() -> Ev| {
        let proxy = proxy.clone();
        move || {
            let _ = proxy.send_event(ev());
        }
    };
    // Builds without an update server (tools/release-servers.sh) hide update checks. Sync shows once a
    // sync server is set (account::update).
    ws.global::<SettingsData>().set_sync_feature(ui.account.view().server.is_some());
    ws.global::<SettingsData>().set_updates_feature(crate::updates::available());
    live::wire(&ui, &ws, &state, &proxy);
    listen::wire(&ui, &ws, &proxy);
    // The service layout kept on this computer (sidebar lists, or grid groups), and a group's header opening or
    // closing it.
    {
        let on = !services::SIDEBAR_LISTS || ui.native_pref("service_layout").as_deref() != Some("sidebar");
        services::set_grid_groups(on);
        ws.set_item_groups(on);
        ws.set_layout_switch(services::SIDEBAR_LISTS);
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_item_toggle(move |card| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(src) = state.borrow().current.clone() else { return };
            let Ok((_, _, deck)) = ui.native_deck(&src) else { return };
            let Some(item) = deck.get(card.max(0) as usize).and_then(|s| s.service_item.clone()) else { return };
            let pos = item.position;
            if services::grid_groups() {
                // Grid groups: the header opens or closes the item.
                services::toggle_collapsed(&src, &item);
                let name = ws.get_title_text().to_string();
                load_slides(&ui, &ws, &state, &src, &name);
            } else {
                // Sidebar lists: the header picks the item's slides.
                let cards: Vec<usize> = deck.iter().enumerate().filter(|(_, s)| s.service_item.as_ref().is_some_and(|x| x.position == pos)).map(|(n, _)| n).collect();
                if let Some(first) = cards.first().copied() {
                    {
                        let mut st = state.borrow_mut();
                        st.slide_picks = cards.iter().copied().collect();
                        st.slide_lead = Some(first);
                        st.slide_anchor = Some(first);
                    }
                    menus::paint_picks(&ws, &state);
                }
            }
        });
    }
    {
        // A group's name: the first click does what a header click does; a second, slower click on the same name
        // (0.5 to 4 s later, as in Finder) types over it instead. A quick double-click stays two plain clicks.
        let last: Rc<Cell<Option<(i32, std::time::Instant)>>> = Rc::new(Cell::new(None));
        let (ui2, state2, weak2) = (ui.clone(), state.clone(), ws.as_weak());
        let (state, weak) = (state.clone(), ws.as_weak());
        ws.on_head_name_click(move |card| {
            let Some(ws) = weak.upgrade() else { return };
            let src = state.borrow().current.clone().unwrap_or_default();
            let renames = src.starts_with("op:") && !teams::row_access(&src).0;
            let slow = last.get().is_some_and(|(c, t)| c == card && (500..4000).contains(&t.elapsed().as_millis()));
            if renames && slow {
                last.set(None);
                ws.set_renaming_head(card);
                return;
            }
            last.set(Some((card, std::time::Instant::now())));
            ws.invoke_item_toggle(card);
        });
        ws.on_head_rename(move |card, typed| {
            let Some(ws) = weak2.upgrade() else { return };
            ws.set_renaming_head(-1);
            rename_group(&ui2, &ws, &state2, card, typed.trim());
        });
    }
    // Church Show closed unexpectedly last time: offer to open what was up, at its slide. Nothing goes on the screens
    // until the operator presents.
    if let Some(s) = crate::livesession::left_behind() {
        let weak = ws.as_weak();
        let state = state.clone();
        slint::Timer::single_shot(std::time::Duration::from_millis(1200), move || {
            let Some(ws) = weak.upgrade() else { return };
            let what = if s.title.trim().is_empty() { "what was open".to_string() } else { format!("“{}”", s.title) };
            let was = if s.presenting { " You were presenting then." } else { "" };
            let text = format!("Church Show closed unexpectedly {}.\nOpen the last saved copy of {what} at slide {} again? It opens here only; nothing goes on the screens until you press Present.{was}", crate::livesession::when(s.at), s.index + 1);
            crate::livesession::note("", "", 0, false);
            // Church Show saves every change as it's made, so "Open It" opens the last saved copy. Backups keeps the
            // copies from before each save.
            let backups: std::rc::Rc<dyn Fn(&Workspace)> = std::rc::Rc::new(|_: &Workspace| {
                let dir = churchshow::edit::default_backup_dir();
                let _ = std::fs::create_dir_all(&dir);
                churchshow::platform::open(&dir.to_string_lossy());
            });
            menus::ask_with(&ws, &text, "Open It", Some(("Show Backups", backups)), move |ws| {
                ws.invoke_pick(s.src.clone().into(), 1);
                let index = s.index;
                {
                    let mut st = state.borrow_mut();
                    st.last_slide = Some(index);
                    st.slide_lead = Some(index);
                    st.slide_anchor = Some(index);
                    st.slide_picks = std::iter::once(index).collect();
                }
                menus::paint_picks(ws, &state);
                ws.invoke_reveal_slide(index as i32);
            });
        });
    }
    // A safe start: asks before turning on what it left off (after the question above, if that comes up too).
    if crate::safestart::active() {
        let st = ui.native_settings();
        let screens = st.output_at_launch;
        let skipped = crate::safestart::skipped(screens, st.remote_at_launch, st.peers_on() || st.mobile_on());
        if let Some(text) = crate::safestart::question(&skipped) {
            let (weak, proxy) = (ws.as_weak(), proxy.clone());
            slint::Timer::single_shot(std::time::Duration::from_millis(1300), move || {
                let Some(ws) = weak.upgrade() else { return };
                menus::ask(&ws, &text, "Turn Them On", move |ws| {
                    let _ = proxy.send_event(Ev::SafeStartResume);
                    if screens && !ws.get_presenting() {
                        ws.invoke_present(true);
                    }
                });
            });
        }
    }
    screens::wire(&ui, &ws, &state, &proxy);
    updates::wire(&ui, &ws);
    account::wire(&ui, &ws);
    server::wire(&ui, &ws);
    teams::wire(&ui, &ws, &state, &proxy);
    vmixui::wire(&ws);
    {
        let proxy = proxy.clone();
        let weak = ws.as_weak();
        ws.on_open_menu(move |id| {
            let id = match weak.upgrade().filter(|_| id == "stage") {
                Some(ws) => {
                    let (at, size) = (ws.window().position(), ws.window().size());
                    format!("stage_button:{},{},{},{}", at.x, at.y, size.width, size.height)
                }
                None => id.to_string(),
            };
            let _ = proxy.send_event(Ev::Menu(id));
        });
    }
    // Project buttons work like the File menu.
    ws.on_new_project(send(|| Ev::Menu("new_project".into())));
    ws.on_open_project(send(|| Ev::Menu("open_project".into())));
    ws.on_save_project(send(|| Ev::Menu("save_project".into())));
    {
        let proxy = proxy.clone();
        ws.on_save_project_as(move || {
            let _ = proxy.send_event(Ev::Menu("save_project_as".into()));
        });
    }
    // Keys in Show always control Main (like the regular workspace).
    {
        let proxy = proxy.clone();
        ws.on_key_cmd(move |name| {
            let n = if name == "go" { Some(0) } else { None };
            if let Some(cmd) = crate::remote::parse_cmd_name(&name, n) {
                let _ = proxy.send_event(Ev::Cmd(cmd));
            }
        });
    }
    ready::wire(&ui, &ws, &state, &proxy);
    quick::wire(&ui, &ws, &state, &proxy);
    multiview::wire(&ui, &ws, &proxy);
    panels::wire(&ui, &ws, &state, &proxy);
    menus::wire(&ui, &ws, &state, &proxy);
    slide_import::wire(&ui, &ws, &state);
    places::wire(&ui);
    services::wire_loop(&ui, &ws, &state);
    trivia::wire(&ui, &ws, &state);
    menus::wire_template_menu(&ui, &ws);
    menus::wire_ctx_keys(&ws);
    menus::wire_picks(&ui, &ws, &state);
    scripture::wire(&ui, &ws, &state, &proxy);
    menus::wire_file_picks(&ws);
    keys::wire(&ui, &ws, &state, &proxy);
    settings::wire(&ui, &ws, &mail);
    // Slide size (remembered for this computer) and the grid's layout.
    if let Some(w) = ui.native_pref("slide_size").and_then(|v| v.parse::<f32>().ok()) {
        ws.set_thumb_width(w.clamp(150.0, 420.0));
    }
    {
        let weak = ws.as_weak();
        ws.on_grid_cols_changed(move |cols| {
            if let Some(ws) = weak.upgrade() {
                lay_out_blocks(&ws, cols);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_thumb_size_done(move || {
            let Some(ws) = weak.upgrade() else { return };
            ui.native_set_pref("slide_size", &ws.get_thumb_width().round().to_string());
        });
    }
    ws.set_slide_list_view(ui.native_pref("slide_view").as_deref() == Some("list"));
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_slide_view_changed(move || {
            let Some(ws) = weak.upgrade() else { return };
            ui.native_set_pref("slide_view", if ws.get_slide_list_view() { "list" } else { "tiles" });
        });
    }
    // The cards' width changed (the window or the size slider): once it stops, the pictures
    // are drawn again to fit. The ones showing stay until the sharper ones arrive.
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_card_w_changed(move || {
            let (ui, weak) = (ui.clone(), weak.clone());
            THUMBS_SOON.with(|t| {
                t.start(slint::TimerMode::SingleShot, REDRAW_AFTER, move || {
                    let Some(ws) = weak.upgrade() else { return };
                    let src = ws.get_selected_src().to_string();
                    let n = ws.get_slides().row_count();
                    if !src.is_empty() && n > 0 && card_px(&ws) != THUMBS_AT.with(|c| c.get()) {
                        load_thumbs(&ui, &ws, &src, n);
                    }
                });
            });
        });
    }
    // Likewise the Edit canvas.
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_ed_canvas_resized(move || {
            let (ui, weak) = (ui.clone(), weak.clone());
            ED_PIC_SOON.with(|t| {
                t.start(slint::TimerMode::SingleShot, REDRAW_AFTER, move || {
                    let Some(ws) = weak.upgrade() else { return };
                    let cue = ws.get_ed_cue().to_string();
                    if ws.get_editing() && !cue.is_empty() && ed_px(&ws) != ED_PIC_AT.with(|c| c.get()) {
                        ed_picture(&ui, &ws, &cue);
                    }
                });
            });
        });
    }
    // Panel sizes: this computer's, shared with the regular workspace.
    if let Some((l, r, b)) = ui.native_layout("show") {
        ws.set_layout_left(l as f32);
        ws.set_layout_right(r as f32);
        ws.set_layout_bottom(b as f32);
    }
    if let Some((l, r, _)) = ui.native_layout("edit") {
        ws.set_edit_left(l as f32);
        ws.set_edit_right(r as f32);
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_panels_changed(move |mode| {
            let Some(ws) = weak.upgrade() else { return };
            let (l, r, b) = if mode == "edit" {
                // Edit mode has no bottom panel: keep the Show one's.
                (ws.get_edit_eff_l(), ws.get_edit_eff_r(), ws.get_eff_b())
            } else {
                (ws.get_eff_l(), ws.get_eff_r(), ws.get_eff_b())
            };
            if let Err(e) = ui.native_set_layout(&mode, l.round() as f64, r.round() as f64, b.round() as f64) {
                fail(&ws, format!("Panel sizes weren’t saved: {e}"));
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_copy_text(move |t| {
            let Some(ws) = weak.upgrade() else { return };
            match scripture::copy_to_clipboard(&t) {
                Ok(()) => ws.set_status("Copied".into()),
                Err(e) => fail(&ws, format!("Couldn't copy: {e}")),
            }
        });
    }

    // The editor.
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_edit(move || {
            let Some(ws) = weak.upgrade() else { return };
            let Some(src) = state.borrow().current.clone() else { return };
            if teams::row_access(&src).0 { return };
            // A lane tab is open: Edit works on its picked tile.
            if src.starts_with("op:") && screens::open_lane().is_some() {
                return screens::edit_picked(&ui, &ws, &state);
            }
            if src.starts_with("op:") {
                // A playlist: its presentation behind the slide picked (like the regular workspace).
                // Presentations, songs, Bible passages and trivia open their editors (as Edit Slide in the
                // slide's menu does); a picture or video has nothing to edit.
                let i = slide_to_edit(&ui, &state);
                let what = ui.native_deck(&src).ok().and_then(|(_, _, slides)| {
                    slides.get(i).or_else(|| slides.first()).map(|slide| (slide.scene.is_some(), slide.source.starts_with("media:")))
                });
                // In one of this computer's services a picture or video is edited on its own copy too.
                let own_service = service_clips::edits_clips(src.trim_start_matches("op:"));
                match what {
                    Some((true, false)) => menus::edit_playlist_slide(&ui, &ws, &state, i),
                    Some((_, true)) if own_service => menus::edit_playlist_slide(&ui, &ws, &state, i),
                    Some((_, true)) => ws.set_status("Pictures and videos in a playlist can't be edited. Right-click the slide to use another one.".into()),
                    _ => ws.set_status("Click a slide first, then Edit.".into()),
                }
                return;
            }
            state.borrow_mut().cue.clear();
            // On the slide picked in the grid (like the regular workspace).
            let at = slide_to_edit(&ui, &state);
            open_editor(&ui, &ws, &state, &src, at, None);
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_recovery_open(move || {
            let Some(ws) = weak.upgrade() else { return };
            let src = ws.get_recovery_src();
            ws.invoke_pick(src.clone(), 1);
            open_editor(&ui, &ws, &state, &src, 0, None);
        });
    }
    ws.on_recovery_show_files(|| churchshow::platform::reveal(&crate::recovery::dir()));
    macro_rules! ed_cb {
        ($on:ident, |$ui:ident, $ws:ident, $st:ident $(, $arg:ident : $t:ty)*| $body:block) => {{
            let (ui2, state2, weak2) = (ui.clone(), state.clone(), ws.as_weak());
            ws.$on(move |$($arg: $t),*| {
                let Some($ws) = weak2.upgrade() else { return };
                let ($ui, $st) = (&ui2, &state2);
                // Typing that's waiting goes to its slide first.
                $ws.invoke_ed_flush();
                $body
            });
        }};
    }

    ed_cb!(on_ed_box_frame, |ui, ws, st, el: i32, x: f32, y: f32, w: f32, h: f32| {
        ed_change(ui, &ws, st, "frame", serde_json::json!({ "element": el, "frame": { "x": x.round(), "y": y.round(), "w": w.round().max(1.0), "h": h.round().max(1.0) } }));
    });
    // Typing: sent after a short pause (each change redraws the slide), or right away
    // before saving, picking another slide or box, or leaving Edit.
    let typing = Rc::new(slint::Timer::default());
    let pending: Rc<RefCell<Option<(i32, String)>>> = Rc::new(RefCell::new(None));
    // Speaker notes: sent after a short pause too (or before anything else).
    let notes_timer = Rc::new(slint::Timer::default());
    let notes: Rc<RefCell<Option<(String, String)>>> = Rc::new(RefCell::new(None));
    let flush: Rc<dyn Fn()> = {
        let (ui, state, weak, typing, pending) = (ui.clone(), state.clone(), ws.as_weak(), typing.clone(), pending.clone());
        let (notes_timer, notes) = (notes_timer.clone(), notes.clone());
        Rc::new(move || {
            notes_timer.stop();
            if let Some((cue, text)) = notes.borrow_mut().take()
                && let Some(ws) = weak.upgrade()
            {
                ed_change(&ui, &ws, &state, "notes", serde_json::json!({ "cue": cue, "text": text }));
            }
            typing.stop();
            let Some((element, text)) = pending.borrow_mut().take() else { return };
            let Some(ws) = weak.upgrade() else { return };
            if element >= 0 {
                ed_change(&ui, &ws, &state, "text", serde_json::json!({ "element": element, "text": text }));
            }
        })
    };
    {
        let (weak, typing, pending, flush) = (ws.as_weak(), typing.clone(), pending.clone(), flush.clone());
        ws.on_ed_text_edited(move |t| {
            let element = weak.upgrade().map(|ws| ws.get_ed_selected()).unwrap_or(-1);
            // Another box's typing goes first.
            if pending.borrow().as_ref().is_some_and(|(e, _)| *e != element) {
                flush();
            }
            *pending.borrow_mut() = Some((element, t.to_string()));
            let flush = flush.clone();
            typing.start(slint::TimerMode::SingleShot, Duration::from_millis(400), move || flush());
        });
    }
    {
        let flush = flush.clone();
        ws.on_ed_flush(move || flush());
    }
    {
        let (st2, notes, notes_timer, flush) = (state.clone(), notes.clone(), notes_timer.clone(), flush.clone());
        ws.on_ed_notes_edited(move |t| {
            let cue = st2.borrow().cue.clone();
            *notes.borrow_mut() = Some((cue, t.to_string()));
            let flush = flush.clone();
            notes_timer.start(slint::TimerMode::SingleShot, Duration::from_millis(400), move || flush());
        });
    }
    {
        let (ui2, st2, weak2, flush) = (ui.clone(), state.clone(), ws.as_weak(), flush.clone());
        ws.on_ed_pick_slide(move |cue| {
            flush();
            if let Some(ws) = weak2.upgrade() {
                {
                    let mut s = st2.borrow_mut();
                    s.ed_picks.clear();
                    s.ed_anchor = Some(cue.to_string());
                }
                ed_paint_picks(&ws, &st2);
                ed_show(&ui2, &ws, &st2, &cue);
            }
        });
    }
    {
        let (ui, st2, weak2, flush) = (ui.clone(), state.clone(), ws.as_weak(), flush.clone());
        ws.on_ed_select_box(move |el| {
            flush();
            if let Some(ws) = weak2.upgrade() {
                ed_select(&ui, &ws, &st2, el);
                // Delete and the arrow keys act on it.
                ws.invoke_take_keys();
            }
        });
    }
    ed_cb!(on_ed_set_size, |ui, ws, st, v: f32| { if (4.0..=1000.0).contains(&v) { ed_look(ui, &ws, st, |l| l["size"] = v.into()); } });
    ed_cb!(on_ed_set_color, |ui, ws, st, c: SharedString| {
        let c = c.trim().to_string();
        let c = if c.starts_with('#') { c } else { format!("#{c}") };
        if c.len() == 7 && c[1..].chars().all(|x| x.is_ascii_hexdigit()) { ed_look(ui, &ws, st, |l| l["color"] = c.into()); }
        else { ws.set_status("Colors look like #ffcc00.".into()); }
    });
    ed_cb!(on_ed_toggle_bold, |ui, ws, st| { ed_look(ui, &ws, st, |l| l["bold"] = (!l["bold"].as_bool().unwrap_or(false)).into()); });
    ed_cb!(on_ed_toggle_italic, |ui, ws, st| { ed_look(ui, &ws, st, |l| l["italic"] = (!l["italic"].as_bool().unwrap_or(false)).into()); });
    ed_cb!(on_ed_set_align, |ui, ws, st, a: SharedString| { ed_look(ui, &ws, st, |l| l["align"] = a.as_str().into()); });
    ed_cb!(on_ed_add_text, |ui, ws, st| {
        if let Some(v) = ed_change(ui, &ws, st, "addtext", serde_json::json!({})) { ed_select(ui, &ws, st, v["element"].as_i64().unwrap_or(-1) as i32); }
    });
    ed_cb!(on_ed_remove_box, |ui, ws, st| { let _ = (ui, st); ws.invoke_ed_action("removebox".into(), SharedString::default()); });
    ed_cb!(on_ed_new_slide, |ui, ws, st| {
        if let Some(c) = ed_change(ui, &ws, st, "newslide", serde_json::json!({})).and_then(|v| v["cue"].as_str().map(str::to_string)) { ed_show(ui, &ws, st, &c); }
    });
    ed_cb!(on_ed_duplicate_slide, |ui, ws, st| { ed_duplicate(ui, &ws, st); });
    ed_cb!(on_ed_delete_slide, |ui, ws, st| { ed_delete(ui, &ws, st); });
    ed_cb!(on_ed_pick_slides, |ui, ws, st, cue: SharedString, toggle: bool, range: bool| {
        let _ = ui;
        let cues: Vec<String> = ws.get_ed_slides().iter().map(|s| s.cue.to_string()).collect();
        {
            let mut s = st.borrow_mut();
            let cur = s.cue.clone();
            let mut set: Vec<usize> = s.ed_picks.iter().filter_map(|c| cues.iter().position(|x| x == c)).collect();
            // The slide shown counts as picked when ⌘ starts a pick.
            if set.is_empty() && let Some(k) = cues.iter().position(|x| *x == cur) {
                set.push(k);
                s.ed_anchor.get_or_insert(cur);
            }
            let mut anchor = s.ed_anchor.as_ref().and_then(|a| cues.iter().position(|x| x == a));
            let all: Vec<usize> = (0..cues.len()).collect();
            if let Some(i) = cues.iter().position(|x| *x == cue.as_str()) {
                menus::pick(&mut set, &mut anchor, &all, i, toggle, range);
            }
            s.ed_picks = set.into_iter().filter_map(|k| cues.get(k).cloned()).collect();
            s.ed_anchor = anchor.and_then(|k| cues.get(k).cloned());
        }
        ed_paint_picks(&ws, st);
    });
    {
        let (ui2, st2, weak2) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_ed_typing_changed(move |_| {
            if let Some(ws) = weak2.upgrade() {
                let cue = st2.borrow().cue.clone();
                ed_picture(&ui2, &ws, &cue);
            }
        });
    }
    ed_cb!(on_ed_picked_color, |ui, ws, st, target: SharedString, h: f32, s: f32, v: f32| {
        let c = hsv_hex(h, s, v);
        match target.as_str() {
            "color" => ws.invoke_ed_set_color(c.into()),
            _ => { let _ = (ui, st); ws.invoke_ed_action(target, c.into()); }
        }
    });
    // The editor's Earlier Versions button (where Revert was).
    ed_cb!(on_ed_revert_ask, |ui, ws, st| {
        let src = st.borrow().edit.as_ref().and_then(|d| d["src"].as_str().map(str::to_string));
        if let Some(src) = src {
            ws.invoke_ed_flush();
            if ws.get_ed_dirty() {
                if let Err(e) = ui.native_edit_save_quietly() {
                    return fail(&ws, format!("Your change couldn't be saved: {e}"));
                }
                ws.set_ed_dirty(false);
            }
            menus::versions_menu(ui, &ws, st, &src, 640.0, 60.0);
        }
    });
    ed_cb!(on_ed_box_menu, |ui, ws, st, el: i32, x: f32, y: f32| {
        let _ = (ui, st);
        ed_box_menu(&ws, el, x, y);
    });
    ed_cb!(on_ed_slide_menu, |ui, ws, st, cue: SharedString, x: f32, y: f32| {
        // A slide that isn't among those picked: just it (shown).
        let keep = { let s = st.borrow(); s.ed_picks.len() > 1 && s.ed_picks.iter().any(|c| c == cue.as_str()) };
        if !keep {
            st.borrow_mut().ed_picks.clear();
            ed_paint_picks(&ws, st);
            ed_show(ui, &ws, st, &cue);
        }
        let n = ed_cues(st).len();
        let w = if n > 1 { format!("{n} Slides") } else { "Slide".into() };
        menus::open_menu(&ws, x, y, vec![
            menus::item(&format!("Duplicate {w}"), |ws: &Workspace| ws.invoke_ed_duplicate_slide()),
            menus::item(&format!("Delete {w}"), |ws: &Workspace| ws.invoke_ed_delete_slide()),
        ]);
    });
    ed_cb!(on_ed_save, |ui, ws, st| {
        let _ = st;
        ws.invoke_ed_flush();
        match ui.native_edit_save() { Ok(()) => { ws.set_ed_dirty(false); ws.set_status("Saved".into()); } Err(e) => fail(&ws, format!("Not saved: {e}")) }
    });
    ed_cb!(on_ed_set_look, |ui, ws, st, what: SharedString, v: SharedString| {
        match what.as_str() {
            "font" => ed_look(ui, &ws, st, |l| l["font"] = v.as_str().into()),
            "valign" => ed_look(ui, &ws, st, |l| l["valign"] = v.as_str().into()),
            "autosize" => ed_look(ui, &ws, st, |l| l["autosize"] = (v == "1").into()),
            _ => {}
        }
    });
    ed_cb!(on_ed_action, |ui, ws, st, what: SharedString, v: SharedString| {
        let el = ws.get_ed_selected();
        let frame = ws.get_ed_boxes().iter().find(|b| b.element == el).map(|b| (b.x, b.y, b.w, b.h));
        let (sw, sh) = (ws.get_ed_slide_w(), ws.get_ed_slide_h());
        let color = |v: &str| {
            let c = v.trim();
            let c = if c.starts_with('#') { c.to_string() } else { format!("#{c}") };
            (c.len() == 7 && c[1..].chars().all(|x| x.is_ascii_hexdigit())).then_some(c)
        };
        match what.as_str() {
            "fill" | "background" => {
                // "on": the remembered color (Fill) or black (the slide), like the regular workspace.
                let v: SharedString = if v == "on" {
                    if what == "fill" {
                        let key = { let s = st.borrow(); fill_key(s.edit.as_ref(), &s.cue, el) };
                        FILL_COLORS.with(|m| m.borrow().get(&key).cloned()).unwrap_or_else(|| "#202c3c".into()).into()
                    } else {
                        "#000000".into()
                    }
                } else {
                    v.clone()
                };
                if what == "fill" && !v.is_empty() && let Some(c) = color(&v) {
                    let key = { let s = st.borrow(); fill_key(s.edit.as_ref(), &s.cue, el) };
                    FILL_COLORS.with(|m| m.borrow_mut().insert(key, c));
                }
                if v.is_empty() {
                    ed_change(ui, &ws, st, &what, serde_json::json!({}));
                } else if let Some(c) = color(&v) {
                    ed_change(ui, &ws, st, &what, serde_json::json!({ "color": c }));
                } else {
                    ws.set_status("Colors look like #ffcc00.".into());
                }
            }
            "role" | "rename" | "notes" => {
                ed_change(ui, &ws, st, &what, serde_json::json!({ "text": v.as_str() }));
            }
            "order" => {
                if let Some(r) = ed_change(ui, &ws, st, "order", serde_json::json!({ "text": v.as_str() })) {
                    ed_select(ui, &ws, st, r["element"].as_i64().unwrap_or(el as i64) as i32);
                }
            }
            "move" => {
                ed_change(ui, &ws, st, "move", serde_json::json!({ "delta": v.parse::<i64>().unwrap_or(0) }));
            }
            "apply_all" => {
                let n = ws.get_ed_slides().row_count().saturating_sub(1);
                if n == 0 { return; }
                let q = format!("Apply this slide's look to all {n} other slide{}?\n\nBackground, text box position and size, font, size, color and alignment are copied. Each slide keeps its own words and pictures. You can Revert before saving.", if n == 1 { "" } else { "s" });
                let (ui, st) = (ui.clone(), st.clone());
                menus::ask(&ws, &q, "OK", move |ws| {
                    if let Some(r) = ed_change(&ui, ws, &st, "apply_all", serde_json::json!({})) {
                        let c = r["changed"].as_u64().unwrap_or(0);
                        ws.set_status(format!("Updated {c} slide{}", if c == 1 { "" } else { "s" }).into());
                    }
                });
            }
            "rename-ask" => {
                let name = ws.get_ed_doc_name().to_string();
                let (ui, st, old) = (ui.clone(), st.clone(), name.clone());
                menus::prompt(&ws, "Rename presentation:", &old, move |ws, n| {
                    let n = n.trim().to_string();
                    if n.is_empty() || n == name { return; }
                    if ed_change(&ui, ws, &st, "rename", serde_json::json!({ "text": n })).is_some() {
                        ws.set_status("Renamed in project".into());
                    }
                });
            }
            "applytheme" => {
                ws.invoke_ed_flush();
                let doc = st.borrow().edit.clone().unwrap_or_default();
                let (path, src, name) = (doc["path"].as_str().unwrap_or("").to_string(), doc["src"].as_str().unwrap_or("").to_string(), doc["name"].as_str().unwrap_or("").to_string());
                if !path.to_lowercase().ends_with(".bcog") { return fail(&ws, "Import it into Church Show first."); }
                let (ui, st) = (ui.clone(), st.clone());
                menus::pick_template(&ui.clone(), &ws, &format!("Apply a template to “{name}”"), "Every slide takes the template's look — background, text position, font, size and color. The words stay the same. A backup of the current version is kept.", "Apply", &[], move |ws, theme| {
                    if theme.is_empty() { return; }
                    // Unsaved edits go into the file first.
                    if ws.get_ed_dirty() && let Err(e) = ui.native_edit_save() { return fail(ws, format!("Not saved: {e}")); }
                    match ui.native_template_apply(&path, &theme) {
                        Ok(n) => {
                            ui.invalidate(&src);
                            let cue = st.borrow().cue.clone();
                            open_editor(&ui, ws, &st, &src, 0, Some(cue));
                            ws.set_status(format!("Template applied to {n} slide{}", if n == 1 { "" } else { "s" }).into());
                        }
                        Err(e) => fail(ws, e.to_string()),
                    }
                });
            }
            "savetheme" => {
                let doc = st.borrow().edit.clone().unwrap_or_default();
                let (src, cue) = (doc["src"].as_str().unwrap_or("").to_string(), st.borrow().cue.clone());
                let suggested = doc["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("My Template").to_string();
                let ui = ui.clone();
                menus::prompt(&ws, "Name for this template:", &suggested, move |ws, name| {
                    let name = name.trim().to_string();
                    if name.is_empty() { return; }
                    match ui.native_template_save(&src, &cue, &name) {
                        Ok(p) => ws.set_status(format!("Saved template “{}”. Use it with Apply Template…, New presentation, Scripture, or a screen's Template", p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(name)).into()),
                        Err(e) => fail(ws, e.to_string()),
                    }
                });
            }
            "fillscreen" => {
                // Text tab: fills the screen and, unless it already is, auto-sizes in the middle.
                ws.invoke_ed_action("place".into(), "full".into());
                if !ws.get_ed_autosize() {
                    ed_look(ui, &ws, st, |l| { l["autosize"] = true.into(); l["valign"] = "middle".into(); });
                }
            }
            "x" | "y" | "w" | "h" | "place" | "nudge" => {
                let Some((mut x, mut y, mut w, mut h)) = frame else { return };
                let n = v.trim().parse::<f32>().ok();
                match (what.as_str(), v.as_str()) {
                    ("x", _) => x = n.unwrap_or(x),
                    ("y", _) => y = n.unwrap_or(y),
                    ("w", _) => w = n.unwrap_or(w).max(1.0),
                    ("h", _) => h = n.unwrap_or(h).max(1.0),
                    ("nudge", d) => {
                        // Arrow keys: by 1 (Shift: 10).
                        let mut it = d.split(',').filter_map(|n| n.trim().parse::<f32>().ok());
                        x += it.next().unwrap_or(0.0);
                        y += it.next().unwrap_or(0.0);
                    }
                    // Like the regular workspace: a margin of 5% of the shorter side.
                    (_, "full") => { let m = (sw.min(sh) * 0.05).round(); (x, y, w, h) = (m, m, sw - 2.0 * m, sh - 2.0 * m) }
                    (_, "center") => (x, y) = (((sw - w) / 2.0).round(), ((sh - h) / 2.0).round()),
                    (_, "lower") => { let m = (sw.min(sh) * 0.05).round(); (x, y, w, h) = (m, (sh * 0.68).round(), sw - 2.0 * m, (sh * 0.28).round()) }
                    (_, "upper") => { let m = (sw.min(sh) * 0.05).round(); (x, y, w, h) = (m, m, sw - 2.0 * m, (sh / 2.0 - m).round()) }
                    _ => return,
                }
                ed_change(ui, &ws, st, "frame", serde_json::json!({ "element": el, "frame": { "x": x.round(), "y": y.round(), "w": w.round(), "h": h.round() } }));
            }
            "copy" | "cut" => {
                if el < 0 { return; }
                let cue = st.borrow().cue.clone();
                match ui.native_edit_box(&cue, el as usize) {
                    Ok(clip) => {
                        ED_CLIP.with(|c| *c.borrow_mut() = Some(clip));
                        if what == "cut" && ed_change(ui, &ws, st, "removebox", serde_json::json!({ "cue": cue, "element": el })).is_some() {
                            ed_select(ui, &ws, st, -1);
                        }
                        ws.set_status(if what == "cut" { "Cut" } else { "Copied" }.into());
                    }
                    Err(e) => fail(&ws, e.to_string()),
                }
            }
            "paste" => {
                let Some((b, size)) = ED_CLIP.with(|c| c.borrow().clone()) else { return fail(&ws, "Copy a picture or text box first.") };
                if let Some(r) = ed_change(ui, &ws, st, "pastebox", serde_json::json!({ "obj": b, "from": size })) {
                    ws.set_ed_itab(0);
                    ed_select(ui, &ws, st, r["element"].as_i64().unwrap_or(-1) as i32);
                }
            }
            "duplicatebox" => {
                if el < 0 { return; }
                if let Some(r) = ed_change(ui, &ws, st, "duplicatebox", serde_json::json!({})) {
                    ed_select(ui, &ws, st, r["element"].as_i64().unwrap_or(-1) as i32);
                }
            }
            "deletebox" | "removebox" => {
                // Asks first (Delete… from the menu, Remove… from the inspector).
                if el < 0 { return; }
                let picture = ws.get_ed_boxes().iter().find(|b| b.element == el).is_some_and(|b| b.picture);
                let (verb, ok) = if what == "deletebox" { ("Delete", "Delete") } else { ("Remove", "Remove") };
                let q = format!("{verb} this {} from the slide?", if picture { "picture" } else { "text box" });
                let (ui, st) = (ui.clone(), st.clone());
                menus::ask(&ws, &q, ok, move |ws| {
                    if ed_change(&ui, ws, &st, "removebox", serde_json::json!({ "element": el })).is_some() {
                        ed_select(&ui, ws, &st, -1);
                    }
                });
            }
            "replacepicture" | "addpicture" => {
                // The file dialog waits (on a worker); the picture goes where it was asked for,
                // even if another slide or box was picked meanwhile.
                let (src, cue) = { let s = st.borrow(); (s.edit.as_ref().and_then(|d| d["src"].as_str()).unwrap_or("").to_string(), s.cue.clone()) };
                let weak = ws.as_weak();
                let then = if what == "addpicture" { "addpicture-path" } else { "replacepicture-path" };
                std::thread::spawn(move || {
                    let Some(path) = churchshow::platform::choose_files("Choose a picture", false).into_iter().next() else { return };
                    let target = serde_json::json!({ "src": src, "cue": cue, "element": el, "path": path.display().to_string() }).to_string();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ws) = weak.upgrade() {
                            ws.invoke_ed_action(then.into(), target.into());
                        }
                    });
                });
            }
            "replacepicture-path" | "addpicture-path" => {
                let t: serde_json::Value = serde_json::from_str(&v).unwrap_or_default();
                let same = st.borrow().edit.as_ref().and_then(|d| d["src"].as_str()) == t["src"].as_str();
                if !same { return fail(&ws, "That presentation isn't open for editing any more."); }
                let (cue, element, path) = (t["cue"].clone(), t["element"].as_i64().unwrap_or(0).max(0), t["path"].as_str().unwrap_or("").to_string());
                if what == "replacepicture-path" {
                    ed_change(ui, &ws, st, "picture", serde_json::json!({ "cue": cue, "element": element, "text": path }));
                } else if let Some(r) = ed_change(ui, &ws, st, "addpicture", serde_json::json!({ "cue": cue, "text": path }))
                    && st.borrow().cue.as_str() == cue.as_str().unwrap_or("")
                {
                    ws.set_ed_itab(0);
                    ed_select(ui, &ws, st, r["element"].as_i64().unwrap_or(-1) as i32);
                }
            }
            "addsource" => {
                // Verses or a song into the presentation being edited, after the slide shown.
                let t: serde_json::Value = serde_json::from_str(&v).unwrap_or_default();
                let label = t["name"].as_str().unwrap_or("").to_string();
                if let Some(r) = ed_change(ui, &ws, st, "addsource", serde_json::json!({ "text": t["src"].as_str().unwrap_or("") })) {
                    if let Some(c) = r["cue"].as_str() {
                        ed_show(ui, &ws, st, c);
                    }
                    let n = r["added"].as_u64().unwrap_or(0);
                    ws.set_status(format!("Added {label} after this slide ({n} slide{})", if n == 1 { "" } else { "s" }).into());
                }
            }
            "undo" | "redo" => {
                ws.invoke_ed_flush();
                let redo = what == "redo";
                match ui.native_edit_step(redo) {
                    Ok(Some((doc, cue))) => {
                        if ed_slide(&doc, &cue).is_some() {
                            st.borrow_mut().cue = cue;
                        }
                        ed_select(ui, &ws, st, -1);
                        ed_apply(ui, &ws, st, doc);
                        save_soon(ui, &ws);
                        ws.set_status(if redo { "Done again" } else { "Undone" }.into());
                    }
                    Ok(None) => ws.set_status(if redo { "Nothing to redo" } else { "Nothing to undo" }.into()),
                    Err(e) => fail(&ws, e.to_string()),
                }
            }
            "picscale" => {
                ed_change(ui, &ws, st, "picscale", serde_json::json!({ "text": v.as_str() }));
            }
            _ => {}
        }
    });
    ed_cb!(on_ed_revert, |ui, ws, st| {
        match ui.native_edit_revert() {
            Ok(doc) => {
                ed_apply(ui, &ws, st, doc);
                ws.set_status("Back to the last saved version".into());
            }
            Err(e) => fail(&ws, e.to_string()),
        }
    });
    ed_cb!(on_ed_done, |ui, ws, st| {
        ws.invoke_ed_flush();
        SAVE_SOON.with(|t| t.stop());
        if let Err(e) = ui.native_edit_save() { fail(&ws, format!("Your change couldn't be saved: {e}. It's kept, and you can quit; Church Show offers it back when it opens.")); return; }
        // Saved: the next Edit reads the file fresh (it may change meanwhile, from an earlier
        // version or another computer).
        ui.native_edit_close();
        ws.set_editing(false);
        if let Some(edited) = st.borrow_mut().edit_src.take() {
            ui.invalidate(&edited);
        }
        let src = st.borrow().current.clone();
        if let Some(src) = src {
            let name = ws.get_entries().iter().find(|e| e.src.as_str() == src).map(|e| e.name.to_string()).unwrap_or_default();
            load_slides(ui, &ws, st, &src, &name);
        }
    });

    // The save question when quitting.
    {
        let (ui, proxy, mail, weak) = (ui.clone(), proxy.clone(), mail.clone(), ws.as_weak());
        ws.on_quit_save(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_quit_asking(false);
                ws.set_status("Saving…".into());
            }
            let (ui, proxy, mail) = (ui.clone(), proxy.clone(), mail.clone());
            std::thread::spawn(move || match ui.native_save_project(false) {
                Ok(v) if v["cancelled"].as_bool() != Some(true) => {
                    let _ = proxy.send_event(Ev::QuitDecision(true));
                }
                // Not saved (cancelled or failed): stay open.
                Ok(_) => {
                    let _ = proxy.send_event(Ev::QuitDecision(false));
                    mail.say("Save cancelled — still open");
                }
                Err(e) => {
                    let _ = proxy.send_event(Ev::QuitDecision(false));
                    mail.say(format!("Project not saved: {e}"));
                }
            });
        });
    }
    {
        let (proxy, weak) = (proxy.clone(), ws.as_weak());
        ws.on_quit_discard(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_quit_asking(false);
            }
            let _ = proxy.send_event(Ev::QuitDecision(true));
        });
    }
    {
        let (proxy, weak) = (proxy.clone(), ws.as_weak());
        ws.on_quit_cancel(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_quit_asking(false);
            }
            let _ = proxy.send_event(Ev::QuitDecision(false));
        });
    }

    // The live picture, only when it changed: about 15 times a second, and 60 while it is changing (a fade or
    // a video) so changes look smooth, back to 15 a second after it settles.
    const IDLE: Duration = Duration::from_millis(66);
    const CHANGING: Duration = Duration::from_millis(16);
    let timer = Rc::new(slint::Timer::default());
    {
        let me = Rc::downgrade(&timer);
        let mut fast_until = Instant::now();
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        let mut seen = (String::new(), 0u64);
        let mut seen_size = (0i32, 0i32);
        let mut thumbs_at = Instant::now();
        let mut mv_at = Instant::now();
        let shrinking = Arc::new(std::sync::atomic::AtomicBool::new(false));
        timer.start(slint::TimerMode::Repeated, IDLE, move || {
            multiview::tick(&ui, &mut mv_at);
            // The screen menu open: a small picture of each screen, twice a second.
            if let Some(ws) = weak.upgrade().filter(|ws| ws.get_pv_open()) {
                if thumbs_at.elapsed() >= Duration::from_millis(500) || ws.get_pv_thumbs().row_count() == 0 {
                    thumbs_at = Instant::now();
                    let drawn = Instant::now();
                    let thumbs: Vec<slint::Image> = ws.get_pv_choices().iter().map(|c| {
                        let img = screen_picture(&ui, &c.id).1;
                        img.map(|img| slint::Image::from_rgba8_premultiplied(live_pixels(&img, (160.0, 90.0)))).unwrap_or_default()
                    }).collect();
                    ws.set_pv_thumbs(ModelRc::new(VecModel::from(thumbs)));
                    crate::ui::took("screen menu pictures", drawn);
                }
            } else if let Some(ws) = weak.upgrade().filter(|ws| ws.get_pv_thumbs().row_count() > 0) {
                ws.set_pv_thumbs(ModelRc::default());
            }
            // Main, or the screen picked in the live pane.
            let pv = live::pv(&state);
            // The main screen playing its own lane shows that lane's picture (kept under its id), else Main's.
            let (v, img) = screen_picture(&ui, &pv);
            // A new picture, or the pane changed size (it's made at the size shown, in pixels: a screen with a
            // different scale counts as a new size). A hidden or collapsed pane gets nothing.
            let size = weak.upgrade().map(|ws| {
                let k = ws.window().scale_factor();
                ((ws.get_live_picture_w() * k) as i32, (ws.get_live_picture_h() * k) as i32)
            }).unwrap_or_default();
            if size.0 <= 0 || size.1 <= 0 || ((pv.as_str(), v) == (seen.0.as_str(), seen.1) && size == seen_size) {
                if let Some(t) = me.upgrade().filter(|t| t.interval() != IDLE && Instant::now() > fast_until) {
                    t.set_interval(IDLE);
                }
                return;
            }
            fast_until = Instant::now() + Duration::from_millis(1500);
            if let Some(t) = me.upgrade().filter(|t| t.interval() != CHANGING) {
                t.set_interval(CHANGING);
            }
            if img.is_none() && pv != "main" {
                // Nothing rendered there yet: a black picture.
                seen_size = size;
                seen = (pv, v);
                if let Some(ws) = weak.upgrade() {
                    ws.set_live_picture(slint::Image::default());
                }
                return;
            }
            if let (Some(_), Some(img)) = (weak.upgrade(), img) {
                // One picture at a time is made, on a worker (scrolling doesn't wait for it); a newer
                // one is picked up on a later tick.
                if shrinking.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    return;
                }
                seen = (pv, v);
                seen_size = size;
                // Made at the size it's shown, in pixels, so the window doesn't scale it again.
                let size = (size.0 as f32, size.1 as f32);
                let (weak, shrinking) = (weak.clone(), shrinking.clone());
                std::thread::spawn(move || {
                    let px = live_pixels(&img, size);
                    let _ = slint::invoke_from_event_loop(move || {
                        shrinking.store(false, std::sync::atomic::Ordering::Release);
                        if let Some(ws) = weak.upgrade() {
                            ws.set_live_picture(slint::Image::from_rgba8_premultiplied(px));
                        }
                    });
                });
            } else {
                seen = (pv, v);
                seen_size = size;
            }
        });
    }

    // Testing: OPENPRESENTER_NATIVE_SNAPSHOT=file.png saves a picture of this
    // window every 2 seconds (to check it without looking at the whole screen).
    let snap_timer = slint::Timer::default();
    if let Some(path) = std::env::var_os("OPENPRESENTER_NATIVE_SNAPSHOT") {
        let weak = ws.as_weak();
        snap_timer.start(slint::TimerMode::Repeated, Duration::from_secs(2), move || {
            let Some(ws) = weak.upgrade() else { return };
            if let Ok(px) = ws.window().take_snapshot() {
                let _ = image::RgbaImage::from_raw(px.width(), px.height(), px.as_bytes().to_vec()).map(|img| img.save(&path));
            }
        });
    }

    // Testing: OPENPRESENTER_NATIVE_STEPS="pick:<src>;slide:<n>;menu:<id>;press:<button>"
    // runs one step every 2 seconds (pressing the window's own buttons and menus).
    let steps_timer = slint::Timer::default();
    if let Ok(steps) = std::env::var("OPENPRESENTER_NATIVE_STEPS") {
        let mut steps: VecDeque<String> = steps.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        let (weak, proxy, ui) = (ws.as_weak(), proxy.clone(), ui.clone());
        steps_timer.start(slint::TimerMode::Repeated, Duration::from_secs(2), move || {
            let (Some(ws), Some(step)) = (weak.upgrade(), steps.pop_front()) else { return };
            eprintln!("native test step: {step}");
            teststeps::run(&ui, &ws, &proxy, &step);
        });
    }

    if let Err(e) = ws.show() {
        // The graphics card couldn't draw it: next time the processor does.
        if gpu {
            gpu::failed();
        }
        return Err(e.into());
    }
    winplace::settle(&ui, &ws);
    // Each finished frame: the graphics card has really drawn once the first one is up (the window and
    // its drawing surface are made inside the event loop), and a wheel glide moves on to its next slice.
    let _ = ws.window().set_rendering_notifier(move |state, _| {
        if matches!(state, slint::RenderingState::AfterRendering) {
            gpu::started(gpu);
            wheel::drawn();
        }
    });
    let ran = slint::run_event_loop();
    // Before the app ends: Windows would take the graphics library away first, and closing the window after that crashes.
    multiview::drop_window();
    if gpu && ran.is_err() {
        gpu::failed();
    }
    ran?;
    Ok(())
}

/// Presses ⌘ (Ctrl on Windows) + `key` in the window, as if typed.
fn send_shortcut(ws: &Workspace, key: &str, shift: bool) {
    use slint::platform::{Key, WindowEvent};
    let w = ws.window();
    let cmd: SharedString = Key::Control.into();
    let sh: SharedString = Key::Shift.into();
    let k: SharedString = key.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: cmd.clone() });
    if shift {
        w.dispatch_event(WindowEvent::KeyPressed { text: sh.clone() });
    }
    w.dispatch_event(WindowEvent::KeyPressed { text: k.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text: k });
    if shift {
        w.dispatch_event(WindowEvent::KeyReleased { text: sh });
    }
    w.dispatch_event(WindowEvent::KeyReleased { text: cmd });
}


#[cfg(test)]
mod tests {
    use super::sharp_px;

    #[test]
    fn pictures_are_made_at_the_shown_size_in_screen_pixels_rounded_up_to_a_step() {
        // A card 310 px wide at 125% scaling is 387.5 screen pixels: 416 (13 steps of 32).
        assert_eq!(sharp_px(310.0, 1.25, 160, 1280), 416);
        // Exactly on a step stays there; a pixel more goes up one.
        assert_eq!(sharp_px(320.0, 1.0, 160, 1280), 320);
        assert_eq!(sharp_px(321.0, 1.0, 160, 1280), 352);
    }

    #[test]
    fn a_few_pixels_of_resizing_dont_change_the_size_drawn() {
        assert_eq!(sharp_px(301.0, 1.25, 160, 1280), sharp_px(305.0, 1.25, 160, 1280));
        // ...but a real change does.
        assert_ne!(sharp_px(300.0, 1.25, 160, 1280), sharp_px(340.0, 1.25, 160, 1280));
    }

    #[test]
    fn the_size_drawn_stays_between_the_limits() {
        assert_eq!(sharp_px(10.0, 1.0, 160, 1280), 160);
        assert_eq!(sharp_px(3000.0, 2.0, 160, 1280), 1280);
    }
}
