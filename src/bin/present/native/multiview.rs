//! Multiview (docs/multiview.md): every screen at once, with its live picture, lane, what's on it and its status.
//! It has a window of its own, so it can sit on another display while the workspace stays usable.
//! It only reads, except Show Main and Clear, which do what the screen menu's buttons do.

use super::menus::Ui;
use crate::proxy::Proxy;
use super::{MultiviewWindow, MvTile, Workspace};
use crate::readiness::{ScreenGap, screen_gap};
use crate::settings::{STAGE_PREVIEW, Settings};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// The order you dragged the tiles into, on this computer.
const ORDER_PREF: &str = "multiview_order";
const SIZE_PREF: &str = "multiview_size";
/// Where the window was when it was last closed.
const PLACE_PREF: &str = "multiview_window";

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Tile {
    pub id: String,
    pub name: String,
    pub color: String,
    /// "Shows Main", the lane's name, or "Own slides".
    pub lane: String,
    /// The item and slide on it now.
    pub what: String,
    pub status: &'static str,
    /// 0 live, 1 not presenting, 2 a problem.
    pub level: i32,
    /// Show Main and Clear (not for Stage, or a main screen in no lane).
    pub buttons: bool,
    pub details: String,
}

/// "Amazing Grace · Slide 2 of 6", "Black", "Nothing showing", from a screen's live state.
fn showing(t: &serde_json::Value) -> String {
    if t["black"].as_bool() == Some(true) {
        return "Black".into();
    }
    if let Some(name) = super::live::only_media(t) {
        return name;
    }
    match t["at"].as_u64().filter(|_| t["count"].as_u64().unwrap_or(0) > 0 && t["at_cleared"].as_bool() != Some(true)) {
        Some(n) => {
            let title = super::live::item_title(t);
            let slide = format!("Slide {} of {}", n + 1, t["count"].as_u64().unwrap_or(0));
            if title.is_empty() { slide } else { format!("{title} · {slide}") }
        }
        None => "Nothing showing".into(),
    }
}

fn display_name(n: Option<usize>, screens: &[String], automatic: &str) -> String {
    match n {
        Some(n) => screens.get(n).cloned().unwrap_or_else(|| format!("Display {} (not connected)", n + 1)),
        None => automatic.into(),
    }
}

fn template_name(path: Option<&String>) -> String {
    path.filter(|p| !p.is_empty() && *p != crate::deck::NO_TEMPLATE)
        .and_then(|p| std::path::Path::new(p).file_stem().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "None".into())
}

