//! Listen in the native workspace: the live pane's Listen button (on/off, with a level light) and Settings → Listen
//! (where the sound comes from, a level meter, Record a test). Listening starts off every time Church Show opens.
//! With a speech model downloaded, it also hears the words and offers a "Next?" card: the next slide of what's on
//! screen, a song from the Lyrics library, or a passage. They go up by themselves unless
//! Settings → Listen → Change the screen by itself is off; then they're cards to click.

use super::{SettingsData, Workspace};
use crate::listen::{self, Listener};
use crate::proxy::Proxy;
use crate::speech::{self, Model};
use crate::{Cmd, Ev};
use churchshow::hear::{self, Guess, OnScreen};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Ui = Arc<crate::ui::Ui>;

/// The pref (this computer) holding the chosen source's id.
const PREF: &str = "listen_source";
/// The pref (this computer) holding the speech model picked ("fast" or "accurate").
const MODEL_PREF: &str = "listen_model";
/// The pref (this computer): "false" when Listen should only suggest, not move slides by itself.
const AUTO_PREF: &str = "listen_auto";
/// A card nobody acted on goes away after this long.
const CARD_SECS: u64 = 12;

/// What the hearing thread tells the window.
enum Heard {
    Offer { guess: Guess, label: String, song: Option<String> },
    Problem(String),
}

/// Listen's suggestions while it's on: the thread that hears, and what it knows about the screen.
struct Brain {
    offers: Receiver<Heard>,
    screen: Arc<Mutex<OnScreen>>,
    judge: Arc<Mutex<hear::Ears>>,
    started: Instant,
    /// The live source and slide the screen picture was made for, and the item's first slide in the show.
    place: (String, usize),
    first: usize,
    /// Milliseconds after `started` the speech engine last gave words (to notice if hearing stalls).
    last_words: Arc<AtomicU64>,
}

/// Hearing restarts by itself if there's sound but no words for this long.
const STALL_SECS: u64 = 8;

/// The card in the live pane.
struct Card {
    guess: Guess,
    label: String,
    song: Option<String>,
    /// For a slide: the source it belongs to and the show's index of that item's first slide.
    src: String,
    first: usize,
    at: Instant,
}

/// A model download running: progress (done, size), and the answer when it's finished.
struct Download {
    cancel: Arc<AtomicBool>,
    state: Arc<Mutex<(u64, u64, Option<Result<(), Option<String>>>)>>,
}

struct Ears {
    on: Option<Listener>,
    sources: Vec<listen::Source>,
    timer: slint::Timer,
    /// A smoothed level for the meters, so they fall gently.
    shown: f32,
    brain: Option<Brain>,
    card: Option<Card>,
    download: Option<Download>,
    ticks: u32,
    /// Move slides of the item on screen by itself (Settings → Listen).
    auto: bool,
}

thread_local! {
    static EARS: RefCell<Ears> = RefCell::new(Ears {
        on: None, sources: Vec::new(), timer: slint::Timer::default(), shown: 0.0, brain: None, card: None, download: None, ticks: 0, auto: true,
    });
}

fn auto(ui: &Ui) -> bool {
    ui.native_pref(AUTO_PREF).as_deref() != Some("false")
}

fn model(ui: &Ui) -> Model {
    Model::from_key(&ui.native_pref(MODEL_PREF).unwrap_or_default())
}

/// The source to use: the one picked before if it's still there, otherwise the first (on Windows the computer's
/// own sound comes first, the usual choice).
fn chosen(ui: &Ui, sources: &[listen::Source]) -> Option<usize> {
    let want = ui.native_pref(PREF).unwrap_or_default();
    sources.iter().position(|s| s.id == want).or((!sources.is_empty()).then_some(0))
}

/// Recordings go in the app folder, one file per test, named by date and time.
fn recording_path() -> std::path::PathBuf {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M");
    churchshow::platform::app_dir().join("Listen recordings").join(format!("Listen test {stamp}.wav"))
}

/// Fills Settings → Listen's list (called when Settings opens, and by Refresh).
fn fill_sources(ui: &Ui, ws: &Workspace) {
    let sources = listen::sources();
    let pick = chosen(ui, &sources);
    let names: Vec<SharedString> = sources.iter().map(|s| s.name.as_str().into()).collect();
    let g = ws.global::<SettingsData>();
    g.set_listen_sources(ModelRc::new(VecModel::from(names)));
    g.set_listen_source(pick.map_or(-1, |i| i as i32));
    EARS.with_borrow_mut(|e| e.sources = sources);
}

