//! The live pane on the right (like the regular workspace's): which screen is previewed
//! and controlled, its LIVE/PREVIEW tag, what's showing, the layer lights, the media and
//! audio rows, what comes next, and screens with problems.

use super::{ScreenChoice, ScreenProblem, State, Workspace};
use crate::Ev;
use crate::proxy::Proxy;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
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
        // Cleared by itself: nothing is on this screen.
        Some(c) if on(&c["held"]) => (false, false),
        Some(_) if pv != "main" && steer(s, pv) == "main" => main,
        Some(c) => {
            let (black, cleared) = (on(&c["black"]), on(&c["cleared"]));
            // Main kept while the live item went to other screens stays lit.
            ((pv == "main" && on(&s["main_excluded"])) || (c["shown"].as_u64().is_some() && !cleared && !black), on(&c["media"]) && !black)
        }
    }
}

/// The picture or video up on a screen with no slide's words over it (`t`: Main's state or a screen's): its name.
/// The slide shown before it, or cleared, isn't what is on that screen.
pub(super) fn only_media(t: &serde_json::Value) -> Option<String> {
    let slide = t["at"].as_u64().is_some() && t["at_cleared"].as_bool() != Some(true);
    let name = t["media"]["name"].as_str().or_else(|| t["media_name"].as_str().filter(|_| t["media"].as_bool() == Some(true)));
    name.filter(|_| !slide && t["black"].as_bool() != Some(true)).map(str::to_string)
}