/// Every screen's tile, from the live state, the settings and the lanes in Settings → Lanes (id, name).
pub(super) fn build(s: &serde_json::Value, settings: &Settings, lanes: &[(String, String)]) -> Vec<Tile> {
    let presenting = s["output"].as_bool() == Some(true);
    let displays = s["displays"].as_u64().unwrap_or(0) as usize;
    let ndi_ok = s["ndi"].as_bool() == Some(true);
    let screens: Vec<String> = s["screens"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let channels = s["channels"].as_array().cloned().unwrap_or_default();
    let main_state = s.get("main_channel").filter(|c| c.is_object()).unwrap_or(s);
    let main_showing = showing(main_state);
    // "In the Kids lane" while that lane plays on it, else what it shows.
    let lane_of = |lane: &str, playing: bool, fallback: &str| {
        lanes.iter().find(|l| playing && l.0 == lane).map_or_else(|| fallback.to_string(), |l| format!("In the {} lane", l.1))
    };
    // A screen showing Main names the item on it, as Main's tile does.
    let shows = |c: &serde_json::Value| {
        if c["items"].as_array().is_none_or(Vec::is_empty) && c["src"] == s["src"] {
            let mut c = c.clone();
            c["items"] = s["items"].clone();
            return showing(&c);
        }
        showing(c)
    };
    let status = |gap: Option<ScreenGap>, on: bool| match gap {
        Some(ScreenGap::Disconnected) => ("Disconnected", 2),
        Some(ScreenGap::NoNdi) => ("No NDI", 2),
        None if on => ("Live", 0),
        None => ("Not presenting", 1),
    };

    let main_name = if settings.main_name.is_empty() { "Main".to_string() } else { settings.main_name.clone() };
    let (st, level) = status(screen_gap(settings, None, displays, ndi_ok), presenting);
    let main_display = if settings.main_window { "A window".into() } else { display_name(settings.output_screen, &screens, "Automatic (the last display)") };
    let mut tiles = vec![Tile {
        id: crate::MAIN_SCREEN.into(),
        name: main_name,
        color: settings.main_color.clone(),
        lane: lane_of(&settings.main_lane, !s["main_lane"].is_null(), "Main"),
        what: main_showing.clone(),
        status: st,
        level,
        // In a lane (Settings → Lanes) it can be put back on Main, or cleared, like the others.
        buttons: !settings.main_lane.is_empty(),
        details: format!("Display: {main_display}\nTemplate: {}", template_name(settings.main_template.as_ref())),
    }];
    for o in settings.outputs.iter().filter(|o| o.enabled) {
        let out = s["outputs"].as_array().and_then(|a| a.iter().find(|x| x["id"] == o.id.as_str()).cloned()).unwrap_or_default();
        let running = out["running"].as_bool() == Some(true);
        let (mut st, mut level) = status(screen_gap(settings, Some(o), displays, ndi_ok), presenting && running);
        if level != 2 && !out["error"].is_null() {
            (st, level) = ("Not running", 2);
        }
        let channel = channels.iter().find(|c| c["id"] == o.id.as_str());
        let display = match o.kind.as_str() {
            "ndi" => format!("NDI source \"{}\"", o.name),
            _ if o.display.is_none() => "A window".into(),
            _ => display_name(o.display, &screens, "A window"),
        };
        let mut details = format!("Display: {display}\nLive stream: {}", if o.live_stream { "On" } else { "Off" });
        if o.live_stream {
            details.push_str(&format!("\nTemplate: {}", template_name(o.look.template.as_ref())));
        }
        if let Some(e) = out["error"].as_str() {
            details.push_str(&format!("\nProblem: {e}"));
        }
        tiles.push(Tile {
            id: o.id.clone(),
            name: o.name.clone(),
            color: o.color.clone(),
            lane: lane_of(&o.lane, channel.is_some_and(|c| !c["lane"].is_null()), if o.own { "Own slides" } else { "Shows Main" }),
            what: channel.map_or_else(|| main_showing.clone(), shows),
            status: st,
            level,
            buttons: true,
            details,
        });
    }
    if s["stage"].as_bool() == Some(true) {
        tiles.push(Tile {
            id: STAGE_PREVIEW.into(),
            name: "Stage".into(),
            color: "#e8e8ee".into(),
            lane: "Stage screen".into(),
            what: s["stage_message"].as_str().map_or_else(|| main_showing.clone(), |m| format!("Message: {m}")),
            status: if presenting { "Live" } else { "Not presenting" },
            level: if presenting { 0 } else { 1 },
            buttons: false,
            details: "Shows the current and next slide, notes and the clock.".into(),
        });
    }
    tiles
}

/// Puts the tiles in the saved order; screens not in it go last, in their usual order.
pub(super) fn ordered(mut tiles: Vec<Tile>, order: &str) -> Vec<Tile> {
    let ids: Vec<&str> = order.split(',').filter(|x| !x.is_empty()).collect();
    tiles.sort_by_key(|t| ids.iter().position(|id| *id == t.id).unwrap_or(usize::MAX));
    tiles
}

/// The order after dragging the tile at `from` to `to`.
pub(super) fn moved(ids: &[String], from: usize, to: usize) -> Vec<String> {
    let mut ids = ids.to_vec();
    if from < ids.len() {
        let id = ids.remove(from);
        ids.insert(to.min(ids.len()), id);
    }
    ids
}

fn row(t: &Tile) -> MvTile {
    MvTile {
        id: t.id.as_str().into(),
        name: t.name.as_str().into(),
        color: super::hex(&t.color).unwrap_or_default(),
        lane: t.lane.as_str().into(),
        what: t.what.as_str().into(),
        status: t.status.into(),
        level: t.level,
        buttons: t.buttons,
        details: t.details.as_str().into(),
    }
}

thread_local! {
    /// The Multiview window: made the first time it opens, then hidden and shown again.
    static WINDOW: RefCell<Option<MultiviewWindow>> = const { RefCell::new(None) };
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

/// The window, while it's open.
fn window() -> Option<MultiviewWindow> {
    WINDOW.with_borrow(|w| w.as_ref().filter(|_| OPEN.get()).map(|w| w.clone_strong()))
}

/// The app is ending: the window goes now, with what it drew on the graphics card.
pub(super) fn drop_window() {
    OPEN.set(false);
    drop(WINDOW.take());
}

/// Whether `win` is Multiview's window (its events aren't the workspace's: closing it must not quit Church Show).
pub(super) fn owns(win: &slint::Window) -> bool {
    WINDOW.with_borrow(|w| w.as_ref().is_some_and(|w| std::ptr::eq(w.window(), win)))
}

/// Something happened to Multiview's window. Its close button closes Multiview and nothing else.
pub(super) fn event(ws: Option<&Workspace>, event: &winit::event::WindowEvent) -> EventResult {
    use winit::event::WindowEvent;
    match event {
        WindowEvent::CloseRequested => {
            close(ws);
            EventResult::PreventDefault
        }
        WindowEvent::Focused(true) | WindowEvent::Occluded(false) | WindowEvent::Resized(_) => {
            if let Some(w) = window() {
                w.set_repaint_tick(!w.get_repaint_tick());
            }
            EventResult::Propagate
        }
        _ => EventResult::Propagate,
    }
}

/// Where the window was and how big, in pixels: "x,y,width,height".
fn place_text(at: (i32, i32), size: (u32, u32)) -> String {
    format!("{},{},{},{}", at.0, at.1, size.0, size.1)
}

fn read_place(s: &str) -> Option<((i32, i32), (u32, u32))> {
    let n: Vec<i64> = s.split(',').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [x, y, w, h] = n[..] else { return None };
    let ok = (300..=20_000).contains(&w) && (200..=20_000).contains(&h) && x.abs() < 100_000 && y.abs() < 100_000;
    ok.then_some(((x as i32, y as i32), (w as u32, h as u32)))
}

/// Whether the middle of the window's top edge (where it's dragged by) is on one of the displays (x, y, width, height).
fn on_a_display(at: (i32, i32), size: (u32, u32), displays: &[(i32, i32, u32, u32)]) -> bool {
    let (x, y) = (at.0 + size.0 as i32 / 2, at.1 + 10);
    displays.iter().any(|d| x >= d.0 && x < d.0 + d.2 as i32 && y >= d.1 && y < d.1 + d.3 as i32)
}

fn close(ws: Option<&Workspace>) {
    if let Some(w) = window() {
        OPEN.set(false);
        // A Mac window hidden while it's full screen leaves its Space behind, empty and black: out of full screen first.
        #[cfg(target_os = "macos")]
        let waiting = full_screen::leave(&w);
        #[cfg(not(target_os = "macos"))]
        let waiting = {
            let _ = &w;
            false
        };
        if !waiting {
            put_away();
        }
    }
    if let Some(ws) = ws {
        ws.set_mv_open(false);
    }
}

/// Hides the closed window (not if it was opened again meanwhile).
fn put_away() {
    let Some(w) = WINDOW.with_borrow(|w| w.as_ref().filter(|_| !OPEN.get()).map(|w| w.clone_strong())) else { return };
    let win = w.window();
    if win.is_visible() {
        // A full-screen or minimized window's place isn't where to open next time.
        if !win.is_fullscreen() && !win.is_minimized() && !win.is_maximized() {
            let (at, size) = (win.position(), win.size());
            w.invoke_keep_place(place_text((at.x, at.y), (size.width, size.height)).into());
        }
        let _ = w.hide();
        w.set_pics(ModelRc::default());
    }
}

#[cfg(target_os = "macos")]
mod full_screen {
    use super::*;
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};
    use std::ptr::NonNull;

    thread_local! {
        /// Told when a window is out of full screen, while one is on its way out.
        static WATCH: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>> = const { RefCell::new(None) };
    }

    /// Takes the window out of full screen and puts it away once macOS has finished. False when it isn't full screen.
    pub(super) fn leave(w: &MultiviewWindow) -> bool {
        if w.window().with_winit_window(|win| win.fullscreen().is_some()) != Some(true) {
            return false;
        }
        let block = block2::RcBlock::new(|_: NonNull<NSNotification>| finish());
        // SAFETY: the block takes the notification it's sent, and with no queue it runs where it's posted (the main thread).
        let watch = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(&NSString::from_str("NSWindowDidExitFullScreenNotification")), None, None, &block)
        };
        if let Some(old) = WATCH.replace(Some(watch)) {
            forget(old);
        }
        w.window().with_winit_window(|win| win.set_fullscreen(None));
        // If macOS never says so, the window still goes.
        slint::Timer::single_shot(Duration::from_secs(4), finish);
        true
    }

    fn finish() {
        let Some(watch) = WATCH.take() else { return };
        forget(watch);
        // After winit has heard it too.
        slint::Timer::single_shot(Duration::ZERO, put_away);
    }

    fn forget(watch: Retained<ProtocolObject<dyn NSObjectProtocol>>) {
        // SAFETY: the observer the notification center gave out.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(watch.as_ref()) };
    }
}