fn show(ws: &Workspace) {
    let failed = EARS.with_borrow_mut(|e| {
        let g = ws.global::<SettingsData>();
        let (on, level, note, rec): (bool, f32, Option<String>, Option<String>) = match &e.on {
            Some(l) => {
                let fresh = l.level();
                e.shown = fresh.max(e.shown * 0.8);
                let rec = l.recording().map(|_| {
                    let s = l.recorded_secs();
                    format!("Recording {}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                });
                (true, e.shown, l.failed(), rec)
            }
            None => {
                e.shown = 0.0;
                (false, 0.0, None, None)
            }
        };
        ws.set_listen_on(on);
        ws.set_listen_level(level);
        g.set_listen_on(on);
        g.set_listen_level(level);
        g.set_listen_recording(rec.unwrap_or_default().into());
        note
    });
    if let Some(note) = failed {
        // The source stopped working (unplugged, taken away): Listen turns itself off, keeps any recording, and
        // says why once. The show isn't touched.
        let saved = EARS.with_borrow_mut(|e| {
            e.timer.stop();
            e.on.take().and_then(|mut l| l.stop_recording().ok().flatten())
        });
        let kept = saved.map(|(p, lost)| format!(" {}", saved_note(&p, lost))).unwrap_or_default();
        ws.set_status(format!("{note}{kept}").into());
        show(ws);
    }
}

/// Turns listening on (with the chosen source) or off.
fn set_on(ui: &Ui, ws: &Workspace, proxy: &Proxy, on: bool) {
    let weak = ws.as_weak();
    // Ok(Some(..)): a recording was running and is saved now.
    let result = EARS.with_borrow_mut(|e| -> Result<Option<String>, String> {
        if !on {
            e.timer.stop();
            e.brain = None;
            e.card = None;
            return Ok(e.on.take().and_then(|mut l| l.stop_recording().map_err(|err| err.to_string()).transpose()).map(|r| match r {
                Ok((path, lost)) => saved_note(&path, lost),
                Err(err) => err,
            }));
        }
        if e.sources.is_empty() {
            e.sources = listen::sources();
        }
        let i = chosen(ui, &e.sources).ok_or("Church Show can't find a microphone or a sound output to listen to.")?;
        let l = Listener::start(&e.sources[i].id).map_err(|err| err.to_string())?;
        e.brain = model(ui).ready().then(|| think(ui, &l));
        e.auto = auto(ui);
        e.on = Some(l);
        let (ui, proxy) = (ui.clone(), proxy.clone());
        e.timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
            if let Some(ws) = weak.upgrade() {
                // A test that reached its time limit is finished and saved.
                let full = EARS.with_borrow(|e| e.on.as_ref().is_some_and(|l| l.recording_full()));
                if full {
                    stop_recording(&ws);
                }
                follow(&ui, &ws, &proxy);
                show(&ws);
            }
        });
        Ok(None)
    });
    let (thinking, moving) = EARS.with_borrow(|e| (e.brain.is_some(), e.auto));
    match result {
        Ok(saved) if !on => ws.set_status(format!("Stopped listening.{}", saved.map(|n| format!(" {n}")).unwrap_or_default()).into()),
        Ok(_) if thinking && moving => ws.set_status("Listening. Slides, songs and passages go up by themselves as Listen hears them.".into()),
        Ok(_) if thinking => ws.set_status("Listening. A “Next?” card appears under Listen when it hears what should come up; click Show to put it on.".into()),
        Ok(_) => ws.set_status("Listening without suggestions: download a speech model in Settings → Listen.".into()),
        Err(e) => ws.set_status(e.into()),
    }
    show_card(ws);
    show(ws);
}

/// Starts the hearing thread for `l`: the speech engine, every song in the library and the Bible Scripture uses.
fn think(ui: &Ui, l: &Listener) -> Brain {
    let (tx, rx) = sync_channel::<Vec<i16>>(64);
    l.hear_into(tx);
    let (out, offers) = sync_channel::<Heard>(16);
    let screen = Arc::new(Mutex::new(OnScreen::default()));
    let judge = Arc::new(Mutex::new(hear::Ears::default()));
    let started = Instant::now();
    let library = ui.native_all_songs().unwrap_or_default();
    let bible = super::assistant::default_bible(ui);
    let m = model(ui);
    let (sc, jd) = (screen.clone(), judge.clone());
    let last_words = Arc::new(AtomicU64::new(0));
    let lw = last_words.clone();
    let _ = std::thread::Builder::new().name("listen-hear".into()).spawn(move || {
        let engine = match speech::Engine::open(m) {
            Ok(e) => e,
            Err(e) => {
                let _ = out.send(Heard::Problem(e));
                return;
            }
        };
        let songs = hear::Songs::new(library.iter().map(hear::Song::from_library).collect());
        let verses = bible.and_then(|b| churchshow::bible::load(&b).ok()).map(|b| hear::Verses::new(&b));
        speech::hear_loop(engine, rx, |words| {
            lw.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
            let text = match words {
                Ok(t) => t,
                Err(e) => {
                    let _ = out.send(Heard::Problem(e));
                    return false;
                }
            };
            if std::env::var_os("OPENPRESENTER_LISTEN_LOG").is_some() {
                eprintln!("listen: {:.1}s heard {text:?}", started.elapsed().as_secs_f32());
            }
            let on = sc.lock().unwrap().clone();
            let Some(guess) = jd.lock().unwrap().hear(&text, started.elapsed().as_secs_f64(), &on, &songs, verses.as_ref()) else { return true };
            if std::env::var_os("OPENPRESENTER_LISTEN_LOG").is_some() {
                eprintln!("listen: guess {guess:?} (screen “{}” slide {} of {})", on.title, on.at, on.slides.len());
            }
            let (label, song) = match &guess {
                Guess::Slide(i) => (format!("{}: “{}…”", on.title, on.slides[*i].iter().take(6).cloned().collect::<Vec<_>>().join(" ")), None),
                Guess::Song { song, .. } => (songs.songs[*song].title.clone(), Some(songs.songs[*song].id.clone())),
                Guess::Passage(r) => (r.clone(), None),
            };
            out.send(Heard::Offer { guess, label, song }).is_ok()
        });
    });
    Brain { offers, screen, judge, started, place: (String::new(), usize::MAX), first: 0, last_words }
}

/// Keeps the hearing thread's picture of the screen current, takes its suggestions, and lets old cards go.
fn follow(ui: &Ui, ws: &Workspace, proxy: &Proxy) {
    let mut changed = false;
    // A song or passage Listen puts up by itself (after the borrow below ends).
    let mut act = false;
    let problem = EARS.with_borrow_mut(|e| {
        e.ticks = e.ticks.wrapping_add(1);
        // Sound but no words for a while (the hearing thread stopped): start hearing again. The show isn't touched.
        let stalled = e.brain.as_ref().is_some_and(|b| {
            let now = b.started.elapsed().as_millis() as u64;
            let last = b.last_words.load(Ordering::Relaxed);
            e.shown > 0.05 && now > (STALL_SECS + 4) * 1000 && now.saturating_sub(last) > STALL_SECS * 1000
        });
        if stalled && let Some(l) = e.on.as_ref() {
            eprintln!("warning: Listen heard sound but no words for {STALL_SECS} s; hearing again");
            e.brain = Some(think(ui, l));
        }
        let Some(b) = e.brain.as_mut() else { return None };
        if e.ticks % 3 == 0 || b.place.1 == usize::MAX {
            let place = ui.native_live_place();
            if place != b.place {
                let (on, first) = on_screen(ui, &place.0, place.1);
                *b.screen.lock().unwrap() = on;
                b.place = place;
                b.first = first;
            }
        }
        let mut problem = None;
        while let Ok(h) = b.offers.try_recv() {
            match h {
                Heard::Offer { guess: Guess::Slide(i), .. } if e.auto => {
                    // Another slide of the item on screen: moved straight away, unless the show moved since Listen
                    // last looked at it (then the guess was about a slide that's gone).
                    if ui.native_live_place() == b.place {
                        let _ = proxy.send_event(Ev::Cmd(Cmd::Go(b.first + i)));
                        b.place.1 = usize::MAX; // looked at again on the next tick
                    }
                    if e.card.as_ref().is_some_and(|c| matches!(c.guess, Guess::Slide(_))) {
                        e.card = None;
                        changed = true;
                    }
                }
                Heard::Offer { guess, label, song } => {
                    e.card = Some(Card { guess, label, song, src: b.place.0.clone(), first: b.first, at: Instant::now() });
                    changed = true;
                    act = e.auto;
                }
                Heard::Problem(p) => problem = Some(p),
            }
        }
        if e.card.as_ref().is_some_and(|c| c.at.elapsed() > Duration::from_secs(CARD_SECS)) {
            let c = e.card.take().unwrap();
            b.judge.lock().unwrap().quiet(c.guess, b.started.elapsed().as_secs_f64());
            changed = true;
        }
        problem
    });
    if let Some(p) = problem {
        // The engine couldn't start or stopped: Listen keeps hearing (and recording) without suggestions.
        EARS.with_borrow_mut(|e| e.brain = None);
        ws.set_status(p.into());
    }
    if act {
        take_card(ui, ws, proxy);
    } else if changed {
        show_card(ws);
    }
}

/// The item on Main as Listen compares it: its title, the words of its slides, the one showing; and the show's
/// index of its first slide.
fn on_screen(ui: &Ui, src: &str, index: usize) -> (OnScreen, usize) {
    let Some((_, items, slides)) = (!src.is_empty()).then(|| ui.native_deck(src).ok()).flatten() else { return (OnScreen::default(), 0) };
    let Some(cur) = slides.get(index) else { return (OnScreen::default(), 0) };
    let first = slides.iter().position(|s| s.item == cur.item).unwrap_or(index);
    let of_item: Vec<Vec<String>> = slides.iter().skip(first).take_while(|s| s.item == cur.item).map(|s| hear::words(&s.text)).collect();
    let title = items.get(cur.item).cloned().unwrap_or_default();
    (OnScreen { title, slides: of_item, at: index - first, service: items.clone() }, first)
}

fn show_card(ws: &Workspace) {
    let (text, icon) = EARS.with_borrow(|e| match &e.card {
        Some(c) => (c.label.clone(), match c.guess { Guess::Passage(_) => "menu_book", _ => "music_note" }),
        None => (String::new(), "music_note"),
    });
    ws.set_listen_card(text.into());
    ws.set_listen_card_icon(icon.into());
}

/// Show on the card: puts its slide, song or passage on the screens.
fn take_card(ui: &Ui, ws: &Workspace, proxy: &Proxy) {
    let Some(c) = EARS.with_borrow_mut(|e| e.card.take()) else { return };
    EARS.with_borrow(|e| {
        if let Some(b) = &e.brain {
            b.judge.lock().unwrap().quiet(c.guess.clone(), b.started.elapsed().as_secs_f64());
        }
    });
    show_card(ws);
    let (live, _) = ui.native_live_place();
    let done: Result<String, String> = match &c.guess {
        Guess::Slide(i) if live == c.src => {
            let _ = proxy.send_event(Ev::Cmd(Cmd::Go(c.first + i)));
            Ok(String::new())
        }
        Guess::Slide(_) => Err("The show moved on, so that suggestion no longer fits.".into()),
        Guess::Song { slide, .. } => song_live(ui, proxy, &live, &c, *slide),
        Guess::Passage(r) => match super::assistant::default_bible(ui) {
            None => Err("Install a Bible in Scripture first.".into()),
            Some(b) => super::assistant::passage_src(ui, &b, r).map(|(name, src)| {
                let _ = proxy.send_event(Ev::SendLive(src));
                format!("{name} is live. Resume service brings the service back.")
            }),
        },
    };
    match done {
        Ok(s) if s.is_empty() => {}
        Ok(s) | Err(s) => ws.set_status(s.into()),
    }
}

/// A song from the card: its slide in the service on Main when the service has it, otherwise the song on its own
/// (like Send to live).
fn song_live(ui: &Ui, proxy: &Proxy, live: &str, c: &Card, slide: usize) -> Result<String, String> {
    if let Some((_, items, slides)) = (!live.is_empty()).then(|| ui.native_deck(live).ok()).flatten()
        && let Some(item) = items.iter().position(|n| n.eq_ignore_ascii_case(&c.label))
        && let Some(first) = slides.iter().position(|s| s.item == item)
    {
        let count = slides.iter().skip(first).take_while(|s| s.item == item).count();
        let _ = proxy.send_event(Ev::Cmd(Cmd::Go(first + slide.min(count.saturating_sub(1)))));
        return Ok(String::new());
    }
    let id = c.song.as_deref().unwrap_or_default();
    let song = ui.native_songs(&c.label).ok().and_then(|v| v.into_iter().find(|s| s.id == id)).ok_or("That song isn't in the Lyrics library any more.")?;
    let src = super::assistant::song_src(ui, song)?;
    let _ = proxy.send_event(Ev::SendLive(src));
    Ok(format!("{} is live. Resume service brings the service back.", c.label))
}

fn close_card(ws: &Workspace) {
    EARS.with_borrow_mut(|e| {
        if let (Some(c), Some(b)) = (e.card.take(), &e.brain) {
            b.judge.lock().unwrap().quiet(c.guess, b.started.elapsed().as_secs_f64());
        }
    });
    show_card(ws);
}

/// Settings → Listen's speech model row: the choices, which is picked, and whether it's here.
fn show_models(ui: &Ui, ws: &Workspace) {
    let g = ws.global::<SettingsData>();
    let m = model(ui);
    g.set_listen_models(ModelRc::new(VecModel::from(Model::ALL.iter().map(|m| SharedString::from(m.label())).collect::<Vec<_>>())));
    g.set_listen_model(Model::ALL.iter().position(|x| *x == m).unwrap_or(0) as i32);
    g.set_listen_model_ready(m.ready());
    g.set_listen_auto(auto(ui));
    let note = EARS.with_borrow(|e| {
        e.download.as_ref().map(|d| {
            let (done, size, _) = *d.state.lock().unwrap();
            format!("Downloading… {} of {} MB", done >> 20, size.max(1) >> 20)
        })
    });
    g.set_listen_downloading(note.is_some());
    g.set_listen_model_note(note.unwrap_or_else(|| if m.ready() { "Downloaded. Turn Listen on to get suggestions.".into() } else { String::new() }).into());
}

/// Download (or Stop) in Settings → Listen.
fn download(ui: &Ui, ws: &Workspace) {
    if let Some(d) = EARS.with_borrow_mut(|e| e.download.take()) {
        d.cancel.store(true, Ordering::Relaxed);
        show_models(ui, ws);
        return;
    }
    let m = model(ui);
    let cancel = Arc::new(AtomicBool::new(false));
    let state = Arc::new(Mutex::new((0u64, 0u64, None)));
    let (c, st) = (cancel.clone(), state.clone());
    let _ = std::thread::Builder::new().name("listen-model".into()).spawn(move || {
        let r = m.download(&|done, size| *st.lock().unwrap() = (done, size, None), &c).map(|_| ());
        st.lock().unwrap().2 = Some(r);
    });
    EARS.with_borrow_mut(|e| e.download = Some(Download { cancel, state }));
    // Progress, then the answer.
    let (ui, weak) = (ui.clone(), ws.as_weak());
    let timer = Rc::new(slint::Timer::default());
    let t = timer.clone();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(ws) = weak.upgrade() else { return t.stop() };
        let done = EARS.with_borrow_mut(|e| {
            let finished = e.download.as_ref().map(|d| d.state.lock().unwrap().2.clone());
            match finished {
                Some(Some(r)) => {
                    e.download = None;
                    Some(Some(r))
                }
                Some(None) => None,
                None => Some(None), // stopped
            }
        });
        show_models(&ui, &ws);
        if let Some(r) = done {
            t.stop();
            match r {
                Some(Ok(())) => ws.set_status("The speech model is downloaded. Turn Listen on to get suggestions.".into()),
                Some(Err(Some(e))) => ws.set_status(e.into()),
                _ => {}
            }
        }
    });
}