/// The live item's name on Main or a screen (`t`: its state): the item in a service, not the service's name. A picture
/// or video in a group goes by its own name.
pub(super) fn item_title(t: &serde_json::Value) -> String {
    if let Some(name) = t["own_name"].as_str() {
        return name.into();
    }
    let items = t["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    let item = items.get(t["item"].as_u64().unwrap_or(0) as usize).and_then(|v| v.as_str()).unwrap_or_default();
    let service = t["src"].as_str().is_some_and(|s| s.starts_with("op:") || s.starts_with("lane:"));
    if items.len() > 1 || (service && !item.is_empty()) { item.into() } else { t["title"].as_str().unwrap_or_default().into() }
}

/// The picture or video the Media box names for the screen previewed: its own when it plays a lane or its own
/// slides (`own`), else Main's.
fn media_box(s: &serde_json::Value, own: Option<&serde_json::Value>) -> String {
    match own {
        Some(c) => c["media_name"].as_str().filter(|_| c["media"].as_bool() == Some(true)),
        None => s["media"]["name"].as_str(),
    }
    .unwrap_or_default()
    .into()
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
    /// The slide whose picture is in the Next preview (source, slide, what it looks like, the screen whose look it's drawn in).
    static NEXT_AT: RefCell<Option<(String, usize, String, String)>> = const { RefCell::new(None) };
}

/// What a slide's picture is made of: its words, and the picture or video behind them (its own or its group's).
fn looks_like(slide: &crate::deck::Slide) -> String {
    let behind = slide.media.as_ref().and_then(|m| m.path.as_deref()).map(|p| p.display().to_string()).unwrap_or_default();
    format!("{}\n{behind}", slide.text)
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
        detail: if presenting { "Presenting" } else { "Not presenting" }.into(),
        selected: pv == "main",
        what: Default::default(),
        lane: false,
    }];
    for o in &outs {
        let id = o["id"].as_str().unwrap_or_default();
        let detail = [
            if o["kind"] == "ndi" { "NDI" } else { "Display" },
            if o["own"].as_bool() == Some(true) { "Own slides" } else { "Follows Main" },
            screen_status(o, presenting),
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
    let media_up = only_media(t);
    let (black, cleared) = (t["black"].as_bool() == Some(true), t["at_cleared"].as_bool() == Some(true) && media_up.is_none());
    ws.set_live_state(if black { "BLACK" } else if cleared { "SLIDE CLEARED" } else { "" }.into());
    let on = |v: &serde_json::Value| v.as_bool() == Some(true);
    let (lit_slide, lit_media) = layer_lights(&s, &pv, ch);
    ws.set_lit_slide(lit_slide);
    ws.set_lit_media(lit_media);
    ws.set_lit_audio(on(&s["lit"]["audio"]));
    ws.set_lit_black(black);

    // What's showing.
    let live_deck = s["src"].as_str().filter(|x| !x.is_empty()).and_then(|src| ui.native_deck(src).ok());
    let main_excluded = ch.is_none() && s["main_excluded"].as_bool() == Some(true);
    let (title, sub) = if let Some(name) = media_up.filter(|_| !main_excluded) {
        let video = churchshow::media::MediaKind::of_path(std::path::Path::new(&name)) == Some(churchshow::media::MediaKind::Video);
        (name, if video { "Video" } else { "Picture" }.to_string())
    } else if let Some(c) = ch {
        match c["at"].as_u64() {
            Some(n) => {
                let title = item_title(c);
                let own = if c["follow"].as_bool() == Some(true) { "" } else { " · own slides" };
                (if title.is_empty() { "Showing".into() } else { title }, format!("Slide {} of {}{own}", n + 1, c["count"].as_u64().unwrap_or(0)))
            }
            None => ("Nothing showing".into(), String::new()),
        }
    } else if main_excluded {
        let label = s["main_label"].as_str().unwrap_or_default();
        let mut parts = label.split(" · ");
        let first = parts.next().filter(|x| !x.is_empty()).unwrap_or("Unchanged").to_string();
        let rest: Vec<&str> = parts.collect();
        (first, format!("{} — “{}” went to other screens", rest.join(" · "), s["title"].as_str().unwrap_or_default()))
    } else {
        match s["at"].as_u64().filter(|_| s["count"].as_u64().unwrap_or(0) > 0) {
            Some(n) => {
                let title = item_title(&s);
                let group = live_deck.as_ref().and_then(|(_, _, sl)| sl.get(n as usize)).filter(|x| x.scene.is_some()).map(|x| x.group.clone()).filter(|g| !g.is_empty());
                (title, format!("Slide {} of {}{}", n + 1, s["count"].as_u64().unwrap_or(0), group.map(|g| format!(" · {g}")).unwrap_or_default()))
            }
            None => ("Nothing showing".into(), String::new()),
        }
    };
    ws.set_now_title(title.into());
    ws.set_now_sub(sub.into());

    // The media and audio that are up.
    let own = ch.filter(|c| pv == "main" || c["follow"].as_bool() != Some(true) || c["lane"].is_string());
    ws.set_media_name(media_box(&s, own).into());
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
    // Under its picture it says what it is, as Now does ("Revelation 3:14-22 (KJV)", then "Slide 9 of 9"), not its words again.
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
        let at = if nx["at_cleared"].as_bool() == Some(true) || nx["black"].as_bool() == Some(true) { i } else { i + 1 };
        let x = sl.get(at)?;
        let name = items.get(x.item).filter(|n| !n.is_empty()).unwrap_or(title);
        // Counted like Now's: over the whole service or presentation.
        let place = format!("Slide {} of {}", at + 1, sl.len());
        let place = if x.scene.is_some() && !x.group.is_empty() && x.group != *name { format!("{place} · {}", x.group) } else { place };
        Some((at, looks_like(x), crate::deck::own_name(sl, at).unwrap_or_else(|| name.clone()), place))
    });
    // The picture is drawn once per slide (and again when its words or background change), off the main thread.
    let look = if pv == "main" { String::new() } else { pv.clone() };
    let next_at = next.as_ref().map(|(at, text, ..)| (next_src.clone(), *at, text.clone(), look));
    let (next_name, next_place) = next.map(|x| (x.2, x.3)).unwrap_or_default();
    ws.set_next_text(next_name.into());
    ws.set_next_sub(next_place.into());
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