/// Opens Multiview, or brings it to the front.
fn open(ui: &Ui, ws: &Workspace, proxy: &Proxy) {
    if let Some(w) = window() {
        super::winplace::to_front(w.window());
        return;
    }
    let made = WINDOW.with_borrow_mut(|slot| -> Result<MultiviewWindow, slint::PlatformError> {
        if slot.is_none() {
            let w = MultiviewWindow::new()?;
            wire_window(ui, ws, &w, proxy);
            *slot = Some(w);
        }
        Ok(slot.as_ref().unwrap().clone_strong())
    });
    let shown = made.and_then(|w| {
        w.set_big(-1);
        w.show()?;
        Ok(w)
    });
    let w = match shown {
        Ok(w) => w,
        Err(e) => return super::fail(ws, format!("Multiview couldn't open its window ({e}). Restart Church Show and try again.")),
    };
    OPEN.set(true);
    ws.set_mv_open(true);
    // In front of the workspace, also when it was made or shown behind it.
    let weak = w.as_weak();
    slint::Timer::single_shot(Duration::from_millis(100), move || {
        if let Some(w) = weak.upgrade().filter(|_| OPEN.get()) {
            super::winplace::to_front(w.window());
        }
    });
    // Where it was last time, if that display is still connected.
    if let Some((at, size)) = ui.native_pref(PLACE_PREF).as_deref().and_then(read_place) {
        let weak = w.as_weak();
        slint::Timer::single_shot(Duration::ZERO, move || {
            let Some(w) = weak.upgrade() else { return };
            let displays: Vec<_> = w.window().with_winit_window(|w| {
                w.available_monitors().map(|m| (m.position().x, m.position().y, m.size().width, m.size().height)).collect()
            }).unwrap_or_default();
            if on_a_display(at, size, &displays) {
                w.window().set_position(slint::PhysicalPosition::new(at.0, at.1));
                w.window().set_size(slint::PhysicalSize::new(size.0, size.1));
            }
        });
    }
}