/// "Saved “Listen test 2026-12-11 10.30.wav”." (and whether sound was lost because the computer was busy).
fn saved_note(path: &std::path::Path, lost: bool) -> String {
    let name = churchshow::media::file_name(path);
    if lost { format!("Saved “{name}”. The computer was busy, so a few moments of sound are missing.") } else { format!("Saved “{name}”.") }
}

fn stop_recording(ws: &Workspace) {
    let done = EARS.with_borrow_mut(|e| e.on.as_mut().map(|l| l.stop_recording()));
    let msg = match done {
        Some(Ok(Some((path, lost)))) => saved_note(&path, lost),
        Some(Err(e)) => e.to_string(),
        _ => return,
    };
    ws.set_status(msg.into());
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, proxy: &Proxy) {
    let g = ws.global::<SettingsData>();
    show_models(ui, ws);
    {
        let (ui, weak, proxy) = (ui.clone(), ws.as_weak(), proxy.clone());
        ws.on_listen_card_show(move || {
            if let Some(ws) = weak.upgrade() {
                take_card(&ui, &ws, &proxy);
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_listen_card_close(move || {
            if let Some(ws) = weak.upgrade() {
                close_card(&ws);
            }
        });
    }
    {
        let ui = ui.clone();
        g.on_listen_auto_set(move |on| {
            ui.native_set_pref(AUTO_PREF, if on { "true" } else { "false" });
            EARS.with_borrow_mut(|e| e.auto = on);
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_listen_download(move || {
            if let Some(ws) = weak.upgrade() {
                download(&ui, &ws);
            }
        });
    }
    {
        let (ui, weak, proxy) = (ui.clone(), ws.as_weak(), proxy.clone());
        g.on_listen_model_pick(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(m) = Model::ALL.get(i as usize) else { return };
            if EARS.with_borrow(|e| e.download.is_some()) {
                return;
            }
            ui.native_set_pref(MODEL_PREF, m.key());
            show_models(&ui, &ws);
            // Listening already: hear with the new model straight away.
            if EARS.with_borrow(|e| e.on.is_some()) {
                stop_recording(&ws);
                set_on(&ui, &ws, &proxy, false);
                set_on(&ui, &ws, &proxy, true);
            }
        });
    }
    {
        let (ui, weak, proxy) = (ui.clone(), ws.as_weak(), proxy.clone());
        ws.on_listen_toggle(move || {
            let Some(ws) = weak.upgrade() else { return };
            let on = EARS.with_borrow(|e| e.on.is_some());
            set_on(&ui, &ws, &proxy, !on);
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_listen_refresh(move || {
            if let Some(ws) = weak.upgrade() {
                fill_sources(&ui, &ws);
            }
        });
    }
    {
        let (ui, weak, proxy) = (ui.clone(), ws.as_weak(), proxy.clone());
        g.on_listen_pick(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let id = EARS.with_borrow(|e| e.sources.get(i as usize).map(|s| s.id.clone()));
            let Some(id) = id else { return };
            ui.native_set_pref(PREF, &id);
            // Listening already: switch to the new source straight away (a recording stops and is saved).
            if EARS.with_borrow(|e| e.on.is_some()) {
                stop_recording(&ws);
                set_on(&ui, &ws, &proxy, false);
                set_on(&ui, &ws, &proxy, true);
            }
        });
    }
    {
        let (ui, weak, proxy) = (ui.clone(), ws.as_weak(), proxy.clone());
        g.on_listen_record(move || {
            let Some(ws) = weak.upgrade() else { return };
            if EARS.with_borrow(|e| e.on.as_ref().is_some_and(|l| l.recording().is_some())) {
                stop_recording(&ws);
                show(&ws);
                return;
            }
            if EARS.with_borrow(|e| e.on.is_none()) {
                set_on(&ui, &ws, &proxy, true);
            }
            let path = recording_path();
            let started = EARS.with_borrow_mut(|e| e.on.as_mut().map(|l| l.record(&path)));
            match started {
                Some(Ok(())) => ws.set_status("Recording a Listen test. Click Stop recording when you're done (it stops by itself after 3 hours).".into()),
                Some(Err(e)) => ws.set_status(e.to_string().into()),
                None => {}
            }
            show(&ws);
        });
    }
    g.on_listen_reveal(move || {
        let dir = churchshow::platform::app_dir().join("Listen recordings");
        let _ = std::fs::create_dir_all(&dir);
        churchshow::platform::reveal(&dir);
    });
    // Hidden (SettingsData.listen-feature): no sound devices to list.
    if !ws.global::<SettingsData>().get_listen_feature() {
        return;
    }
    // The sound devices are listed a moment after the window is up, so a slow sound driver never delays opening.
    let (ui, weak) = (ui.clone(), ws.as_weak());
    slint::Timer::single_shot(std::time::Duration::from_secs(3), move || {
        if let Some(ws) = weak.upgrade() {
            fill_sources(&ui, &ws);
        }
    });
}
