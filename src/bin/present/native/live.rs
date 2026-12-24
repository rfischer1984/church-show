//! The live pane on the right (like the regular workspace's): which screen is previewed
//! and controlled, its LIVE/PREVIEW tag, what's showing, the layer lights, the media and
//! audio rows, what comes next, and screens with problems.

use super::{ScreenChoice, ScreenProblem, State, Workspace};
use crate::Ev;
use crate::proxy::Proxy;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

type Ui = Arc<crate::ui::Ui>;

/// The screen previewed now ("main" or a screen's id).
pub(super) fn pv(state: &Rc<RefCell<State>>) -> String {
    let p = state.borrow().pv.clone();
    if p.is_empty() { "main".into() } else { p }
}

/// Where Next and Previous go while `pv` is previewed: the screen itself when it has slides of its own (its own
/// slides, or a lane playing on it). A screen that follows Main moves when Main does, so they go to Main.
pub(super) fn steer(s: &serde_json::Value, pv: &str) -> String {
    let own = s["channels"].as_array().into_iter().flatten().any(|c| c["id"] == pv && (c["follow"].as_bool() != Some(true) || c["lane"].is_string()));
    if pv != "main" && own { pv.into() } else { "main".into() }
}

/// The Slide and Media lights for the screen `pv` previews (`ch`: its state; None for Main's plain state).
/// Main's come worked out by the app (`layers::Lit`: a picture- or video-only slide lights Media, not Slide), and a
/// screen that follows Main shows Main's, as Black and the Clear buttons act on every screen. A screen with its own
/// slides lights its own slide and media layers.
fn layer_lights(s: &serde_json::Value, pv: &str, ch: Option<&serde_json::Value>) -> (bool, bool) {
    let on = |v: &serde_json::Value| v.as_bool() == Some(true);
    let main = (on(&s["lit"]["slide"]), on(&s["lit"]["media"]));
    match ch {
        None => main,
        Some(_) if pv != "main" && steer(s, pv) == "main" => main,
        Some(c) => {
            let (black, cleared) = (on(&c["black"]), on(&c["cleared"]));
            // Main kept while the live item went to other screens stays lit.
            ((pv == "main" && on(&s["main_excluded"])) || (c["shown"].as_u64().is_some() && !cleared && !black), on(&c["media"]) && !black)
        }
    }
}

/// Buttons and the screen menu.
pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    // Remembered for this computer (like the regular workspace).
    state.borrow_mut().pv = ui.native_pref("pv").unwrap_or_else(|| "main".into());
    // Main → the show; another screen → that screen (audio, pause and restart are the show's). The clear buttons
    // and Black always act on every screen, whichever one the preview shows (a screen's own Clear is in Screens).
    let cmd = |name: &'static str| {
        let (ui, state, proxy) = (ui.clone(), state.clone(), proxy.clone());
        move || {
            let pv = steer(&ui.native_state(), &pv(&state));
            let ev = if pv == "main" || matches!(name, "clear_audio" | "pause_audio" | "fade_audio" | "pause" | "restart" | "clear_all" | "clear_slide" | "clear_media" | "black") {
                crate::remote::parse_cmd_name(name, None).map(Ev::Cmd)
            } else {
                crate::remote::parse_cmd_name(name, None).map(|cmd| Ev::ChannelCmd { id: pv, cmd })
            };
            if let Some(ev) = ev {
                let _ = proxy.send_event(ev);
            }
        }
    };
    ws.on_next(cmd("next"));
    ws.on_previous(cmd("prev"));
    ws.on_clear_all(cmd("clear_all"));
    ws.on_go_black(cmd("black"));
    ws.on_clear_slide(cmd("clear_slide"));
    ws.on_clear_media(cmd("clear_media"));
    ws.on_clear_audio(cmd("clear_audio"));
    ws.on_stop_audio(cmd("clear_audio"));
    ws.on_audio_pause(cmd("pause_audio"));
    ws.on_audio_fade(cmd("fade_audio"));
    ws.on_pause(cmd("pause"));
    ws.on_restart(cmd("restart"));
    {
        // Dragging along the video's bar moves it to that point.
        let proxy = proxy.clone();
        ws.on_seek_video(move |frac| {
            let _ = proxy.send_event(Ev::Cmd(crate::Cmd::SeekVideo((frac.clamp(0.0, 1.0) * 1000.0).round() as u16)));
        });
    }
    {
        // Dragging along the volume bar sets how loud the video plays; the speaker mutes it.
        let proxy2 = proxy.clone();
        ws.on_video_level_set(move |frac| {
            let _ = proxy2.send_event(Ev::Cmd(crate::Cmd::SetVideoLevel((frac.clamp(0.0, 1.0) * 100.0).round() as u8)));
        });
        let proxy3 = proxy.clone();
        ws.on_video_mute(move || {
            let _ = proxy3.send_event(Ev::Cmd(crate::Cmd::ToggleVideoMute));
        });
    }
    ws.on_get_ndi(|| churchshow::platform::open("https://ndi.video/tools/"));
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_pv_pick(move |id| {
            state.borrow_mut().pv = id.to_string();
            ui.native_set_pref("pv", &id);
            if let Some(ws) = weak.upgrade() {
                update(&ui, &ws, &state);
            }
        });
    }
}