/// While Multiview is open: the tiles and their pictures, twice a second. Called by the live picture's timer.
pub(super) fn tick(ui: &Ui, last: &mut Instant) {
    let Some(w) = window() else { return };
    if last.elapsed() < Duration::from_millis(500) && w.get_pics().row_count() > 0 {
        return;
    }
    *last = Instant::now();
    let drawn = Instant::now();
    let lanes: Vec<(String, String)> = crate::lanelist::read().into_iter().filter(|d| !d.removed).map(|d| (d.id, d.name)).collect();
    let tiles = ordered(build(&ui.native_state(), &ui.native_settings(), &lanes), &ui.native_pref(ORDER_PREF).unwrap_or_default());
    let shown: Vec<MvTile> = tiles.iter().map(row).collect();
    if !w.get_tiles().iter().eq(shown.iter().cloned()) {
        w.set_tiles(ModelRc::new(VecModel::from(shown)));
    }
    // Pictures at the size shown (the big one larger), in pixels.
    let k = w.window().scale_factor();
    let big = w.get_big();
    let pics: Vec<slint::Image> = tiles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let px = if big == i as i32 { 960.0 } else { (w.get_tile_size() * k).clamp(160.0, 640.0) };
            super::screen_picture(ui, &t.id).1.map(|img| slint::Image::from_rgba8_premultiplied(super::live_pixels(&img, (px, px * 9.0 / 16.0)))).unwrap_or_default()
        })
        .collect();
    w.set_pics(ModelRc::new(VecModel::from(pics)));
    crate::ui::took("multiview pictures", drawn);
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, proxy: &Proxy) {
    let (ui, weak, proxy) = (ui.clone(), ws.as_weak(), proxy.clone());
    ws.on_open_multiview(move || {
        if let Some(ws) = weak.upgrade() {
            open(&ui, &ws, &proxy);
        }
    });
}