/// A screen's status in the screen menu. An NDI screen stays on the network without Present, but only a
/// blank picture goes out, so it isn't presenting (Multiview says the same).
fn screen_status(o: &serde_json::Value, presenting: bool) -> &'static str {
    let running = o["running"].as_bool() == Some(true);
    match (o["error"].is_null(), running && presenting) {
        (false, _) => "Not running",
        (true, true) => "Presenting",
        (true, false) if running && o["kind"] == "ndi" => "Not presenting (NDI sends a blank picture)",
        (true, false) => "Not presenting",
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
    fn next_is_drawn_again_when_only_the_background_changes() {
        use churchshow::media::{EndBehavior, MediaKind, MediaRef, ScaleMode};
        let plain = crate::deck::Slide { group: "Verse 2".into(), text: "Words".into(), notes: String::new(), uuid: "a".into(), group_color: None, scene: None, media: None, item: 0, transition: None, effect: None, source: "file:x".into(), team_item_id: None, service_item: None };
        let with = |name: &str| {
            let media = MediaRef { path: Some(name.into()), original: name.into(), kind: MediaKind::Image, scale: ScaleMode::Fit, end: EndBehavior::Stop, poster_time: 0.0, transition: None };
            crate::deck::Slide { media: Some(media), ..plain.clone() }
        };
        assert_eq!(super::looks_like(&plain), super::looks_like(&plain.clone()));
        assert_ne!(super::looks_like(&with("hills.jpg")), super::looks_like(&plain), "taken off");
        assert_ne!(super::looks_like(&with("hills.jpg")), super::looks_like(&with("sea.jpg")), "swapped");
    }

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
        let cleared = json!({"id": "stream", "follow": true, "held": true, "shown": 1, "cleared": true, "media": false});
        for screen in ["stream", "main"] {
            assert_eq!(super::layer_lights(&s, screen, Some(&cleared)), (false, false), "cleared by itself in Multiview");
        }
    }
}

#[cfg(test)]
mod media_tests {
    use serde_json::json;

    #[test]
    fn a_picture_or_video_up_alone_is_what_the_screen_shows() {
        let after_song = json!({"at": 1, "at_cleared": true, "black": false, "media": {"name": "Walk.mp4"}});
        assert_eq!(super::only_media(&after_song).as_deref(), Some("Walk.mp4"), "not the cleared song");
        assert_eq!(super::only_media(&json!({"at": null, "at_cleared": false, "media": true, "media_name": "Cross.jpg"})).as_deref(), Some("Cross.jpg"), "another screen");
        assert_eq!(super::only_media(&json!({"at": 1, "at_cleared": false, "media": {"name": "Walk.mp4"}})), None, "words over it: the slide counts");
        assert_eq!(super::only_media(&json!({"at": 1, "at_cleared": true, "media": null})), None, "all cleared");
        assert_eq!(super::only_media(&json!({"at": null, "media": false, "media_name": "Cross.jpg"})), None, "hidden with Clear media");
        assert_eq!(super::only_media(&json!({"at": null, "black": true, "media": {"name": "Walk.mp4"}})), None, "Black");
    }
}

#[cfg(test)]
mod lane_tests {
    use serde_json::json;

    #[test]
    fn a_lane_is_named_by_its_item_and_its_own_picture() {
        let lane = json!({"src": "lane:svc#pre@screen:left", "title": "Sunday", "items": ["Welcome"], "item": 0, "media": true, "media_name": "Welcome.jpg"});
        let main = json!({"media": {"name": "Main.jpg"}});
        assert_eq!(super::item_title(&lane), "Welcome", "not the service's name");
        let grouped = json!({"src": "op:svc", "title": "Sunday", "items": ["Welcome"], "item": 0, "own_name": "Second"});
        assert_eq!(super::item_title(&grouped), "Second", "a video in a group has its own name");
        assert_eq!(super::media_box(&main, Some(&lane)), "Welcome.jpg");
        assert_eq!(super::media_box(&main, Some(&json!({"media": false, "media_name": "Welcome.jpg"}))), "", "words only on the lane");
        assert_eq!(super::media_box(&main, None), "Main.jpg");
        assert_eq!(super::item_title(&json!({"src": "song:1", "title": "Amazing Grace", "items": ["1"], "item": 0})), "Amazing Grace");
    }
}

#[cfg(test)]
mod status_tests {
    #[test]
    fn ndi_on_the_network_without_present_is_not_presenting() {
        let o = |kind: &str, running: bool| serde_json::json!({"kind": kind, "running": running, "error": null});
        assert_eq!(super::screen_status(&o("ndi", true), false), "Not presenting (NDI sends a blank picture)");
        assert_eq!(super::screen_status(&o("ndi", true), true), "Presenting");
        assert_eq!(super::screen_status(&o("display", false), false), "Not presenting");
        assert_eq!(super::screen_status(&serde_json::json!({"kind": "ndi", "running": true, "error": "No NDI"}), true), "Not running");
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