thread_local! {
    /// The slide whose picture is in the Next preview (source, slide, its words, the screen whose look it's drawn in).
    static NEXT_AT: RefCell<Option<(String, usize, String, String)>> = const { RefCell::new(None) };
}

/// Puts the next slide's picture in the live pane when the next slide changes.
fn next_picture(ui: &Ui, ws: &Workspace, at: Option<(String, usize, String, String)>) {
    if NEXT_AT.with(|n| *n.borrow() == at) {
        return;
    }
    NEXT_AT.with(|n| *n.borrow_mut() = at.clone());
    // The old picture goes at once (words only until the new one is drawn).
    ws.set_next_picture(Default::default());
    let Some((src, i, _, screen)) = at.clone() else { return };
    let (ui, weak, w) = (ui.clone(), ws.as_weak(), super::cards_drawn_at());
    std::thread::spawn(move || {
        let Some(px) = ui.native_screen_thumb(&src, i, w, &screen).ok().and_then(|png| super::png_pixels(&png)) else { return };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ws) = weak.upgrade() else { return };
            // Only if it's still the next slide.
            if NEXT_AT.with(|n| *n.borrow() == at) {
                ws.set_next_picture(slint::Image::from_rgba8(px));
            }
        });
    });
}

/// Whether a list shown already holds exactly these rows.
fn same_rows<T: Clone + PartialEq + 'static>(shown: &ModelRc<T>, rows: &[T]) -> bool {
    use slint::Model;
    shown.row_count() == rows.len() && rows.iter().enumerate().all(|(i, r)| shown.row_data(i).as_ref() == Some(r))
}

fn color(c: &str, fallback: &str) -> slint::Color {
    super::hex(c).or_else(|| super::hex(fallback)).unwrap_or_default()
}