fn wire_window(ui: &Ui, ws: &Workspace, w: &MultiviewWindow, proxy: &Proxy) {
    if let Some(px) = ui.native_pref(SIZE_PREF).and_then(|v| v.parse::<f32>().ok()) {
        w.set_tile_size(px.clamp(200.0, 640.0));
    }
    {
        let ui = ui.clone();
        w.on_keep_place(move |p| ui.native_set_pref(PLACE_PREF, &p));
    }
    {
        let ws = ws.as_weak();
        w.on_shut(move || close(ws.upgrade().as_ref()));
    }
    {
        let ws = ws.as_weak();
        w.on_act(move |id, what| {
            if let Some(ws) = ws.upgrade() {
                ws.invoke_screen_act(id, what);
            }
        });
    }
    {
        let proxy = proxy.clone();
        w.on_key_cmd(move |name| {
            if let Some(cmd) = crate::remote::parse_cmd_name(&name, None) {
                let _ = proxy.send_event(crate::Ev::Cmd(cmd));
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), w.as_weak());
        w.on_size_done(move || {
            if let Some(w) = weak.upgrade() {
                ui.native_set_pref(SIZE_PREF, &format!("{:.0}", w.get_tile_size()));
            }
        });
    }
    let (ui, weak) = (ui.clone(), w.as_weak());
    w.on_move_tile(move |from, to| {
        let Some(w) = weak.upgrade() else { return };
        let ids: Vec<String> = w.get_tiles().iter().map(|t| t.id.to_string()).collect();
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else { return };
        if from == to {
            return;
        }
        ui.native_set_pref(ORDER_PREF, &moved(&ids, from, to).join(","));
        // Shown now, not at the next refresh.
        let mut tiles: Vec<MvTile> = w.get_tiles().iter().collect();
        let mut pics: Vec<slint::Image> = w.get_pics().iter().collect();
        if from < tiles.len() {
            let t = tiles.remove(from);
            tiles.insert(to.min(tiles.len()), t);
            if from < pics.len() {
                let p = pics.remove(from);
                pics.insert(to.min(pics.len()), p);
            }
        }
        w.set_tiles(ModelRc::new(VecModel::from(tiles)));
        w.set_pics(ModelRc::new(VecModel::from(pics)));
    });
}

/// Test steps (teststeps.rs): big, move, close, snap and state.
pub(super) fn test_step(ws: &Workspace, what: &str, v: &str) {
    if what == "state" {
        eprintln!("mv: open={} button={}", OPEN.get(), ws.get_mv_open());
    }
    let Some(w) = window() else { return };
    match what {
        // As the title bar's close button: the same event winit sends.
        "close" => {
            event(Some(ws), &winit::event::WindowEvent::CloseRequested);
        }
        // The title bar's close button itself.
        #[cfg(target_os = "macos")]
        "press-close" | "press-full" => {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            w.window().with_winit_window(|win| {
                let Some(RawWindowHandle::AppKit(h)) = win.window_handle().ok().map(|h| h.as_raw()) else { return };
                unsafe {
                    let view: &objc2::runtime::AnyObject = h.ns_view.cast().as_ref();
                    let win: *mut objc2::runtime::AnyObject = objc2::msg_send![view, window];
                    let none: *mut objc2::runtime::AnyObject = std::ptr::null_mut();
                    let _: () = objc2::msg_send![win, performSelector: if what == "press-full" { objc2::sel!(toggleFullScreen:) } else { objc2::sel!(performClose:) }, withObject: none, afterDelay: 0.1f64];
                }
            });
        }
        // As 0.84.0 closed: hidden without leaving full screen.
        "just-hide" => {
            let _ = w.hide();
        }
        "big" => w.set_big(v.parse().unwrap_or(-1)),
        "move" => {
            if let Some((a, b)) = v.split_once(',') {
                w.invoke_move_tile(a.parse().unwrap_or(0), b.parse().unwrap_or(0));
            }
        }
        "key" => {
            w.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: v.into() });
            w.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: v.into() });
        }
        "clear" => w.invoke_act(v.into(), "clear".into()),
        "snap" => {
            if let Ok(px) = w.window().take_snapshot() {
                let _ = image::RgbaImage::from_raw(px.width(), px.height(), px.as_bytes().to_vec()).map(|img| img.save(v));
            }
        }
        _ => eprintln!("mv: big={} pics={} at={:?} size={:?} tiles={:?}", w.get_big(), w.get_pics().row_count(), w.window().position(), w.window().size(),
            w.get_tiles().iter().map(|t| (t.id.to_string(), t.status.to_string(), t.lane.to_string(), t.what.to_string())).collect::<Vec<_>>()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::OutputCfg;
    use serde_json::json;

    fn output(id: &str, kind: &str, display: Option<usize>) -> OutputCfg {
        OutputCfg { id: id.into(), name: id.to_uppercase(), kind: kind.into(), display, ..Default::default() }
    }

    #[test]
    fn every_enabled_screen_gets_a_tile_with_its_status() {
        let mut off = output("lobby", "display", Some(0));
        off.enabled = false;
        let mut right = output("right", "display", Some(1));
        right.lane = "kids".into();
        let settings = Settings { outputs: vec![right, output("far", "display", Some(4)), output("stream", "ndi", None), off], ..Default::default() };
        let s = json!({
            "output": true, "displays": 2, "ndi": false, "stage": true,
            "screens": ["Display 1 · Built-in", "Display 2 · TV"],
            "title": "Amazing Grace", "shown": 1, "at": 1, "at_cleared": false, "count": 6,
            "outputs": [{"id": "right", "running": true}, {"id": "far", "running": false}, {"id": "stream", "running": false}],
            "channels": [{"id": "right", "lane": "items", "src": "lane:x", "items": ["Logo"], "item": 0, "at": 0, "count": 1}],
        });
        let tiles = build(&s, &settings, &[("kids".into(), "Kids".into())]);
        let got: Vec<(&str, &str, i32)> = tiles.iter().map(|t| (t.id.as_str(), t.status, t.level)).collect();
        assert_eq!(got, vec![("main", "Live", 0), ("right", "Live", 0), ("far", "Disconnected", 2), ("stream", "No NDI", 2), (STAGE_PREVIEW, "Live", 0)]);
        assert_eq!(tiles[0].what, "Amazing Grace · Slide 2 of 6");
        assert_eq!(tiles[1].lane, "In the Kids lane");
        assert_eq!(tiles[2].lane, "Shows Main");
        assert!(!tiles[0].buttons && tiles[1].buttons && !tiles[4].buttons);
        assert!(tiles[1].details.contains("Display 2 · TV"));
    }

    #[test]
    fn a_screen_whose_lane_is_not_playing_says_it_shows_main_and_names_the_item() {
        let mut right = output("right", "display", None);
        right.lane = "kids".into();
        let settings = Settings { outputs: vec![right], main_lane: "kids".into(), ..Default::default() };
        let s = json!({
            "src": "op:1", "title": "Sunday · December 27", "items": ["Welcome", "Evergreen"], "item": 1, "at": 1, "count": 2, "main_lane": null,
            "channels": [{"id": "right", "src": "op:1", "title": "Sunday · December 27", "items": [], "item": 1, "at": 1, "count": 2, "follow": true}],
        });
        let tiles = build(&s, &settings, &[("kids".into(), "Kids".into())]);
        assert_eq!((tiles[0].lane.as_str(), tiles[1].lane.as_str()), ("Main", "Shows Main"));
        assert_eq!((tiles[0].what.as_str(), tiles[1].what.as_str()), ("Evergreen · Slide 2 of 2", "Evergreen · Slide 2 of 2"));
        assert!(tiles[0].buttons, "a main screen in a lane has Show Main and Clear");
    }

    #[test]
    fn the_window_opens_where_it_was_only_on_a_connected_display() {
        let place = ((2000, 100), (1100, 720));
        assert_eq!(read_place(&place_text(place.0, place.1)), Some(place));
        assert_eq!(read_place("1,2,3"), None);
        assert_eq!(read_place("0,0,10,10"), None);
        let laptop = (0, 0, 1920, 1080);
        assert!(on_a_display(place.0, place.1, &[laptop, (1920, 0, 1920, 1080)]));
        assert!(!on_a_display(place.0, place.1, &[laptop]), "its display is gone: it opens in the usual place");
        assert!(on_a_display((-1500, -20), (800, 600), &[laptop, (-1920, -200, 1920, 1080)]));
    }

    #[test]
    fn the_dragged_order_is_kept_and_new_screens_go_last() {
        let t = |id: &str| Tile { id: id.into(), name: String::new(), color: String::new(), lane: String::new(), what: String::new(), status: "", level: 1, buttons: false, details: String::new() };
        let tiles = ordered(vec![t("main"), t("right"), t("new"), t("left")], "left,main,right");
        assert_eq!(tiles.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["left", "main", "right", "new"]);
        let ids: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(moved(&ids, 0, 2), vec!["b", "c", "a"]);
        assert_eq!(moved(&ids, 2, 0), vec!["c", "a", "b"]);
        assert_eq!(moved(&ids, 5, 0), ids);
    }
}