/// Everything in the live pane, from the live state (called a few times a second).
pub(super) fn update(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let s = ui.native_state();
    let settings = ui.native_settings();
    let outs = s["outputs"].as_array().cloned().unwrap_or_default();
    let chans = s["channels"].as_array().cloned().unwrap_or_default();
    let mut pv = pv(state);
    if pv != "main" && !outs.iter().any(|o| o["id"] == pv.as_str()) {
        pv = "main".into();
        state.borrow_mut().pv = pv.clone();
    }
    let presenting = s["output"].as_bool() == Some(true);
    // The title of what's listed in the middle says LIVE when it's on a screen.
    let current = state.borrow().current.clone().unwrap_or_default();
    ws.set_title_live(!current.is_empty() && super::menus::live_sources(ui, &serde_json::Value::Null).contains(&current));
    ws.set_stage_on(s["stage"].as_bool() == Some(true));
    ws.set_remote_on(!s["remote"].is_null());
    let something_up = s["up"].as_bool() == Some(true);
    ws.set_waiting(!presenting && something_up);

    // The screen menu: Main, then every screen in Settings.
    let mut choices = vec![ScreenChoice {
        id: "main".into(),
        name: settings.main_name.as_str().into(),
        color: color(&settings.main_color, "#4f8dff"),
        detail: if presenting { "Presenting" } else { "Preview only" }.into(),
        selected: pv == "main",
        what: Default::default(),
        lane: false,
    }];
    for o in &outs {
        let id = o["id"].as_str().unwrap_or_default();
        let detail = [
            if o["kind"] == "ndi" { "NDI" } else { "Display" },
            if o["own"].as_bool() == Some(true) { "Own slides" } else { "Follows Main" },
            if !o["error"].is_null() { "Not running" } else if o["running"].as_bool() == Some(true) { "Presenting" } else { "Preview only" },
        ]
        .join(" · ");
        choices.push(ScreenChoice {
            id: id.into(),
            name: o["name"].as_str().unwrap_or_default().into(),
            color: color(o["color"].as_str().unwrap_or_default(), "#a46bff"),
            detail: detail.into(),
            selected: pv == id,
            what: Default::default(),
            lane: false,
        });
    }
    // What each one shows now (from the screen list).
    for row in ws.get_screen_rows().iter() {
        if let Some(c) = choices.iter_mut().find(|c| c.id == row.id) {
            c.what = row.what.clone();
            c.lane = row.lane;
        }
    }
    if let Some(c) = choices.iter().find(|c| c.selected) {
        ws.set_pv_name(c.name.clone());
        ws.set_pv_color(c.color);
        ws.set_pv_main(c.id == "main");
    }
    // Only when it changed: a new list a few times a second makes the panel lay itself out again (and
    // scrolling stutter).
    if !same_rows(&ws.get_pv_choices(), &choices) {
        ws.set_pv_choices(ModelRc::new(VecModel::from(choices)));
    }

    // LIVE only while presenting.
    let out = outs.iter().find(|o| o["id"] == pv.as_str());
    let error = out.and_then(|o| o["error"].as_str()).map(str::to_string);
    let is_on = presenting && (pv == "main" || out.is_some_and(|o| o["running"].as_bool() == Some(true)));
    ws.set_live_tag(if error.is_some() { "ERROR" } else if is_on { "LIVE" } else { "PREVIEW" }.into());
    ws.set_live_tag_on(is_on && error.is_none());

    let ch = if pv == "main" { s.get("main_channel").filter(|c| c.is_object()) } else { chans.iter().find(|c| c["id"] == pv.as_str()) };
    let t = ch.unwrap_or(&s);
    let (black, cleared) = (t["black"].as_bool() == Some(true), t["cleared"].as_bool() == Some(true));
    ws.set_live_state(if black { "BLACK" } else if cleared { "SLIDE CLEARED" } else { "" }.into());
    let on = |v: &serde_json::Value| v.as_bool() == Some(true);
    let (lit_slide, lit_media) = layer_lights(&s, &pv, ch);
    ws.set_lit_slide(lit_slide);
    ws.set_lit_media(lit_media);
    ws.set_lit_audio(on(&s["lit"]["audio"]));
    ws.set_lit_black(black);

    // What's showing.
    let live_deck = s["src"].as_str().filter(|x| !x.is_empty()).and_then(|src| ui.native_deck(src).ok());
    let (title, sub) = if let Some(c) = ch {
        match c["shown"].as_u64() {
            Some(n) => {
                let items = c["items"].as_array().cloned().unwrap_or_default();
                let title = if items.len() > 1 { items.get(c["item"].as_u64().unwrap_or(0) as usize).and_then(|v| v.as_str()).unwrap_or_default().to_string() } else { c["title"].as_str().unwrap_or_default().to_string() };
                let own = if c["follow"].as_bool() == Some(true) { "" } else { " · own slides" };
                (if title.is_empty() { "Showing".into() } else { title }, format!("Slide {} of {}{own}", n + 1, c["count"].as_u64().unwrap_or(0)))
            }
            None => ("Nothing showing".into(), String::new()),
        }
    } else if s["main_excluded"].as_bool() == Some(true) {
        let label = s["main_label"].as_str().unwrap_or_default();
        let mut parts = label.split(" · ");
        let first = parts.next().filter(|x| !x.is_empty()).unwrap_or("Unchanged").to_string();
        let rest: Vec<&str> = parts.collect();
        (first, format!("{} — “{}” went to other screens", rest.join(" · "), s["title"].as_str().unwrap_or_default()))
    } else {
        match s["shown"].as_u64().filter(|_| s["count"].as_u64().unwrap_or(0) > 0) {
            Some(n) => {
                let items = s["items"].as_array().cloned().unwrap_or_default();
                let title = if items.len() > 1 { items.get(s["item"].as_u64().unwrap_or(0) as usize).and_then(|v| v.as_str()).unwrap_or_default().to_string() } else { s["title"].as_str().unwrap_or_default().to_string() };
                let group = live_deck.as_ref().and_then(|(_, _, sl)| sl.get(n as usize)).map(|x| x.group.clone()).filter(|g| !g.is_empty());
                (title, format!("Slide {} of {}{}", n + 1, s["count"].as_u64().unwrap_or(0), group.map(|g| format!(" · {g}")).unwrap_or_default()))
            }
            // No slide up, but a picture or video is.
            None if s["media"]["name"].is_string() => {
                let kind = if s["media"]["kind"] == "video" { "Video" } else { "Picture" };
                (s["media"]["name"].as_str().unwrap_or_default().to_string(), kind.to_string())
            }
            None => ("Nothing showing".into(), String::new()),
        }
    };
    ws.set_now_title(title.into());
    ws.set_now_sub(sub.into());

    // The media and audio that are up.
    ws.set_media_name(s["media"]["name"].as_str().unwrap_or_default().into());
    let video = &s["video"];
    ws.set_video_on(!video.is_null());
    let paused = s["paused"].as_bool() == Some(true);
    let pos = video["pos"].as_f64().unwrap_or(0.0);
    if let Some(dur) = video["dur"].as_f64().filter(|d| *d > 0.0) {
        ws.set_video_frac((pos / dur).min(1.0) as f32);
        ws.set_video_times(format!("{} / {}", clock(pos.min(dur)), clock(dur)).into());
    } else {
        ws.set_video_times(clock(pos).into());
    }
    ws.set_paused(paused);
    ws.set_video_level(f32::from(s["video_sound"]["level"].as_u64().unwrap_or(100).min(100) as u8) / 100.0);
    ws.set_video_muted(s["video_sound"]["muted"].as_bool() == Some(true));
    // Up on its first frame, waiting for Play (Loop Options → Videos start: When I press Play).
    ws.set_video_ready(!video.is_null() && paused && pos < 0.1);
    ws.set_audio_name(s["audio"].as_str().unwrap_or_default().into());
    ws.set_audio_paused(s["audio_state"]["paused"].as_bool() == Some(true));
    ws.set_audio_fading(s["audio_state"]["fading"].as_bool() == Some(true));
    let at = &s["audio_state"]["time"];
    let apos = at["pos"].as_f64().unwrap_or(0.0);
    match at["dur"].as_f64().filter(|d| *d > 0.0) {
        Some(dur) => {
            ws.set_audio_frac((apos / dur).min(1.0) as f32);
            ws.set_audio_times(format!("{} / {}", clock(apos.min(dur)), clock(dur)).into());
        }
        None => {
            ws.set_audio_frac(0.0);
            ws.set_audio_times(clock(apos).into());
        }
    }

    // NEXT: the slide after this one (or this one again after clearing): its words and its picture, from the
    // slides Next moves (the previewed screen's own, or Main's), drawn the way the previewed screen shows them.
    // Beside its picture it says what it is ("Revelation 3:14-22 (KJV) · Slide 9 of 9"), not its words again.
    let steered = steer(&s, &pv);
    let nx = chans.iter().find(|c| steered != "main" && c["id"] == steered.as_str()).unwrap_or(&s);
    let next_src = nx["src"].as_str().unwrap_or_default().to_string();
    let own_deck;
    let next_deck = if steered == "main" {
        live_deck.as_ref()
    } else {
        own_deck = Some(next_src.as_str()).filter(|x| !x.is_empty()).and_then(|src| ui.native_deck(src).ok());
        own_deck.as_ref()
    };
    let next = next_deck.and_then(|(title, items, sl)| {
        let i = nx["index"].as_u64()? as usize;
        let at = if nx["cleared"].as_bool() == Some(true) || nx["black"].as_bool() == Some(true) { i } else { i + 1 };
        let x = sl.get(at)?;
        let media = x.media.as_ref().and_then(|m| m.path.as_ref()).and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let words = [x.text.as_str(), x.group.as_str(), media.as_str()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
        let name = items.get(x.item).filter(|n| !n.is_empty()).unwrap_or(title);
        let of_item: Vec<usize> = sl.iter().enumerate().filter(|(_, y)| y.item == x.item).map(|(k, _)| k).collect();
        let place = of_item.iter().position(|k| *k == at).map(|k| format!("Slide {} of {}", k + 1, of_item.len())).unwrap_or_default();
        let label = [name.as_str(), x.group.as_str(), place.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
        Some((at, words.chars().take(220).collect::<String>(), label))
    });
    // The picture is drawn once per slide (and again when its words change), off the main thread.
    let look = if pv == "main" { String::new() } else { pv.clone() };
    let next_at = next.as_ref().map(|(at, text, _)| (next_src.clone(), *at, text.clone(), look));
    ws.set_next_text(SharedString::from(next.map(|x| x.2).unwrap_or_default()));
    next_picture(ui, ws, next_at);
    // Every screen and what it shows now (Show Main and Clear on each).
    super::screens::live_rows(ws, &s, &settings.main_name, &settings.main_color);

    // Screens with a problem (e.g. NDI missing).
    let ndi = s["ndi"].as_bool() == Some(true);
    let problems: Vec<ScreenProblem> = outs
        .iter()
        .filter_map(|o| {
            let e = o["error"].as_str()?;
            Some(ScreenProblem { name: o["name"].as_str().unwrap_or_default().into(), error: e.into(), ndi: o["kind"] == "ndi" && !ndi })
        })
        .collect();
    if !same_rows(&ws.get_screen_problems(), &problems) {
        ws.set_screen_problems(ModelRc::new(VecModel::from(problems)));
    }
}

/// 83 seconds as "1:23" (and "1:02:03" past an hour).
fn clock(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
mod steer_tests {
    use serde_json::json;

    #[test]
    fn next_goes_to_main_unless_the_previewed_screen_has_slides_of_its_own() {
        let s = json!({"channels": [
            {"id": "stream", "follow": true, "lane": null},
            {"id": "left", "follow": false},
            {"id": "lobby", "follow": true, "lane": "Welcome"},
        ]});
        assert_eq!(super::steer(&s, "stream"), "main", "a screen that follows Main moves when Main does");
        assert_eq!(super::steer(&s, "left"), "left", "own slides");
        assert_eq!(super::steer(&s, "lobby"), "lobby", "a lane is playing on it");
        assert_eq!(super::steer(&s, "main"), "main");
        assert_eq!(super::steer(&s, "gone"), "main", "a screen that isn't running");
    }

    #[test]
    fn a_screen_that_follows_main_shows_mains_lights() {
        // A video-only slide up: Main lights Media. Live Stream (follows Main, words only) has the slide shown and no media.
        let s = json!({
            "lit": {"slide": false, "media": true},
            "channels": [
                {"id": "stream", "follow": true, "lane": null, "shown": 1, "media": false},
                {"id": "left", "follow": false, "shown": 0, "media": false},
            ],
        });
        let chans = s["channels"].as_array().unwrap();
        assert_eq!(super::layer_lights(&s, "stream", Some(&chans[0])), (false, true), "Media, as on Main");
        assert_eq!(super::layer_lights(&s, "left", Some(&chans[1])), (true, false), "own slides: its own lights");
        assert_eq!(super::layer_lights(&s, "main", None), (false, true));
    }
}

#[cfg(test)]
mod clock_tests {
    #[test]
    fn video_times_read_as_minutes_and_seconds() {
        assert_eq!(super::clock(0.0), "0:00");
        assert_eq!(super::clock(83.6), "1:23");
        assert_eq!(super::clock(3723.0), "1:02:03");
    }
}
