// Windows: a normal app with no console window (output goes to the log file instead).
#![cfg_attr(windows, windows_subsystem = "windows")]
//! present                                   opens the workspace (library, slides, media, audio)
//! present <file.bcog> [options]             …with that presentation, output already on
//! options: [--start N] [--screen N] [--windowed] [--no-control] [--download-media] [--list-screens]
//!          [--remote [PORT]]   phone remote + browser stage display (default port 1025)
//!          [--remote-pin PIN]   controls always need a PIN (random 6 digits unless set)
//!          [--stage] [--stage-screen N]   native stage display window (windowed, or fullscreen on display N)
//!          [--transition SECONDS]   default dissolve when a slide/cue doesn't set one (0.5; 0 = cut)
//!
//! The **workspace** window is the operator's view (a web page served from this
//! process, shown in a system web view): library and playlists, the slides of what's
//! selected, live preview with controls, media and audio bins, and the Present
//! button that puts the audience **output** on screen (fullscreen on the last
//! display, or a window when there's only one). Output has two layers, like
//! Media under the slide. A cue's media stays up until replaced.
//!
//! Keys (in either window):
//!   → ↓ Space PageDown  next slide         ← ↑ PageUp  previous slide
//!   Home / End          first / last        1–9         jump to slide
//!   ] / [               next / previous playlist item
//!   C                   clear slide (toggle) M          clear media
//!   P                   pause/play video    R           restart video
//!   A                   stop audio
//!   B                   black (toggle)      Esc         clear all
//!   F                   toggle output fullscreen        Q quit

// What the app writes goes to its log file: each line starts with the date and time.
// While presenting it goes in the service log too.
#[allow(unused_macros)]
macro_rules! println {
    ($($t:tt)*) => {{
        let line = format!($($t)*);
        std::println!("{} {line}", churchshow::platform::log_time());
        crate::servicelog::note(&line);
    }};
}
#[allow(unused_macros)]
macro_rules! eprintln {
    ($($t:tt)*) => {{
        let line = format!($($t)*);
        std::eprintln!("{} {line}", churchshow::platform::log_time());
        crate::servicelog::note(&line);
    }};
}

mod alerts;
mod assistant;
mod cover;
mod readiness;
mod quickactions;
mod livesession;
mod onecopy;
mod safestart;
mod applanes;
mod apploops;
mod vmix;
mod appvmix;
mod channel;
mod deck;
mod lanes;
mod loops;
mod layers;
mod lanelist;
mod ndi;
mod lan;
mod localserver;
mod menu;
mod oplist;
mod countdown;
mod triviasound;
mod proxy;
mod qr;
#[cfg(feature = "native-workspace")]
mod listen;
#[cfg(feature = "native-workspace")]
mod speech;
#[cfg(feature = "native-workspace")]
mod native;
mod open_files;
mod remote;
mod phones;
mod routes;
mod project;
mod recovery;
mod settings;
mod stage;
mod terminate;
mod account;
mod keychain;
mod connection;
mod known;
mod librarysync;
mod filesync;
mod servicelog;
mod servicesections;
mod triviagames;
mod sharedsync;
mod triviastore;
mod signal;
#[cfg(test)]
mod standin;
mod sync_client;
mod syncserver;
mod versions;
mod teams;
mod thiscomputer;
mod team_live;
mod ui;
mod updates;
mod web;

use deck::Slide;
use settings::MAIN_SCREEN;
use churchshow::media::{self, EndBehavior, MediaKind, MediaRef};
use churchshow::media::ScaleMode;
use churchshow::render::{Image, PxRect, Renderer, fit_rect, slide_area};
use churchshow::rtf::Rgba;
use std::cell::Cell;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

#[cfg(any(target_os = "macos", windows))]
use churchshow::video::VideoPlayer;


/// OPENPRESENTER_TIMING=1: logs when each screen shows a change (ms after it was asked for).
static CHANGE_AT: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// Logs work the window waited for that took over a quarter second, so a slow computer's log says which step it was.
/// OPENPRESENTER_STALLS=1 (for measuring): over 8 ms.
pub(crate) fn slow(what: &str, t: Instant) {
    if is_slow(t) {
        eprintln!("slow: {what} {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    }
}

pub(crate) fn is_slow(t: Instant) -> bool {
    let limit = if std::env::var_os("OPENPRESENTER_STALLS").is_some() { 8 } else { 250 };
    t.elapsed() > Duration::from_millis(limit)
}

/// The steps of a drop, so a slow one's log says where all of its time went (window thread only).
pub(crate) mod trail {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    type Steps = (Instant, Vec<(&'static str, Duration)>);
    thread_local! {
        static STEPS: RefCell<Option<Steps>> = const { RefCell::new(None) };
    }

    pub(crate) fn start() {
        STEPS.with(|s| *s.borrow_mut() = Some((Instant::now(), Vec::new())));
    }

    /// The time since the last mark went to `what`. Does nothing outside a drop.
    pub(crate) fn mark(what: &'static str) {
        STEPS.with(|s| {
            if let Some((last, steps)) = s.borrow_mut().as_mut() {
                let now = Instant::now();
                steps.push((what, now - *last));
                *last = now;
            }
        });
    }

    /// Ends the drop: its steps in order, when it was slow.
    pub(crate) fn end(slow: bool) {
        mark("the rest");
        if let Some((_, steps)) = STEPS.with(|s| s.borrow_mut().take()).filter(|_| slow) {
            eprintln!("slow: drop steps: {}", line(&steps));
        }
    }

    /// Steps of 10 ms and up by name, and the others together, so the numbers add up to the whole drop.
    fn line(steps: &[(&'static str, Duration)]) -> String {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let (long, short): (Vec<_>, Vec<_>) = steps.iter().partition(|(_, d)| d.as_millis() >= 10);
        let mut out: Vec<String> = long.iter().map(|(n, d)| format!("{n} {:.0} ms", ms(*d))).collect();
        out.push(format!("{} short steps {:.0} ms", short.len(), ms(short.iter().map(|(_, d)| *d).sum())));
        out.join(", ")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_slow_drops_steps_add_up() {
            let ms = Duration::from_millis;
            assert_eq!(line(&[("reading", ms(3)), ("saving", ms(3400)), ("showing", ms(4)), ("saving", ms(12))]),
                "saving 3400 ms, saving 12 ms, 2 short steps 7 ms");
        }
    }
}

fn timing(what: &str) {
    if std::env::var_os("OPENPRESENTER_TIMING").is_none() {
        return;
    }
    if what == "change" {
        *CHANGE_AT.lock().unwrap() = Some(Instant::now());
        eprintln!("timing: change");
        return;
    }
    if let Some(t) = *CHANGE_AT.lock().unwrap() {
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        if ms < 1500.0 {
            eprintln!("timing: {what} {ms:.0} ms");
        }
    }
}

/// How long Fade out takes on the audio playing.
const AUDIO_FADE_SECS: f32 = 3.0;

/// How long one refresh of the audience screen lasts, in microseconds (60 Hz until a screen says
/// otherwise). Fades step by whole refreshes, so each frame on screen moves on by the same amount.
static FRAME_US: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(16_667);

fn frame_secs() -> f32 {
    FRAME_US.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1_000_000.0
}

/// A fade's progress (0 → 1) at the next refresh, in whole refreshes since `start`.
pub(crate) fn fade_progress(start: Instant, dur: f32) -> f32 {
    if dur <= 0.0 {
        return 1.0;
    }
    let step = frame_secs();
    let frames = (start.elapsed().as_secs_f32() / step).ceil();
    (frames * step / dur).min(1.0)
}

/// Time until the next refresh boundary of a fade that began at `start`.
pub(crate) fn until_next_frame(start: Instant) -> Duration {
    let step = frame_secs();
    let e = start.elapsed().as_secs_f32();
    let next = ((e / step).floor() + 1.0) * step;
    Duration::from_secs_f32((next - e).max(0.002))
}

/// A running crossfade.
#[derive(Clone, Copy)]
struct Fade {
    start: Instant,
    dur: f32,
}

impl Fade {
    fn new(dur: f32) -> Option<Fade> {
        (dur > 0.0).then(|| Fade { start: Instant::now(), dur })
    }
    /// Progress 0 → 1, stepped by whole refreshes of the audience screen.
    fn t(&self) -> f32 {
        fade_progress(self.start, self.dur)
    }
    fn done(&self) -> bool {
        self.t() >= 1.0
    }
}

/// What's on the media layer.
struct MediaLayer {
    /// The file's name, as people know it.
    label: String,
    r: MediaRef,
    image: Option<Arc<Image>>,
    #[cfg(any(target_os = "macos", windows))]
    video: Option<VideoPlayer>,
    /// Bumped whenever the picture changes (new video frame), to invalidate the composite.
    generation: u64,
}

impl MediaLayer {
    fn picture(&self) -> Option<&Image> {
        #[cfg(any(target_os = "macos", windows))]
        if let Some(v) = &self.video {
            return v.frame();
        }
        self.image.as_deref()
    }

    fn name(&self) -> String {
        self.label.clone()
    }
}

/// Everything the main loop is asked to do, from the workspace, the remote or keys.
pub enum Ev {
    Cmd(Cmd),
    /// The Remote moved to a new address (the computer joined another network): its address and QR code follow.
    RemoteMoved(String),
    /// A phone with the PIN asks to control the show: the operator allows it or not (`phones::with(|p| p.answer(..))`).
    PhoneAsk { id: String, name: String },
    /// Make a presentation or playlist the live one and show slide `slide`.
    Open { src: String, slide: usize },
    /// Show verses now without adding them anywhere; the show goes back to where it was after.
    SendLive(String),
    /// Back to where the show was before Send to live.
    Resume,
    /// Put a file from a media/audio bin on.
    Media { path: PathBuf, kind: MediaKind },
    /// Audience output on/off (the Present button).
    Output(bool),
    Stage(bool),
    /// Start the phone remote (stays on until quit).
    Remote,
    /// A presentation was saved from Edit mode: reload it if it's live.
    Reload(String),
    /// A presentation was removed from the library: if it's live, it leaves the screens.
    Removed(String),
    ProjectTitle(String),
    #[cfg(target_os = "macos")]
    ProjectDialog { name: Option<String>, extension: String, reply: std::sync::mpsc::SyncSender<Result<Option<PathBuf>, String>> },
    ProjectOpened,
    /// Settings were changed in the workspace.
    Settings,
    /// A menu bar pick (item id).
    Menu(String),
    /// The workspace page's answer to a quit request (true = go ahead).
    QuitDecision(bool),
    /// The page got the quit request and is asking.
    QuitSeen,
    /// Screen routing for presentations/playlist items changed.
    Routes,
    /// The changes from here on are an Undo or Redo (true), until the end of it (false).
    Undoing(bool),
    TeamChanged,
    PersonalLibraryChanged,
    TeamApplyLive,
    /// An AI assistant changed a service: the lists are filled again and the status line says what changed.
    AssistantChanged(String),
    /// Church Show was started again: this window comes to the front.
    ComeForward,
    /// After a safe start: the operator turned on what was left off.
    SafeStartResume,
    /// Open a playlist and show item `item` (from another computer on the network).
    OpenItem { src: String, item: usize },
    /// Show a source on an output that has its own slides.
    ChannelOpen { id: String, src: String, slide: usize },
    ChannelCmd { id: String, cmd: Cmd },
    /// The update checker has news for the workspace.
    Update,
    /// An alert goes up on these screens ("main" or a screen's id); `seconds` 0 = until cleared.
    Alert { text: String, screens: Vec<String>, seconds: u32 },
    AlertClear,
    /// Testing: save the Stage screen's picture as a PNG.
    SnapStage(PathBuf),
    /// A message on the Stage screen only; `seconds` 0 = until cleared.
    StageMessage { text: String, seconds: u32 },
    StageMessageClear,
    /// One screen goes back to showing Main (ending its lane).
    ScreenMain(String),
    /// One screen is cleared (ending its lane).
    ScreenClear(String),
    /// The operator started presenting with this service open: its lanes start with its first
    /// section if nothing of it is on Main yet (the service's id).
    ServiceLive(String),
    /// The operator started this section's lanes by hand (service id, section key), for a
    /// section with nothing of its own to show on Main.
    LaneSection { list: String, key: String },
    /// The operator clicked tile `item` of lane `lane` in section `key` of service `list` while presenting.
    LanePlay { list: String, key: String, lane: String, item: usize, slide: usize },
    /// Show Main (`clear` false) or Clear on a lane's tab: the lane stops on all its screens.
    LaneStop { lane: String, clear: bool },
    /// Clear slide or Clear media on a lane's tab: that lane's screens only (again: brings it back).
    LaneClear { lane: String, media: bool },
    RecheckLanes,
}

/// A running extra output.
enum ExtraKind {
    Window(Output),
    Ndi(ndi::Sender),
}

struct Extra {
    cfg: settings::OutputCfg,
    kind: ExtraKind,
}

/// Operator commands, from keys, the workspace or the remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cmd {
    Next,
    Prev,
    Go(usize),
    GoItem(usize),
    NextItem,
    PrevItem,
    ClearAll,
    ToggleClearSlide,
    /// Clears the slide (never brings it back, unlike ToggleClearSlide).
    ClearSlide,
    ClearMedia,
    /// Takes the picture or video away (never brings one back, unlike ClearMedia).
    HideMedia,
    ClearAudio,
    /// Pauses the audio playing, or plays it on.
    ToggleAudioPause,
    /// Turns the audio playing down to nothing over a few seconds, then stops it.
    FadeOutAudio,
    ToggleBlack,
    TogglePause,
    RestartVideo,
    /// Moves the video to this point, in thousandths of its length.
    SeekVideo(u16),
    /// The video's loudness, 0–100 (of the app's volume in Settings).
    SetVideoLevel(u8),
    /// Mutes the video playing, or turns its sound back on.
    ToggleVideoMute,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SlideKey {
    index: usize,
    w: u32,
    h: u32,
    /// A picture or video is up under it (the slide's own colour background steps aside).
    over_media: bool,
}

/// A slide drawn over a picture or video on the media layer: a colour or gradient background (a
/// template's, or an imported slide's black) would hide the media, so it isn't drawn and the words go
/// over the media. A picture background the slide was given stays.
pub(crate) fn over_media(sc: &churchshow::scene::Scene, media_up: bool) -> std::borrow::Cow<'_, churchshow::scene::Scene> {
    use churchshow::scene::Paint;
    if media_up && matches!(sc.background, Some(Paint::Color(_) | Paint::Gradient(_))) {
        let mut sc = sc.clone();
        sc.background = None;
        std::borrow::Cow::Owned(sc)
    } else {
        std::borrow::Cow::Borrowed(sc)
    }
}

struct Output {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
}

pub struct App {
    /// Source of the live deck (see deck.rs), "" when nothing is loaded.
    src: String,
    settings: Arc<std::sync::Mutex<settings::Settings>>,
    /// Display names, for Settings.
    screens: Vec<String>,
    menu: Option<muda::Menu>,
    lan: Arc<lan::Lan>,
    /// `dns-sd` advertising this computer to the mobile app.
    bonjour: Option<std::process::Child>,
    /// Outputs with their own slides.
    channels: Vec<channel::Channel>,
    /// What each screen's lane is doing (see lanes.rs, applanes.rs).
    lanes: lanes::Lanes,
    /// The service countdown was on Main at the last second.
    countdown_up: bool,
    /// The Loop section going round on Main (see loops.rs, apploops.rs).
    looping: Option<loops::Loop>,
    /// Where Main was when the lanes and the loop were last worked out: (live deck, its version, slide, presenting).
    lane_sig: Option<(String, u64, usize, bool)>,
    /// The lanes are worked out again on the next pass without Main having moved (a lane, the
    /// screens or the running section changed).
    lane_recheck: bool,
    /// The section whose lanes run: (service id, section key). It follows Main's slide when
    /// Main moves within the service, and can be set without Main (see `Ev::ServiceLive`).
    lane_section: Option<(String, String)>,
    /// What vMix was last told (see appvmix.rs).
    vmix: appvmix::Follow,
    /// The lanes each screen should be on for the section that is up.
    lane_plans: std::collections::BTreeMap<String, lanes::Plan>,
    /// The alert on screen, and the words on Main (when Main is one of its screens).
    alert: Option<alerts::Live>,
    main_alert: Option<String>,
    /// The stage message up (never on any other screen).
    stage_msg: Option<alerts::StageMessage>,
    /// Per live-deck item: "Don't show on stage".
    item_nostage: Vec<bool>,
    extras: Vec<Extra>,
    /// Output id → why it isn't running (e.g. NDI not installed).
    output_errors: std::collections::HashMap<String, String>,
    extras_dirty: Cell<bool>,
    last_extras: Instant,
    /// With other screens open, Main is drawn in the same pass as them (so they change
    /// together); this says Main needs a new frame in that pass.
    main_dirty: Cell<bool>,
    /// The main screen's lane picture last shown (its channel's `frame_seq`).
    main_lane_seq: u64,
    /// A change: draw the other screens now, not at the next ~30 fps tick.
    extras_now: Cell<bool>,
    /// The live deck's slides before Main's look (other screens apply their own).
    raw_slides: Vec<Slide>,
    /// Bumped whenever the live deck's slides change.
    deck_gen: u64,
    /// When the Stage button last brought the stage window to the front.
    /// Main screen shows pictures/video.
    main_media: bool,
    /// Testing: no workspace window (server only).
    no_window: bool,
    /// Main's last picture while the live presentation goes to other screens only.
    main_hold: Option<Arc<Image>>,
    /// Main's most recent picture (to hold when the next presentation skips Main).
    last_main_frame: Option<Arc<Image>>,
    /// What Main shows ("Title · slide N"), kept while other screens change.
    main_label: String,
    /// When each screen that isn't open was last drawn (for its preview).
    chan_drawn: std::collections::HashMap<String, Instant>,
    /// The frame (Channel::frame_seq) each screen last sent out.
    chan_sent: std::collections::HashMap<String, u64>,
    /// The presentation (and playlist item) Main is showing.
    main_src: (String, usize),
    /// An unplanned verse sent to live (Send to live): its source, and where the show was (source,
    /// slide). Next on its last slide, or Resume service, goes back to the slide after that one.
    unplanned: Option<(String, String, usize)>,
    /// What the Media button (or Clear all) hid, so clicking it again brings it back.
    media_hidden: Option<MediaLayer>,
    /// The live deck is being read again in place (a setting or an edit saved): no transition, Black stays,
    /// and a picture or video that's up (or hidden) stays as it is unless the slide's media changed.
    reloading: bool,
    /// The changes being read come from Undo or Redo.
    undoing: bool,
    /// Show state last pushed to the screens (deck, (shown, cleared, black, index)).
    last_synced: (u64, (Option<usize>, bool, bool, usize, Option<String>)),
    /// main_window as last applied.
    last_windowed: bool,
    /// Per live-deck item: which screens it goes to (None = all).
    item_routes: Vec<Option<Vec<String>>>,
    /// A quit request waiting on the page: when it was made, and whether the page has it.
    quit_asked: Option<(Instant, bool)>,
    /// macOS was told the app may quit and is about to end it: nothing more is done
    /// (a file dialog's modal loop would let the reply run inside winit's handler).
    terminating: bool,
    /// The live item isn't routed to the main screen.
    main_excluded: bool,
    /// Last menu action for the workspace page: (sequence, id).
    action: (u64, String),
    proxy: crate::proxy::Proxy,
    /// The native (Slint) workspace is showing instead of the web one.
    native: bool,
    ui: Option<Arc<ui::Ui>>,
    workspace: Option<web::WebWindow>,
    /// Bumped when a presentation is saved, so the workspace reloads slides.
    edits: u64,
    /// Output wanted on (Present).
    output_on: bool,
    displays: usize,
    preview_dirty: Cell<bool>,
    last_preview: Instant,
    /// When the main screen's lane picture last went to the live preview (it shows that, not Main, while the
    /// main screen plays its own lane).
    last_main_lane_preview: Option<Instant>,
    remote_port: u16,
    remote_pin: Option<String>,
    /// (url, pin) once the remote is running.
    remote_info: Option<(String, Option<String>)>,
    /// The remote's address (and PIN) as a QR code (SVG).
    remote_qr: Option<String>,
    audio_name: Option<String>,
    title: String,
    /// Playlist item names (one entry when presenting a single file).
    items: Vec<String>,
    slides: Vec<Slide>,
    index: usize,
    /// The slide whose scene is on the slide layer.
    shown: Option<usize>,
    slide_cleared: bool,
    /// Goes up with each Next or Previous, so the workspace scrolls to the slide.
    steps: u64,
    black: bool,
    paused: bool,
    /// The video is paused only because nothing shows it (not presenting); presenting plays it again.
    held: bool,
    media: Option<MediaLayer>,
    #[cfg(any(target_os = "macos", windows))]
    audio: Option<VideoPlayer>,
    #[cfg(any(target_os = "macos", windows))]
    audio_path: Option<PathBuf>,
    audio_paused: bool,
    /// The live pane's video volume, 0.0–1.0 of the app's volume (stays for every video until changed).
    video_level: f32,
    /// The video playing is muted (a new video starts with its sound on).
    video_muted: bool,
    /// When Fade out was pressed on the audio playing.
    audio_fade: Option<Instant>,
    screen: Option<usize>,
    windowed: bool,
    renderer: Renderer,
    output: Option<Output>,
    slide_layer: Option<(SlideKey, Image)>,
    start: usize,
    /// Debug: save output (and control) PNGs at 3s and 15s after launch, then quit.
    snapshot: Option<(std::path::PathBuf, Instant, u32)>,
    /// Composite cache key: (slide key or none, media generation, black).
    /// None key = mid-transition frame (never reused).
    composed: Option<(Option<(Option<SlideKey>, Option<u64>, bool, Option<(u8, i64)>, Option<u32>, Option<String>)>, Arc<Image>)>,
    default_transition: f32,
    /// Slide layer being faded out, and the fade.
    slide_prev: Option<Image>,
    slide_fade: Option<Fade>,
    /// How the slide now coming in arrives, and over how long.
    slide_effect: churchshow::render::Transition,
    /// Video-style trivia on screen: its clock (and the slide moves on by itself).
    trivia: Option<TriviaClock>,
    /// Its tick or chime playing.
    #[cfg(any(target_os = "macos", windows))]
    trivia_sound: Option<VideoPlayer>,
    slide_dur: f32,
    /// Media picture being faded from, and the fade.
    media_prev: Option<(Arc<Image>, ScaleMode)>,
    media_fade: Option<Fade>,
    /// Black level when the current black fade started.
    black_from: f32,
    black_fade: Option<Fade>,
    /// Network remote state (when --remote).
    shared: Option<Arc<remote::Shared>>,
    pin_required: bool,
    /// Native stage window request: None = off, Some(None) = windowed, Some(Some(n)) = fullscreen on display n.
    stage_on: Option<Option<usize>>,
    stage: Option<stage::Stage>,
    last_stage_frame: Option<Image>,
    last_tick_second: i64,
    /// For the service log: how the main screen keeps up, and what was last written about the screens.
    frames: servicelog::Frames,
    logged: Option<String>,
    last_publish: Instant,
}

impl App {
    fn refresh_displays(&mut self, el: &ActiveEventLoop) {
        let monitors: Vec<_> = el.available_monitors().collect();
        // Fades step once per refresh of the audience screen (else the main display; 60 Hz if unknown).
        let screen = self.output.as_ref().and_then(|o| o.window.current_monitor()).or_else(|| el.primary_monitor());
        let hz = screen.and_then(|m| m.refresh_rate_millihertz()).map_or(60.0, |mhz| mhz as f32 / 1000.0).clamp(24.0, 240.0);
        FRAME_US.store((1_000_000.0 / hz).round() as u32, std::sync::atomic::Ordering::Relaxed);
        let screens: Vec<_> = monitors.iter().enumerate().map(|(i, monitor)| {
            let size = monitor.size();
            format!("Display {} · {} ({}×{})", i + 1, monitor.name().unwrap_or_else(|| "Monitor".into()), size.width, size.height)
        }).collect();
        let stage_size = self.stage.as_ref().map(|stage| {
            let size = stage.window.inner_size();
            (size.width, size.height)
        });
        crate::teams::rehearsal_displays(monitors.iter().map(|monitor| {
            let size = monitor.size();
            (size.width, size.height)
        }).collect(), stage_size);
        if self.screens != screens {
            self.displays = screens.len();
            self.screens = screens;
            self.publish();
        }
    }

    /// The display the output covers: the one chosen, by default the last (usually the projector); one that
    /// isn't there any more falls back to the main display.
    fn output_monitor(&self, el: &ActiveEventLoop) -> Option<winit::monitor::MonitorHandle> {
        match self.screen {
            Some(n) => el.available_monitors().nth(n),
            None => el.available_monitors().last(),
        }
        .or_else(|| el.primary_monitor())
        .or_else(|| el.available_monitors().next())
    }

    /// One-line status (printed on changes and shown in the control window).
    fn status(&self) -> String {
        let media = self.media.as_ref().map(|m| format!("  media: {}", m.name())).unwrap_or_default();
        if self.black {
            return "[black]".into();
        }
        if self.place_cleared() {
            return format!("[slide cleared]{media}");
        }
        let Some(s) = self.slides.get(self.index) else { return String::new() };
        let item = if self.items.len() > 1 {
            format!("{}/{} {} — ", s.item + 1, self.items.len(), self.items[s.item])
        } else {
            String::new()
        };
        format!("{item}slide {}/{}  [{}]{media}", self.index + 1, self.slides.len(), s.group)
    }

    fn announce(&self) {
        println!("{}", self.status());
    }

    /// Puts a cue's media on the media layer (replacing what was there).
    /// Takes the picture/video off screen but keeps it (a video pauses), for the Media button.
    fn hide_media(&mut self) {
        if let Some(m) = self.media.take() {
            #[cfg(any(target_os = "macos", windows))]
            if let Some(v) = &m.video {
                v.set_paused(true);
            }
            self.media_hidden = Some(m);
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn stop_audio(&mut self) {
        self.audio = None;
        self.audio_name = None;
        self.audio_path = None;
        self.audio_paused = false;
        self.audio_fade = None;
    }

    fn trigger_media(&mut self, r: MediaRef) {
        self.media_hidden = None;
        let Some(path) = r.path.clone() else {
            // An action with no file at all (empty placeholder) is silently ignored.
            if !r.original.is_empty() {
                eprintln!("warning: media not found: {}", r.original);
            }
            return;
        };
        // Re-triggering the same still image is a no-op.
        if let Some(cur) = &self.media
            && cur.r.path.as_ref() == Some(&path) && r.kind == MediaKind::Image
        {
            return;
        }
        let generation = self.media.as_ref().map_or(0, |m| m.generation + 1);
        if r.kind != MediaKind::Audio {
            self.begin_media_fade(r.transition.unwrap_or(self.default_transition));
        }
        match r.kind {
            MediaKind::Image => {
                let image = self.renderer.images.get(&path);
                self.media = Some(MediaLayer {
                    label: teams::media_name(&path),
                    r,
                    image,
                    #[cfg(any(target_os = "macos", windows))]
                    video: None,
                    generation,
                });
            }
            MediaKind::Video | MediaKind::Audio => {
                #[cfg(any(target_os = "macos", windows))]
                {
                    match VideoPlayer::open(&path, r.end == EndBehavior::Loop) {
                        Ok(v) => {
                            self.paused = false;
                            // Audio cues go on their own layer and play alongside the picture.
                            if r.kind == MediaKind::Audio {
                                v.set_volume(self.app_volume());
                                self.audio = Some(v);
                                self.audio_paused = false;
                                self.audio_fade = None;
                                self.audio_path = Some(path.clone());
                                self.audio_name = Path::new(&teams::media_name(&path)).file_stem().map(|n| n.to_string_lossy().into_owned());
                                return;
                            }
                            self.video_muted = false;
                            v.set_volume(self.video_gain());
                            // Loop Options → Videos start: When I press Play. It goes up on its first frame, paused.
                            if self.settings.lock().unwrap().video_waits {
                                v.set_paused(true);
                                self.paused = true;
                            }
                            self.media = Some(MediaLayer { label: teams::media_name(&path), r, image: None, video: Some(v), generation });
                            self.held = false;
                            self.hold_video();
                        }
                        Err(e) => eprintln!("warning: can't play {}: {e}", path.display()),
                    }
                }
                #[cfg(not(any(target_os = "macos", windows)))]
                eprintln!("warning: video playback is only implemented on macOS and Windows: {}", path.display());
            }
        }
    }

    fn go(&mut self, index: usize) {
        self.go_with(index, true, false)
    }

    fn go_with(&mut self, index: usize, fade: bool, preserve_black: bool) {
        if self.slides.is_empty() {
            return;
        }
        timing("change");
        self.index = index.min(self.slides.len() - 1);
        // Pictures and video on Main follow the main screen's look.
        self.main_media = self.settings.lock().unwrap().look_for(MAIN_SCREEN).media;
        if self.slides[self.index].scene.is_some() {
            let new_visible = Some(self.index);
            if fade && self.visible_slide() != new_visible {
                let s = &self.slides[self.index];
                let dur = s.transition.unwrap_or(self.default_transition);
                self.slide_effect = s.effect.unwrap_or_else(crate::settings::default_effect);
                self.begin_slide_fade(dur);
            }
            self.shown = Some(self.index);
            self.slide_cleared = false;
        } else if let Some(m) = self.raw_slides.get(self.index).and_then(|s| s.media.as_ref()) {
            let visual = m.kind != MediaKind::Audio && m.path.is_some();
            // The last slide's words don't stay over it.
            if visual && self.shown.is_some() {
                self.take_words_down(fade);
            }
        }
        if !preserve_black && self.black {
            self.begin_black_fade();
            for c in &mut self.channels {
                c.set_black(false);
            }
            self.black = false;
        }
        self.update_main_excluded();
        if !self.main_excluded {
            self.main_label = format!("{} · slide {} of {}", self.title, self.index + 1, self.slides.len());
            self.main_src = (self.src.clone(), self.slides[self.index].item);
        }
        // From the unstyled deck: Main's look only hides media on Main (other screens may show it).
        if let Some(m) = self.raw_slides.get(self.index).and_then(|s| s.media.clone()) {
            // Read again in place: the same picture or video (up, or hidden with Media) keeps going.
            let same = |l: &Option<MediaLayer>| l.as_ref().is_some_and(|l| l.r.path == m.path);
            if !(self.reloading && (same(&self.media) || same(&self.media_hidden))) {
                self.trigger_media(m);
            }
        }
        if !self.reloading {
            self.trivia_follow();
        }
        self.announce();
        self.redraw_all();
    }

    /// A video-style trivia slide came up: its clock starts (think time on a question,
    /// answer time on an answer).
    fn trivia_follow(&mut self) {
        let i = self.index;
        self.trivia = self.raw_slides.get(i).and_then(|s| {
            let spec = deck::video_trivia(s, &self.src)?;
            let ask = s.group != "Answer";
            let secs = spec.secs(s) as f32;
            Some(TriviaClock { index: i, start: Instant::now(), secs, ask, theme: spec.theme, sound: spec.sound, ticked: None })
        });
        // The answer comes in with a chime (while presenting).
        if self.trivia.as_ref().is_some_and(|t| t.sound && !t.ask) {
            self.play_trivia_sound(triviasound::Sound::Chime);
        }
    }

    /// Plays a trivia sound at the app's volume (only while presenting).
    fn play_trivia_sound(&mut self, s: triviasound::Sound) {
        if self.output.is_none() {
            return;
        }
        #[cfg(any(target_os = "macos", windows))]
        if let Some(path) = triviasound::path(s) {
            match VideoPlayer::open(&path, false) {
                Ok(v) => {
                    v.set_volume(self.app_volume());
                    self.trivia_sound = Some(v);
                }
                Err(e) => eprintln!("warning: can't play the trivia sound: {e}"),
            }
        }
    }

    /// Time's up on a video-style trivia slide: on to the next one of the same trivia
    /// (only while presenting; past its last answer a Loop section takes over).
    fn trivia_tick(&mut self) {
        // A tick in each of the last three seconds of a question.
        let tick = self.trivia.as_mut().and_then(|t| {
            let left = (t.secs - t.start.elapsed().as_secs_f32()).ceil() as i64;
            (t.sound && t.ask && (1..=3).contains(&left) && t.ticked != Some(left)).then(|| t.ticked = Some(left))
        });
        if tick.is_some() {
            self.play_trivia_sound(triviasound::Sound::Tick);
        }
        let Some(t) = &self.trivia else { return };
        // Taken down (Clear Media, Clear all): its clock stops, so the next question doesn't come back up.
        if self.slide_cleared || self.shown != Some(t.index) {
            self.trivia = None;
            return;
        }
        if self.output.is_none() || t.index != self.index || t.start.elapsed().as_secs_f32() < t.secs {
            return;
        }
        let next = self.index + 1;
        let same = self.slides.get(next).zip(self.slides.get(self.index)).is_some_and(|(a, b)| a.item == b.item);
        self.trivia = None;
        if same {
            self.go(next);
            self.publish();
        }
    }

    /// Back from an unplanned verse to the slide after the one the show was on.
    /// One step: the service opens straight on the next slide (one transition; the slide it was on, and its media,
    /// don't flash up first). If the service can't be opened (removed meanwhile), the verse stays and Resume stays offered.
    fn resume(&mut self) {
        let Some((verse, src, at)) = self.unplanned.take() else { return };
        self.open_src(&src, at + 1);
        if self.src != src {
            self.unplanned = Some((verse, src, at));
        }
    }

    fn first_slide_of_item(&self, item: usize) -> Option<usize> {
        self.slides.iter().position(|s| s.item == item)
    }

    pub fn cmd(&mut self, c: Cmd) {
        self.cmd_inner(c);
        self.publish();
    }

    fn cmd_inner(&mut self, c: Cmd) {
        let last = self.slides.len().saturating_sub(1);
        if matches!(c, Cmd::Next | Cmd::Prev | Cmd::NextItem | Cmd::PrevItem) {
            self.steps += 1;
        }
        let showing = !self.place_cleared() && !self.black;
        match c {
            Cmd::Next if showing && self.index >= last && self.unplanned.as_ref().is_some_and(|u| u.0 == self.src) => self.resume(),
            Cmd::Next => self.go(if showing { (self.index + 1).min(last) } else { self.index }),
            Cmd::Prev => self.go(if showing { self.index.saturating_sub(1) } else { self.index }),
            Cmd::Go(i) => self.go(i),
            Cmd::GoItem(i) => {
                if let Some(s) = self.first_slide_of_item(i) {
                    self.go(s);
                }
            }
            Cmd::NextItem | Cmd::PrevItem => {
                let Some(cur) = self.slides.get(self.index).map(|s| s.item) else { return };
                let target = if c == Cmd::NextItem { cur.checked_add(1) } else { cur.checked_sub(1) };
                if let Some(s) = target.and_then(|t| self.first_slide_of_item(t)) {
                    self.go(s);
                }
            }
            Cmd::ClearAll => {
                if self.visible_slide().is_some() {
                    self.slide_effect = Default::default();
                    self.begin_slide_fade(self.default_transition);
                }
                self.slide_cleared = true;
                self.begin_media_fade(self.default_transition);
                self.hide_media();
                // Every screen, including ones holding another presentation.
                self.main_hold = None;
                self.composed = None;
                // Clear all ends every lane too (none starts again until a section gives a screen another).
                self.lanes.end_all(&self.lane_plans);
                for c in &mut self.channels {
                    c.cmd(Cmd::ClearAll, &mut self.renderer);
                }
                #[cfg(any(target_os = "macos", windows))]
                {
                    self.stop_audio();
                }
                self.changed();
            }
            Cmd::ClearSlide => {
                // Video-style trivia counts as media: Clear Media takes it down, not Clear Slide.
                if self.shown.is_some() && !self.slide_cleared && !self.shown_is_trivia() {
                    self.slide_effect = Default::default();
                    self.begin_slide_fade(self.default_transition);
                    self.slide_cleared = true;
                    self.changed();
                }
                self.lane_slides_cleared(true);
            }
            Cmd::ToggleClearSlide => {
                if self.shown_is_trivia() {
                    // Trivia counts as media on Main, but the lanes' slides still come off and back.
                    let up = self.lane_slide_up();
                    self.lane_slides_cleared(up);
                    return;
                }
                if self.shown.is_none() {
                    // Nothing up yet: show the current slide. A picture or video item up on its own has no slide
                    // to bring back, and going to it again would restart a video.
                    if self.slides.get(self.index).is_some_and(|s| s.scene.is_some()) {
                        self.go(self.index);
                    }
                    return;
                }
                self.slide_effect = Default::default();
                self.begin_slide_fade(self.default_transition);
                self.slide_cleared = !self.slide_cleared;
                self.changed();
                // The lane screens follow: their slides come off with Main's and come back with it.
                self.lane_slides_cleared(self.slide_cleared);
            }
            Cmd::HideMedia => {
                if self.media.is_some() {
                    self.begin_media_fade(self.default_transition);
                    self.hide_media();
                }
            }
            Cmd::ClearMedia if self.trivia_up() => {
                // Video-style trivia counts as media: it goes, with any picture or video under it.
                self.slide_effect = Default::default();
                self.begin_slide_fade(self.default_transition);
                self.slide_cleared = true;
                if self.media.is_some() {
                    self.begin_media_fade(self.default_transition);
                    self.hide_media();
                }
                self.changed();
            }
            Cmd::ClearMedia => {
                // Hide the picture/video, or bring back what was hidden. Lane screens playing their
                // own lane hide (or bring back) theirs with Main's.
                self.begin_media_fade(self.default_transition);
                let slide_media = self.shown.and_then(|i| self.slides.get(i)).is_some_and(|s| s.media.is_some());
                // With nothing of Main's to hide or bring back, the lanes decide: any hidden come back.
                let lane_hidden = self.channels.iter().any(|c| self.lanes.has(&c.id) && c.media_hidden());
                let hiding = self.media.is_some() || (self.media_hidden.is_none() && !slide_media && !lane_hidden);
                for i in 0..self.channels.len() {
                    if self.lanes.has(&self.channels[i].id) && (hiding || self.channels[i].media_hidden()) {
                        let c = if hiding { Cmd::HideMedia } else { Cmd::ClearMedia };
                        self.channels[i].cmd(c, &mut self.renderer);
                    }
                }
                if self.media.is_some() {
                    self.hide_media();
                } else if let Some(m) = self.media_hidden.take() {
                    #[cfg(any(target_os = "macos", windows))]
                    if let Some(v) = &m.video {
                        v.set_paused(self.paused);
                    }
                    self.media = Some(m);
                    self.held = false;
                    self.hold_video();
                } else if let Some(r) = self.shown.and_then(|i| self.slides.get(i)).and_then(|s| s.media.clone()) {
                    self.trigger_media(r);
                }
                self.changed();
            }
            Cmd::ClearAudio => {
                #[cfg(any(target_os = "macos", windows))]
                if self.audio.is_some() {
                    self.stop_audio();
                    println!("[audio cleared]");
                    self.redraw_all();
                }
            }
            Cmd::ToggleAudioPause => {
                #[cfg(any(target_os = "macos", windows))]
                if let Some(a) = &self.audio
                    && self.audio_fade.is_none()
                {
                    self.audio_paused = !self.audio_paused;
                    a.set_paused(self.audio_paused);
                    self.changed();
                }
            }
            Cmd::FadeOutAudio => {
                #[cfg(any(target_os = "macos", windows))]
                if self.audio.is_some() && self.audio_fade.is_none() {
                    if self.audio_paused {
                        self.stop_audio();
                    } else {
                        self.audio_fade = Some(Instant::now());
                    }
                    self.changed();
                }
            }
            Cmd::ToggleBlack => {
                self.begin_black_fade();
                self.black = !self.black;
                // Black means every screen, including ones holding another presentation.
                for i in 0..self.channels.len() {
                    if !self.routed(&self.channels[i].id) || self.lanes.has(&self.channels[i].id) {
                        self.channels[i].set_black(self.black);
                    }
                }
                self.changed();
            }
            Cmd::TogglePause => {
                #[cfg(any(target_os = "macos", windows))]
                if let Some(v) = self.media.as_ref().and_then(|m| m.video.as_ref()) {
                    self.paused = !self.paused;
                    self.held = false;
                    v.set_paused(self.paused);
                    // Play while not presenting waits for Present.
                    self.hold_video();
                    println!("{}", if self.paused { "[paused]" } else { "[playing]" });
                    self.redraw_all();
                }
            }
            Cmd::SeekVideo(at) => {
                #[cfg(any(target_os = "macos", windows))]
                if let Some(v) = self.media.as_mut().and_then(|m| m.video.as_mut())
                    && let (_, Some(dur)) = v.timing()
                {
                    v.seek(dur * f64::from(at.min(1000)) / 1000.0);
                }
                self.redraw_all();
            }
            Cmd::SetVideoLevel(level) => {
                let level = f32::from(level.min(100)) / 100.0;
                // Dragging the bar sends one of these per mouse move; only a new level is news.
                if level == self.video_level {
                    return;
                }
                self.video_level = level;
                self.apply_video_gain();
                self.changed();
            }
            Cmd::ToggleVideoMute => {
                self.video_muted = !self.video_muted;
                self.apply_video_gain();
                self.changed();
            }
            Cmd::RestartVideo => {
                #[cfg(any(target_os = "macos", windows))]
                if let Some(v) = self.media.as_mut().and_then(|m| m.video.as_mut()) {
                    v.restart();
                    self.paused = false;
                    self.held = false;
                }
                self.hold_video();
            }
        }
    }

    fn changed(&self) {
        self.announce();
        self.redraw_all();
    }

    /// Main and other screens are both up: they're drawn and shown together.
    fn joint(&self) -> bool {
        self.output.is_some() && !self.extras.is_empty()
    }

    /// Main needs a new frame: on its own, or in the next joint pass.
    fn redraw_main(&self) {
        if self.joint() {
            self.main_dirty.set(true);
            self.extras_dirty.set(true);
        } else if let Some(o) = &self.output {
            o.window.request_redraw();
        }
    }

    fn redraw_all(&self) {
        self.redraw_main();
        self.extras_now.set(true);
        if let Some(st) = &self.stage {
            st.window.request_redraw();
        }
        self.preview_dirty.set(true);
        self.extras_dirty.set(true);
        self.publish();
    }

    fn video_timing(&self) -> Option<(f64, Option<f64>)> {
        #[cfg(any(target_os = "macos", windows))]
        return self.media.as_ref().and_then(|m| m.video.as_ref()).map(|v| v.timing());
        #[cfg(not(any(target_os = "macos", windows)))]
        None
    }

    /// Audio is up and moving: playing, or fading out (its place and the fade need ticks).
    fn audio_running(&self) -> bool {
        self.audio_playing() && !self.audio_paused
    }

    fn audio_playing(&self) -> bool {
        #[cfg(any(target_os = "macos", windows))]
        return self.audio.is_some();
        #[cfg(not(any(target_os = "macos", windows)))]
        false
    }

    /// Live state for the workspace page.
    fn ui_state(&self) -> serde_json::Value {
        let timing = self.video_timing();
        let mut v = serde_json::json!({
            "src": self.src,
            "title": self.title,
            "items": self.items,
            "count": self.slides.len(),
            "index": self.index,
            "item": self.slides.get(self.index).map(|s| s.item),
            "shown": self.shown,
            "cleared": self.slide_cleared,
            "lit": self.lit(),
            "black": self.black,
            "media": self.media.as_ref().map(|m| serde_json::json!({ "name": m.name(), "kind": churchshow::doc::kind_name(m.r.kind) })),
            "media_hidden": self.media_hidden.as_ref().map(|m| m.name()),
            "audio": self.audio_name,
            "paused": self.paused,
            "video": timing.map(|(pos, dur)| serde_json::json!({ "pos": pos, "dur": dur })),
            "output": self.output.is_some(),
            "stage": self.stage.is_some(),
            "stage_content": self.stage.is_some() && self.stage_view().has_content(),
            "displays": self.displays,
            "screens": self.screens,
            "remote": self.remote_info.as_ref().map(|(url, pin)| serde_json::json!({ "url": url, "pin": pin, "qr": self.remote_qr })),
            "mobile": self.bonjour.is_some(),
            "channels": self.channels.iter().filter(|c| c.id != MAIN_SCREEN).map(|c| {
                let mut s = c.state();
                // On a lane: what it is (items, or blank) so the live list can say so.
                if let Some((_, blank)) = self.lanes.running(&c.id) {
                    s["lane"] = if blank { "blank" } else { "items" }.into();
                }
                s["alert"] = c.alert().into();
                s["lane_now"] = self.lane_now(&c.id);
                s
            }).collect::<Vec<_>>(),
            // The main screen's own state while it plays a lane or was cleared by itself ("held"): the live preview's
            // labels say that, not Main's.
            "main_channel": self.main_screen_apart().map(|c| c.state()),
            // The main screen on a lane: "blank", or the lane item it shows.
            "main_lane": self.lanes.running(MAIN_SCREEN).and_then(|(_, blank)| {
                if blank {
                    return Some("blank".to_string());
                }
                let c = self.channels.iter().find(|c| c.id == MAIN_SCREEN)?;
                let s = c.state();
                Some(s["items"].as_array().and_then(|a| a.get(s["item"].as_u64().unwrap_or(0) as usize)).and_then(|v| v.as_str()).unwrap_or_default().to_string())
            }),
            "main_lane_now": self.lane_now(MAIN_SCREEN),
            "alert": self.alert.as_ref().map(|a| serde_json::json!({ "text": a.text, "screens": a.screens })),
            "main_alert": self.main_alert,
            "stage_message": self.stage_msg.as_ref().map(|m| m.text.clone()),
            "countdown": crate::countdown::text(),
            "outputs": self.settings.lock().unwrap().outputs.iter().map(|o| serde_json::json!({
                "id": o.id, "name": o.name, "color": o.color, "kind": o.kind, "own": o.own, "enabled": o.enabled,
                "running": self.extras.iter().any(|e| e.cfg.id == o.id),
                "error": self.output_errors.get(&o.id),
            })).collect::<Vec<_>>(),
            "ndi": ndi::status().is_ok(),
            "edits": self.edits,
            "action": { "seq": self.action.0, "name": self.action.1 },
            "main_excluded": self.main_excluded,
            "trivia_up": self.trivia_up(),
            "up": self.on_air(),
            "main_label": self.main_label,
            "on_screens": self.on_screens(),
            "main_window": self.settings.lock().unwrap().main_window,
            "status": self.status(),
        });
        // The slide the show is on, also when it's only a picture, and whether that one is cleared.
        v["at"] = self.place().into();
        v["at_cleared"] = self.place_cleared().into();
        v["own_name"] = self.place().and_then(|i| deck::own_name(&self.raw_slides, i)).into();
        // The audio playing: paused, fading out, and its place (kept apart: one json! this big hits the macro's depth).
        v["video_sound"] = serde_json::json!({ "level": (self.video_level * 100.0).round() as u8, "muted": self.video_muted });
        v["audio_state"] = serde_json::json!({
            "paused": self.audio_paused,
            "fading": self.audio_fade.is_some(),
            "time": self.audio_timing().map(|(pos, dur)| serde_json::json!({ "pos": pos, "dur": dur })),
        });
        v
    }

    /// Pushes live state to the workspace and network clients.
    fn publish(&self) {
        // Noted for picking up after an unexpected close (cheap when nothing changed).
        livesession::note(&self.src, &self.title, self.index, self.output.is_some());
        if let Some(ui) = &self.ui {
            ui.publish(self.ui_state());
        }
        let Some(shared) = &self.shared else { return };
        let timing = self.video_timing();
        shared.publish(remote::Live {
            version: 0,
            slides_version: 0,
            title: self.title.clone(),
            src: self.src.clone(),
            items: self.items.clone(),
            index: self.index,
            item: self.slides.get(self.index).map(|s| s.item),
            shown: self.shown,
            next: self.next_index(),
            slide_cleared: self.slide_cleared,
            black: self.black,
            media: self.media.as_ref().map(|m| m.name()),
            media_is_video: self.media.as_ref().is_some_and(|m| m.r.kind == MediaKind::Video),
            audio: self.audio_playing(),
            lit: self.lit(),
            paused: self.paused,
            video_position: timing.map(|t| t.0),
            video_duration: timing.and_then(|t| t.1),
            status: self.status(),
            pin_required: self.pin_required,
            stage_message: self.stage_msg.as_ref().map(|m| m.text.clone()),
            nostage_items: self.item_nostage.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i).collect(),
        });
    }

    /// The slide Next puts up: the one after this one, or this one again after clearing.
    fn next_index(&self) -> usize {
        if self.place_cleared() || self.black { self.index } else { self.index + 1 }
    }

    fn stage_view(&self) -> stage::StageView {
        let showing = !self.black && !self.slide_cleared;
        let cur = self.shown.filter(|_| showing).and_then(|i| self.slides.get(i));
        // An item marked "Don't show on stage" leaves its words off the Stage screen.
        let hidden = |s: &Slide| self.item_nostage.get(s.item).copied().unwrap_or(false);
        let cur = cur.filter(|s| !hidden(s));
        let next = self.slides.get(self.next_index()).filter(|s| !hidden(s)).map(|s| s.text.clone()).unwrap_or_default();
        let item = self
            .slides
            .get(self.index)
            .filter(|_| self.items.len() > 1)
            .map(|s| format!("{} · ", self.items[s.item]))
            .unwrap_or_default();
        let info = if self.black {
            "BLACK".to_string()
        } else {
            match self.place().filter(|i| !self.place_cleared() && self.slides.get(*i).is_some_and(|s| !hidden(s))) {
                Some(i) => {
                    let group = cur.filter(|_| self.shown == Some(i)).map(|c| c.group.as_str()).unwrap_or_default();
                    format!("{item}{}/{}  {group}", i + 1, self.slides.len()).trim_end().to_string()
                }
                None => format!("{item}CLEAR"),
            }
        };
        let timer = self.video_timing().and_then(|(pos, dur)| {
            let left = (dur? - pos).max(0.0).round() as u64;
            Some(format!("-{}:{:02}", left / 60, left % 60))
        });
        // A Loop section's countdown to the service when no video is counting down.
        let timer = timer.or_else(crate::countdown::text);
        stage::StageView {
            current: cur.map(|c| c.text.clone()).unwrap_or_default(),
            next,
            notes: cur.map(|c| c.notes.clone()).unwrap_or_default(),
            info,
            timer,
            message: self.stage_msg.as_ref().map(|m| m.text.clone()),
        }
    }

    fn paint_stage(&mut self) {
        let Some(mut st) = self.stage.take() else { return };
        let v = self.stage_view();
        self.last_stage_frame = st.paint(&v, &mut self.renderer);
        // Multiview's Stage tile shows the same picture.
        if let (Some(ui), Some(frame)) = (&self.ui, &self.last_stage_frame) {
            ui.set_channel_preview(crate::settings::STAGE_PREVIEW, frame);
        }
        self.stage = Some(st);
    }

    /// Updates the composited output frame for the given output size.
    fn compose(&mut self, width: u32, height: u32) {
        if self.main_excluded {
            // The live item goes to other screens only: Main keeps its last picture.
            let mut out = Image::filled(width, height, 0xff00_0000);
            let k = 1.0 - self.black_level();
            if let Some(h) = self.main_hold.as_ref().filter(|_| k > 0.0) {
                let area = PxRect::new(0.0, 0.0, width as f32, height as f32);
                out.draw_image(h, fit_rect(h.width as f32, h.height as f32, area, ScaleMode::Fit), area, k);
            }
            if let Some(a) = &self.main_alert {
                alerts::draw_bar(&mut self.renderer, &mut out, a);
            }
            self.composed = Some((None, Arc::new(out)));
            return;
        }
        // A slide still up from an item that isn't Main's (e.g. under a media cue) stays off Main.
        let main_shown = self.shown.filter(|i| self.slides.get(*i).is_some_and(|s| self.item_routed(s.item, MAIN_SCREEN)));
        let shown_scene = main_shown.and_then(|i| self.slides[i].scene.as_ref());
        let (sw, sh) = shown_scene.map_or((1920.0, 1080.0), |s| (s.width, s.height));
        let media_up = self.main_media && self.media.as_ref().is_some_and(|m| m.picture().is_some());
        let slide_key = main_shown.filter(|_| !self.slide_cleared && shown_scene.is_some()).map(|index| SlideKey { index, w: width, h: height, over_media: media_up });
        if let Some(k) = slide_key
            && self.slide_layer.as_ref().map(|(sk, _)| *sk) != Some(k)
            && let Some(sc) = self.slides[k.index].scene.as_ref()
        {
            let layer = self.renderer.render_slide(&over_media(sc, k.over_media), k.w, k.h);
            self.slide_layer = Some((k, layer));
        }
        let media_gen = self.media.as_ref().filter(|m| m.picture().is_some()).map(|m| m.generation);
        let animating = self.animating();
        let countdown = crate::countdown::now().filter(|c| c.1 != crate::countdown::ITEM || !self.slide_cleared);
        // The countdown is part of the picture: it's drawn again when its second changes.
        // Video-style trivia moves (a drifting glow, the timer bar): about 15 pictures a second.
        let trivia = self.trivia.as_ref().filter(|t| Some(t.index) == main_shown && !self.slide_cleared).map(|t| (t.start.elapsed().as_secs_f32(), t.secs, t.ask, t.theme));
        let tkey = trivia.map(|t| (t.0 * 15.0) as u32);
        let ckey = (!animating).then_some((slide_key, media_gen, self.black, countdown.as_ref().map(|c| (c.1, c.2)), tkey, self.main_alert.clone()));
        let fresh = ckey.is_some()
            && self.composed.as_ref().is_some_and(|(k, img)| *k == ckey && img.width == width && img.height == height);
        if fresh {
            return;
        }
        let mut out = Image::filled(width, height, 0xff00_0000);
        let black = self.black_level();
        if black < 1.0 {
            let (area, _) = slide_area(sw, sh, width, height);
            // Media: the new picture fades in over a frozen copy of the old one.
            let tm = churchshow::render::smooth(self.media_fade.map_or(1.0, |f| f.t()));
            let current = self.media.as_ref().filter(|_| self.main_media).and_then(|m| m.picture().map(|p| (p, m.r.scale)));
            if tm < 1.0 && self.main_media
                && let Some((prev, mode)) = &self.media_prev
            {
                // Replaced: hold the old frame under the incoming one. Cleared: fade it out.
                let k = if current.is_some() { 1.0 } else { 1.0 - tm };
                let dst = fit_rect(prev.width as f32, prev.height as f32, area, *mode);
                out.draw_image(prev, dst, area, k);
            }
            if let Some((pic, mode)) = current {
                let dst = fit_rect(pic.width as f32, pic.height as f32, area, mode);
                out.draw_image(pic, dst, area, tm);
            }
            // Slide layer: the old slide gives way to the new one (the media underneath keeps going).
            let ts = self.slide_fade.map_or(1.0, |f| f.t());
            let prev = self.slide_prev.as_ref().filter(|p| ts < 1.0 && p.width == width && p.height == height);
            let layer = slide_key.and(self.slide_layer.as_ref().map(|(_, l)| l));
            out.draw_transition(prev, layer, self.slide_effect, ts);
        }
        if let Some((elapsed, secs, ask, theme)) = trivia.filter(|_| black < 1.0) {
            let (area, _) = slide_area(sw, sh, width, height);
            draw_trivia_motion(&mut self.renderer, &mut out, area, elapsed, secs, ask, theme);
        }
        if black > 0.0 {
            out.fill_color(PxRect::new(0.0, 0.0, width as f32, height as f32), Rgba(0.0, 0.0, 0.0, black));
        }
        // The countdown to the service: a dark chip in a corner, or the whole screen in
        // the last minute.
        if let Some((text, at, left)) = countdown.filter(|_| black < 1.0)
            && crate::countdown::draw(&mut self.renderer, &mut out, &text, at, left)
        {
            self.composed = Some((ckey, Arc::new(out)));
            return;
        }
        // An alert is a bar along the bottom, over whatever shows.
        if let Some(a) = &self.main_alert {
            alerts::draw_bar(&mut self.renderer, &mut out, a);
        }
        self.composed = Some((ckey, Arc::new(out)));
    }

    /// Which of Main's layers are on screen (the live pane's lights, the Remote and Companion).
    fn lit(&self) -> layers::Lit {
        let slide = self.visible_slide().and_then(|i| self.slides.get(i));
        // What `compose` draws: a picture up on Main makes a slide's colour or gradient fill give way to it.
        let picture_up = self.main_media && self.media.as_ref().is_some_and(|m| m.picture().is_some());
        layers::Lit::of(layers::Facts {
            slide_up: slide.is_some(),
            slide_draws_nothing: picture_up
                && slide.and_then(|s| s.scene.as_ref()).is_some_and(|sc| sc.boxes.is_empty() && over_media(sc, true).background.is_none()),
            media_up: self.media.is_some(),
            trivia_up: self.trivia_up(),
            audio_up: self.audio_playing(),
            black: self.black,
            excluded: self.main_excluded,
        })
    }

    /// The slide currently on the slide layer (None when cleared).
    fn visible_slide(&self) -> Option<usize> {
        self.shown.filter(|_| !self.slide_cleared)
    }

    /// Whether slide `i` is video-style Bible trivia (made with the Video style). That counts as media on
    /// the live controls: the Media light and Clear Media, and a picture or video replaces it. Slides-style
    /// trivia stays a slide.
    fn trivia_slide(&self, i: usize) -> bool {
        self.raw_slides.get(i).is_some_and(|s| deck::video_trivia(s, &self.src).is_some())
    }

    /// The slide Main is on is a picture or video by itself (no words). The words that were up stay `shown`.
    fn on_picture(&self) -> Option<&Path> {
        let s = self.raw_slides.get(self.index).filter(|s| s.scene.is_none())?;
        let path = s.media.as_ref().filter(|m| m.kind != MediaKind::Audio)?.path.as_deref()?;
        // A picture shown from the library since then took its place.
        self.media.as_ref().is_none_or(|m| m.r.path.as_deref() == Some(path)).then_some(path)
    }

    /// The picture Main is on was taken off with Media or Clear all.
    fn picture_hidden(&self) -> bool {
        self.on_picture().is_some_and(|p| self.media_hidden.as_ref().is_some_and(|m| m.r.path.as_deref() == Some(p)))
    }

    /// Where the show is, for the slide counter: a picture by itself counts, like a slide with words.
    fn place(&self) -> Option<usize> {
        if self.on_picture().is_some() { Some(self.index) } else { self.shown }
    }

    /// The slide at `place` was cleared. Words cleared earlier don't count once a picture is up.
    pub(crate) fn place_cleared(&self) -> bool {
        self.slide_cleared && (self.on_picture().is_none() || self.picture_hidden())
    }

    /// The slide to mark as up in the workspace.
    fn place_up(&self) -> Option<usize> {
        if self.on_picture().is_some() && self.media.is_some() { Some(self.index) } else { self.visible_slide() }
    }

    /// Video-style trivia is up on Main.
    fn trivia_up(&self) -> bool {
        self.visible_slide().is_some_and(|i| self.trivia_slide(i))
    }

    /// The slide last put up is video trivia (up, or taken down with Clear Media or Clear all).
    fn shown_is_trivia(&self) -> bool {
        self.shown.is_some_and(|i| self.trivia_slide(i))
    }

    /// Video-style trivia counts as media: a picture or video going up (`visual`) replaces it, the way one
    /// picture replaces another. Words stay over a picture shown from the library.
    fn media_replaces_trivia(&mut self, visual: bool, fade: bool) {
        if visual && self.trivia_up() {
            self.take_words_down(fade);
        }
    }

    /// Main's slide goes away for the picture or video that takes its place.
    fn take_words_down(&mut self, fade: bool) {
        self.slide_effect = Default::default();
        if fade {
            self.begin_slide_fade(self.default_transition);
        }
        self.shown = None;
        self.slide_cleared = false;
    }

    /// Something is on Main now: a slide (not cleared or black) or a picture or video.
    fn on_air(&self) -> bool {
        (self.visible_slide().is_some() && !self.black) || self.media.is_some()
    }

    /// Main was taken off the air by hand (Black, or cleared with nothing left up): a section loop waits
    /// for a click instead of putting the next slide back up. A video that ended, a missing picture or an
    /// audio item doesn't count.
    fn held(&self) -> bool {
        self.black || (!self.on_air() && (self.slide_cleared || self.media_hidden.is_some()))
    }

    fn animating(&self) -> bool {
        [self.slide_fade, self.media_fade, self.black_fade].iter().flatten().any(|f| !f.done())
    }

    /// Freezes what's on the slide layer now, to fade it out over `dur` seconds.
    fn begin_slide_fade(&mut self, dur: f32) {
        self.slide_dur = dur;
        let current = self
            .visible_slide()
            .and_then(|i| self.slide_layer.as_ref().filter(|(k, _)| k.index == i).map(|(_, l)| l.clone()));
        self.slide_prev = current;
        self.slide_fade = Fade::new(dur);
    }

    /// Freezes the current media picture, to fade the next one in over it.
    fn begin_media_fade(&mut self, dur: f32) {
        self.media_prev = self.media.as_ref().and_then(|m| m.picture().map(|p| (Arc::new(p.clone()), m.r.scale)));
        // With nothing to fade from, the new picture still fades up from black.
        self.media_fade = Fade::new(dur);
    }

    fn black_level(&self) -> f32 {
        let to = if self.black { 1.0 } else { 0.0 };
        match self.black_fade {
            Some(f) => self.black_from + (to - self.black_from) * churchshow::render::smooth(f.t()),
            None => to,
        }
    }

    fn begin_black_fade(&mut self) {
        self.black_from = self.black_level();
        self.black_fade = Fade::new(self.default_transition);
    }

    /// Drops finished fades (and their frozen frames).
    fn finish_fades(&mut self) -> bool {
        let mut ended = false;
        if self.slide_fade.is_some_and(|f| f.done()) {
            self.slide_fade = None;
            self.slide_prev = None;
            ended = true;
        }
        if self.media_fade.is_some_and(|f| f.done()) {
            self.media_fade = None;
            self.media_prev = None;
            ended = true;
        }
        if self.black_fade.is_some_and(|f| f.done()) {
            self.black_fade = None;
            ended = true;
        }
        ended
    }

    fn paint_output(&mut self) {
        let began = Instant::now();
        let Some(o) = &self.output else { return };
        let size = o.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        // The main screen plays its lane, or its own Clear holds it blank: its channel's picture instead of Main's.
        let lane_frame = if self.main_screen_apart().is_some() {
            self.channels.iter_mut().find(|c| c.id == MAIN_SCREEN).map(|c| c.frame(&mut self.renderer, size.width, size.height, false).clone())
        } else {
            None
        };
        if lane_frame.is_none() {
            self.compose(size.width, size.height);
        }
        // The live preview of the main screen shows its lane while it plays one (≈15 a second at most).
        if let Some(ui) = &self.ui {
            match &lane_frame {
                Some(f) if self.last_main_lane_preview.is_none_or(|t| t.elapsed() >= Duration::from_millis(66)) => {
                    ui.set_channel_preview(MAIN_SCREEN, f);
                    self.last_main_lane_preview = Some(Instant::now());
                }
                None if self.last_main_lane_preview.take().is_some() => ui.forget_channel_preview(MAIN_SCREEN),
                _ => {}
            }
        }
        let frame = match &lane_frame {
            Some(f) => f,
            None => &self.composed.as_ref().unwrap().1,
        };
        let o = self.output.as_mut().unwrap();
        if o.surface.resize(w, h).is_err() {
            return;
        }
        if let Ok(mut buf) = o.surface.buffer_mut() {
            frame.copy_to_0rgb(&mut buf);
            let _ = buf.present();
        }
        let moving = self.video_playing() || self.animating();
        self.frames.painted(began, Instant::now(), moving);
        timing(&format!("main {}x{} fade {:.2}", size.width, size.height, self.slide_fade.map_or(1.0, |f| f.t())));
    }

    /// Once a second: the service log (if it's on in Settings) starts and stops with Present, and says what
    /// changed on the screens.
    fn log_service(&mut self) {
        if self.output.is_none() || !self.settings.lock().unwrap().service_log {
            if self.logged.take().is_some() {
                servicelog::stop();
            }
            return;
        }
        if self.logged.is_none() {
            let mut about = vec![format!("Church Show {} on {}", churchshow::version_label(), thiscomputer::os_label().unwrap_or("this computer"))];
            if let Some(o) = &self.output {
                let size = o.window.inner_size();
                about.push(format!("main screen {}x{}, other screens: {}", size.width, size.height, self.channels.iter().filter(|c| c.id != MAIN_SCREEN).count()));
            }
            servicelog::start(&about);
            self.frames = Default::default();
            self.announce();
        }
        let screens = self.screens_line();
        if self.logged.as_ref() != Some(&screens) {
            servicelog::note(&screens);
            self.logged = Some(screens);
        }
        if let Some(line) = self.frames.minute(Instant::now()) {
            servicelog::note(&line);
        }
    }

    /// What each screen is doing, and how the sync server is reached.
    fn screens_line(&self) -> String {
        let main = if self.black { "black" } else if self.place_cleared() && self.media.is_none() { "cleared" } else if self.place_cleared() { "slide cleared" } else if self.paused { "paused" } else { "on" };
        let others = self.channels.iter().filter(|c| !c.follow).map(|c| {
            let what = if c.black { "black".to_string() } else if c.cleared { "cleared".to_string() } else { format!("{} slide {}/{}", c.title, c.index + 1, c.slides.len()) };
            format!("; {}: {what}", c.name)
        });
        let server = self.ui.as_ref().and_then(|ui| ui.account.connection.server()).map_or("", |server| {
            let now = server.route().now();
            match now.way {
                Some(_) if now.silent => "; sync server not answering",
                Some(syncserver::Way::Web(_)) => "; sync server over the internet",
                Some(syncserver::Way::Local(..)) => "; sync server on this network",
                None => "; no sync server in reach",
            }
        });
        format!("screens: Main {main}{}{server}", others.collect::<String>())
    }

    /// Advances video; returns true if the picture changed.
    fn tick_media(&mut self) -> bool {
        #[cfg(any(target_os = "macos", windows))]
        {
            if let Some(a) = &mut self.audio {
                let finished = match a.poll() {
                    Err(e) => {
                        eprintln!("warning: audio playback failed: {e}");
                        true
                    }
                    Ok(_) => a.ended(),
                };
                if finished {
                    self.stop_audio();
                    self.preview_dirty.set(true);
                    self.publish();
                }
            }
            // Fade out: down from the set volume to nothing, then stopped.
            if let (Some(a), Some(t0)) = (&self.audio, self.audio_fade) {
                let t = t0.elapsed().as_secs_f32() / AUDIO_FADE_SECS;
                if t >= 1.0 {
                    self.stop_audio();
                    println!("[audio faded out]");
                    self.preview_dirty.set(true);
                    self.publish();
                } else {
                    a.set_volume(self.app_volume() * (1.0 - t));
                }
            }
            let Some(m) = &mut self.media else { return false };
            let Some(v) = &mut m.video else { return false };
            match v.poll() {
                Ok(new) => {
                    if v.ended() && m.r.end == EndBehavior::Clear {
                        self.begin_media_fade(self.default_transition);
                        self.media = None;
                        self.changed();
                        return true;
                    }
                    if new {
                        m.generation += 1;
                    }
                    new
                }
                Err(e) => {
                    eprintln!("warning: {e}");
                    self.media = None;
                    self.changed();
                    true
                }
            }
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        false
    }

    /// How loud videos play: the app's volume, the live pane's level, and mute.
    fn video_gain(&self) -> f32 {
        if self.video_muted { 0.0 } else { self.app_volume() * self.video_level }
    }

    /// The app's volume from Settings, 0.0–1.0: audio and trivia sounds play at this.
    fn app_volume(&self) -> f32 {
        self.settings.lock().unwrap().volume as f32 / 100.0
    }

    fn apply_video_gain(&self) {
        #[cfg(any(target_os = "macos", windows))]
        if let Some(p) = self.media.as_ref().and_then(|m| m.video.as_ref()) {
            p.set_volume(self.video_gain());
        }
    }

    /// Where the audio playing is, and how long it is (seconds).
    fn audio_timing(&self) -> Option<(f64, Option<f64>)> {
        #[cfg(any(target_os = "macos", windows))]
        return self.audio.as_ref().map(VideoPlayer::timing);
        #[cfg(not(any(target_os = "macos", windows)))]
        None
    }

    fn video_playing(&self) -> bool {
        #[cfg(any(target_os = "macos", windows))]
        return self.media.as_ref().is_some_and(|m| m.video.as_ref().is_some_and(|v| !v.ended())) && !self.paused;
        #[cfg(not(any(target_os = "macos", windows)))]
        false
    }

    fn key(&mut self, el: &ActiveEventLoop, key: Key<&str>) {
        let cmd = match key {
            Key::Named(NamedKey::ArrowRight | NamedKey::ArrowDown | NamedKey::Space | NamedKey::PageDown) => Cmd::Next,
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp | NamedKey::PageUp) => Cmd::Prev,
            Key::Named(NamedKey::Home) => Cmd::Go(0),
            Key::Named(NamedKey::End) => Cmd::Go(self.slides.len().saturating_sub(1)),
            Key::Named(NamedKey::Escape) => Cmd::ClearAll,
            Key::Character(c) => match c.to_ascii_lowercase().as_str() {
                "]" => Cmd::NextItem,
                "[" => Cmd::PrevItem,
                "b" => Cmd::ToggleBlack,
                "c" => Cmd::ToggleClearSlide,
                "m" => Cmd::ClearMedia,
                "a" => Cmd::ClearAudio,
                "p" => Cmd::TogglePause,
                "r" => Cmd::RestartVideo,
                "q" => return self.request_quit(el),
                "f" => {
                    if let Some(o) = &self.output {
                        let full = cover::covers(&o.window);
                        cover::set(&o.window, if full { None } else { self.output_monitor(el) });
                        o.window.set_cursor_visible(full);
                    }
                    return;
                }
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" => Cmd::Go((d.as_bytes()[0] - b'1') as usize),
                _ => return,
            },
            _ => return,
        };
        self.cmd(cmd);
    }

    /// Debug --snapshot: writes the output (and control/stage) frames at 3 s and 15 s.
    fn snapshot_tick(&mut self, el: &ActiveEventLoop) {
        if let Some((dir, t0, n)) = &mut self.snapshot {
            let due = Duration::from_secs(if *n == 0 { 3 } else { 15 });
            if t0.elapsed() >= due {
                let n_now = *n;
                let dir = dir.clone();
                if let Some((_, img)) = &self.composed {
                    let path = dir.join(format!("snapshot-{}.png", n_now + 1));
                    match img.write_png(&path) {
                        Ok(()) => println!("wrote {}", path.display()),
                        Err(e) => eprintln!("snapshot failed: {e}"),
                    }
                }
                if self.stage.is_some() {
                    let v = self.stage_view();
                    let img = stage::render(&v, &mut self.renderer, 1280, 720);
                    let path = dir.join(format!("stage-{}.png", n_now + 1));
                    if img.write_png(&path).is_ok() {
                        println!("wrote {}", path.display());
                    }
                }
                if let Some((_, _, n)) = &mut self.snapshot {
                    *n += 1;
                    if *n >= 2 {
                        el.exit();
                    }
                }
            }
        }
    }
}

impl App {
    /// Makes `src` the live deck and shows `slide` (fading from whatever was up).
    fn open_src(&mut self, src: &str, slide: usize) {
        self.open_src_with_black(src, slide, false);
    }

    fn open_src_with_black(&mut self, src: &str, slide: usize, preserve_black: bool) {
        let (title, items, mut slides) = match deck::load(src) {
            Ok(d) => d,
            Err(e) => return eprintln!("warning: can't open {src}: {e}"),
        };
        let st = self.settings.lock().unwrap().clone();
        if st.ignore_backgrounds {
            deck::strip_backgrounds(&mut slides);
        }
        if st.auto_download {
            deck::download_cloud_media(&slides);
        }
        if slides.is_empty() {
            return eprintln!("warning: {src} has no slides");
        }
        let slide = slide.min(slides.len() - 1);
        // Freeze what's up now (or nothing, after a clear) so the new deck's slide comes in its own way.
        if slides[slide].scene.is_some() && !self.reloading {
            self.slide_effect = slides[slide].effect.unwrap_or_else(crate::settings::default_effect);
            self.begin_slide_fade(slides[slide].transition.unwrap_or(self.default_transition));
        }
        self.src = src.to_string();
        self.title = title;
        self.items = items;
        self.raw_slides = slides.clone();
        self.deck_gen += 1;
        self.load_item_choices();
        deck::apply_look(&mut slides, &st.look_for(MAIN_SCREEN));
        self.slides = slides;
        self.shown = None;
        self.slide_layer = None;
        self.composed = None;
        // A lyrics QR code in what goes live: phones need the server.
        if self.slides.iter().any(deck::is_lyrics_qr) {
            self.start_remote(false);
        }
        self.update_remote_slides();
        self.compute_routes();
        self.go_with(slide, false, preserve_black);
    }

    fn update_remote_slides(&self) {
        let Some(shared) = &self.shared else { return };
        shared.set_slides(self
            .slides
            .iter()
            .enumerate()
            .map(|(i, s)| remote::SlideInfo {
                index: i,
                item: s.item,
                group: s.group.clone(),
                color: s.group_color.map(|c| {
                    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    format!("#{:02x}{:02x}{:02x}", u(c.0), u(c.1), u(c.2))
                }),
                text: s.text.clone(),
                notes: s.notes.clone(),
                uuid: s.uuid.clone(),
                media: s.media.as_ref().map(|m| churchshow::doc::kind_name(m.kind)),
            })
            .collect());
    }

    /// A file from a media or audio bin.
    fn play_file(&mut self, path: PathBuf, kind: MediaKind) {
        if !teams::can_read_file(&path) {
            return;
        }
        if media::is_online_only(&path) {
            println!("downloading (online-only): {}", path.display());
            media::download_in_background(path.clone());
        }
        let r = MediaRef {
            original: path.display().to_string(),
            path: Some(path),
            kind,
            scale: ScaleMode::Fit,
            end: EndBehavior::Stop,
            poster_time: 0.0,
            transition: None,
        };
        if self.black {
            self.begin_black_fade();
            self.black = false;
        }
        self.media_replaces_trivia(kind != MediaKind::Audio, true);
        self.trigger_media(r);
        self.changed();
    }

    fn open_output(&mut self, el: &ActiveEventLoop) {
        if self.output.is_some() {
            return;
        }
        // With one display, fullscreen output would cover the workspace.
        let as_window = self.settings.lock().unwrap().main_window;
        let fullscreen = !self.windowed && !as_window && (self.displays > 1 || self.screen.is_some() || self.workspace.is_none());
        let mut attrs = Window::default_attributes().with_window_icon(crate::web::app_icon())
            .with_title(format!("Church Show Output — {}", self.title))
            .with_inner_size(winit::dpi::LogicalSize::new(640.0, 360.0));
        let cover_on = if fullscreen { self.output_monitor(el) } else { None };
        if let Some(m) = cover_on.clone() {
            attrs = cover::attrs(attrs, m);
        } else {
            // A floating window in the bottom-right corner (see cover::float).
            if let Some(m) = el.primary_monitor().or_else(|| el.available_monitors().next()) {
                let sf = m.scale_factor();
                let size = m.size().to_logical::<f64>(sf);
                let pos = m.position().to_logical::<f64>(sf);
                attrs = attrs.with_position(winit::dpi::LogicalPosition::new(pos.x + size.width - 640.0 - 24.0, pos.y + size.height - 360.0 - 90.0));
            }
        }
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => return eprintln!("warning: can't open output: {e}"),
        };
        if cover_on.is_some() {
            cover::made(&window);
        } else {
            cover::float(&window);
        }
        window.set_cursor_visible(cover_on.is_none());
        let ctx = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface = softbuffer::Surface::new(&ctx, window.clone()).expect("softbuffer surface");
        self.output = Some(Output { window, surface });
        self.output_on = true;
        self.sync_outputs(el);
        self.redraw_all();
    }

    fn close_output(&mut self) {
        // Extra displays follow Present; NDI streams keep running.
        self.extras.retain(|e| !matches!(e.kind, ExtraKind::Window(_)));
        self.output = None;
        self.output_on = false;
        self.composed = None;
        self.slide_layer = None;
        self.hold_video();
        self.redraw_all();
    }

    /// A video plays only while something shows it: the output, or an NDI stream. Otherwise it waits,
    /// paused, and plays on from there when presenting starts again (a pause the operator chose stays).
    fn hold_video(&mut self) {
        #[cfg(any(target_os = "macos", windows))]
        {
            let shown = self.output_on || self.extras.iter().any(|e| matches!(e.kind, ExtraKind::Ndi(_)));
            let Some(v) = self.media.as_ref().and_then(|m| m.video.as_ref()) else {
                self.held = false;
                return;
            };
            if !shown && !self.paused && !self.held {
                v.set_paused(true);
                self.held = true;
            } else if shown && self.held {
                if !self.paused {
                    v.set_paused(false);
                }
                self.held = false;
            }
        }
    }

    /// Starts the phone server. `control`: the operator turned on the Remote (or sharing, or the mobile app),
    /// so phones with the PIN may control the show; a lyrics QR code alone starts it read-only.
    fn start_remote(&mut self, control: bool) {
        if let Some(shared) = &self.shared {
            if control {
                shared.allow_control();
            }
            return;
        }
        let shared = Arc::new(remote::Shared::default());
        if control {
            shared.allow_control();
        }
        if let Some(ui) = &self.ui {
            let _ = shared.ui.set(ui.clone());
        }
        let pin = self.remote_pin.clone().unwrap_or_else(remote::generate_pin);
        let auth = Arc::new(remote::Auth::new(pin.clone()));
        // Port taken by another program? Try the next few.
        let mut started = None;
        for port in self.remote_port..self.remote_port.saturating_add(10) {
            if remote::start(port, shared.clone(), self.proxy.clone(), auth.clone()).is_ok() {
                started = Some(port);
                break;
            }
        }
        let Some(port) = started else {
            return eprintln!("warning: can't start the remote: ports {} and up are taken", self.remote_port);
        };
        let host = remote::lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "localhost".into());
        let url = format!("http://{host}:{port}/");
        remote::set_url(&url);
        println!("remote:  {url}        stage: {url}stage");
        println!("         the PIN is in Settings → Remote (the Lyrics page and the live words need none)");
        self.pin_required = true;
        // Scanning it opens the remote with the PIN filled in (after "#": it stays on the phone).
        self.remote_qr = qr::svg(&qr::remote_link(&url, Some(&pin)));
        self.remote_info = Some((url, Some(pin)));
        self.shared = Some(shared);
        self.update_remote_slides();
        self.publish();
    }

    /// Handles a menu bar pick: show commands here, the rest in the workspace page.
    fn menu_pick(&mut self, el: &ActiveEventLoop, id: &str) {
        if let Some(c) = remote::parse_cmd_name(id, None) {
            return self.cmd(c);
        }
        match id {
            "quit" => self.request_quit(el),
            // Scripted test runs only (test step press:video-state).
            "test_video_state" => eprintln!("video: output={} paused={} held={} pos={:?}", self.output_on, self.paused, self.held, self.video_timing().map(|t| (t.0 * 10.0).round() / 10.0)),
            // Scripted test runs only (test step press:menu-state).
            "test_menu_state" => eprintln!("menus: {}", self.menu.as_ref().map(menu::describe).unwrap_or_default()),
            "present" => {
                if self.output.is_some() {
                    self.close_output()
                } else {
                    self.open_output(el)
                }
            }
            // The Stage button, with the workspace's place: a stage window hidden behind it (or minimized) comes to the
            // front. One you could see closes.
            button if button.starts_with("stage_button:") => {
                let hidden = self.stage.as_ref().is_some_and(|st| stage::hidden_behind(&st.window, button));
                if let Some(st) = self.stage.as_mut().filter(|st| hidden && (st.window.is_minimized() == Some(true) || !st.front.was_in_front(Instant::now()))) {
                    st.window.set_minimized(false);
                    st.window.focus_window();
                    st.front.stage_focused();
                } else {
                    self.menu_pick(el, "stage");
                }
            }
            "stage" => {
                self.stage = if self.stage.is_some() { None } else { Some(stage::Stage::new(el, None)) };
                self.redraw_all();
            }
            "check_updates" => {
                if let Some(ui) = &self.ui {
                    ui.updater.check(true);
                }
                self.action = (self.action.0 + 1, id.to_string());
                self.publish();
            }
            "logs" => {
                let dir = churchshow::platform::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                churchshow::platform::open(&dir.display().to_string());
            }
            other => {
                if other == "remote" || other == "lyrics_link" {
                    self.start_remote(other == "remote");
                }
                if let Some(w) = &self.workspace {
                    w.window.focus_window();
                }
                self.action = (self.action.0 + 1, other.to_string());
                self.publish();
            }
        }
    }

    /// Every way of quitting comes here: the workspace page asks about unsaved
    /// changes (and live screens) first, then answers with Ev::QuitDecision.
    fn request_quit(&mut self, el: &ActiveEventLoop) {
        if self.native {
            // The native workspace asks (it watches for this action).
            self.action = (self.action.0 + 1, "quit".to_string());
            return;
        }
        let Some(w) = self.workspace.as_ref().filter(|_| !self.no_window) else {
            return self.quit_now(el);
        };
        w.window.focus_window();
        match self.quit_asked {
            // The page is asking already: the question just comes to the front.
            Some((_, true)) => return,
            // The page never answered (not loaded, or stuck): quitting again quits.
            // Edits are kept in the working copy either way.
            Some((t, false)) if t.elapsed() > Duration::from_secs(3) => return self.quit_now(el),
            _ => {}
        }
        if self.quit_asked.is_none() {
            self.quit_asked = Some((Instant::now(), false));
        }
        self.action = (self.action.0 + 1, "quit".to_string());
        self.publish();
    }

    /// Quits after the question was answered. When macOS asked (Dock Quit, logout,
    /// shutdown), it's told yes and ends the app itself; winit's exit isn't used then,
    /// since stopping NSApp could end AppKit's wait for the answer early.
    fn quit_now(&mut self, el: &ActiveEventLoop) {
        onecopy::closing();
        livesession::clean_exit();
        safestart::started_fine();
        // A downloaded update waiting for quit goes in now.
        if let Some(ui) = &self.ui {
            ui.updater.finish_on_quit();
        }
        if terminate::pending() {
            self.terminating = true;
            terminate::reply(true);
        } else {
            el.exit();
        }
    }

    fn extras_changed(&self) {
        self.extras_dirty.set(true);
        for e in &self.extras {
            if let ExtraKind::Window(o) = &e.kind {
                o.window.request_redraw();
            }
        }
        self.publish();
    }

    /// The main screen shows Main itself again, so its preview does too. A lane's picture left there would cover
    /// Main's until Church Show is restarted.
    fn forget_main_lane_preview(&mut self) {
        self.last_main_lane_preview = None;
        if let Some(ui) = &self.ui {
            ui.forget_channel_preview(MAIN_SCREEN);
        }
    }

    /// The main screen gets a channel ("main") only while it is in a lane (Settings → Lanes): it
    /// shows Main itself until the lane plays. Made again when its look changes.
    fn sync_main_channel(&mut self) {
        let main_lane = {
            let st = self.settings.lock().unwrap();
            st.screens_here().first().filter(|m| !m.lane.is_empty()).map(|m| (m.name.clone(), st.main_look.clone()))
        };
        let had = self.channels.iter().any(|c| c.id == MAIN_SCREEN);
        if had && main_lane.is_none() {
            self.forget_main_lane_preview();
        }
        self.channels.retain(|c| c.id != MAIN_SCREEN || main_lane.as_ref().is_some_and(|(_, look)| *look == c.look));
        if had && main_lane.is_none() {
            // Out of every lane: the main window draws Main again.
            self.lanes.forget(MAIN_SCREEN);
            self.redraw_main();
        }
        if let Some((name, look)) = &main_lane {
            let transition = self.default_transition;
            match self.channels.iter_mut().find(|c| c.id == MAIN_SCREEN) {
                Some(c) => {
                    c.name = name.clone();
                    c.transition = transition;
                }
                None => {
                    self.channels.push(channel::Channel::new(MAIN_SCREEN, name, transition, true, look.clone()));
                    self.main_lane_seq = u64::MAX;
                    self.screen_remade(MAIN_SCREEN);
                }
            }
        }
        self.lane_recheck = true;
    }

    /// Starts/stops extra outputs and channels to match Settings.
    fn sync_outputs(&mut self, el: &ActiveEventLoop) {
        let cfgs = self.settings.lock().unwrap().outputs.clone();
        let transition = self.default_transition;
        // A channel per screen: following Main in its own look, or with its own slides.
        // (Kept across setting changes unless its mode or look changed.)
        self.channels.retain(|c| c.id == MAIN_SCREEN || cfgs.iter().any(|o| o.id == c.id && o.own != c.follow && o.look == c.look));
        self.sync_main_channel();
        for o in &cfgs {
            match self.channels.iter_mut().find(|c| c.id == o.id) {
                Some(c) => {
                    c.name = o.name.clone();
                    c.transition = transition;
                }
                None => {
                    self.channels.push(channel::Channel::new(&o.id, &o.name, transition, !o.own, o.look.clone()));
                    // New, or made again for a new look or mode: it gets the lane in force there.
                    self.screen_remade(&o.id);
                }
            }
        }
        // A renamed or removed screen can change which lane is whose.
        self.lane_recheck = true;
        // Drop outputs that changed or went away.
        self.extras.retain(|e| cfgs.iter().any(|o| *o == e.cfg && o.enabled));
        self.output_errors.retain(|id, _| cfgs.iter().any(|o| &o.id == id));
        for o in cfgs.iter().filter(|o| o.enabled) {
            if self.extras.iter().any(|e| e.cfg.id == o.id) {
                continue;
            }
            match o.kind.as_str() {
                "ndi" => match ndi::Sender::new(&format!("Church Show {}", o.name), o.transparent) {
                    Ok(snd) => {
                        println!("NDI: sending “{}”", snd.name);
                        self.output_errors.remove(&o.id);
                        self.extras.push(Extra { cfg: o.clone(), kind: ExtraKind::Ndi(snd) });
                        // A new sender hasn't had a picture yet.
                        self.chan_sent.remove(&o.id);
                    }
                    Err(e) => {
                        self.output_errors.insert(o.id.clone(), e);
                    }
                },
                _ if self.output.is_some() => {
                    let monitor = o.display.and_then(|n| el.available_monitors().nth(n));
                    let mut attrs = Window::default_attributes().with_window_icon(crate::web::app_icon())
                        .with_title(format!("Church Show — {}", o.name))
                        .with_inner_size(winit::dpi::LogicalSize::new(480.0, 270.0));
                    if let Some(m) = monitor.clone() {
                        attrs = cover::attrs(attrs, m);
                    }
                    match el.create_window(attrs) {
                        Ok(w) => {
                            let window = Rc::new(w);
                            if monitor.is_some() {
                                cover::made(&window);
                            } else {
                                // A window: it floats above every app so it can be seen.
                                cover::float(&window);
                            }
                            window.set_cursor_visible(monitor.is_none());
                            let ctx = softbuffer::Context::new(window.clone()).expect("softbuffer context");
                            let surface = softbuffer::Surface::new(&ctx, window.clone()).expect("softbuffer surface");
                            self.output_errors.remove(&o.id);
                            self.extras.push(Extra { cfg: o.clone(), kind: ExtraKind::Window(Output { window, surface }) });
                        }
                        Err(e) => {
                            self.output_errors.insert(o.id.clone(), e.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(w) = &self.workspace {
            w.window.focus_window();
        }
        self.hold_video();
        self.extras_changed();
    }

    /// The picture for an extra output at w×h.
    fn extra_frame(&mut self, cfg: &settings::OutputCfg, w: u32, h: u32) -> Image {
        let transparent = cfg.kind == "ndi" && cfg.transparent;
        match self.channels.iter_mut().find(|c| c.id == cfg.id) {
            Some(c) => c.frame(&mut self.renderer, w, h, transparent).clone(),
            None => Image::filled(w, h, if transparent { 0 } else { 0xff00_0000 }),
        }
    }

    /// Reloads which screens each item of the live deck uses.
    fn compute_routes(&mut self) {
        self.load_item_choices();
        self.update_main_excluded();
    }

    fn load_item_choices(&mut self) {
        let n = self.items.len().max(1);
        let all = routes::read();
        let mut nostage = vec![false; n];
        let item_routes = if let Some(name) = self.src.strip_prefix("op:") {
            // Match each loaded item to its stored entry by name and source (the n-th copy
            // to the n-th copy), so skipped, moved or removed entries can't shift routes.
            let list = oplist::find_playback(name).unwrap_or_default();
            let entries = &list.items;
            let mut seen: std::collections::HashMap<(String, String), usize> = Default::default();
            (0..n)
                .map(|k| {
                    let src = self.raw_slides.iter().find(|s| s.item == k).map(|s| s.source.clone()).unwrap_or_default();
                    let name = self.items.get(k).cloned().unwrap_or_default();
                    let nth = seen.entry((name.clone(), src.clone())).or_default();
                    let hit = entries.iter().filter(|e| e.name == name && e.src == src).nth(*nth);
                    *nth += 1;
                    nostage[k] = hit.map_or_else(|| self.item_nostage.get(k).copied().unwrap_or(false), |e| e.no_stage());
                    match hit {
                        // A presentation run from its own list keeps the screens chosen for the presentation.
                        Some(e) if list.presentation().is_some() => all.get(&e.src).cloned(),
                        Some(e) => list.screens_of(e),
                        // Gone from the playlist while live: keep where it was going.
                        None => self.item_routes.get(k).cloned().flatten(),
                    }
                })
                .collect()
        } else {
            // Verses shown straight from the Bible use the scripture choices.
            let key = if self.src.starts_with("scripture:") && !all.contains_key(&self.src) { "scripture" } else { self.src.as_str() };
            vec![all.get(key).cloned(); n]
        };
        self.item_routes = item_routes;
        self.item_nostage = nostage;
    }

    /// Whether the live item goes to screen `id` ("main" or an output id).
    fn routed(&self, id: &str) -> bool {
        // The current cue decides (a media-only cue uses its own item's screens).
        let item = self.slides.get(self.index).map(|s| s.item).unwrap_or(0);
        self.item_routed(item, id)
    }

    fn item_routed(&self, item: usize, id: &str) -> bool {
        match self.item_routes.get(item) {
            Some(Some(list)) => list.iter().any(|s| s == id),
            _ => true,
        }
    }

    /// Every presentation that's on a screen right now: [{src, item, screen}].
    fn on_screens(&self) -> Vec<serde_json::Value> {
        let mut v = Vec::new();
        // Nothing is LIVE unless presenting (an NDI stream that keeps going after
        // Present is off doesn't count).
        if self.output.is_none() {
            return v;
        }
        if !self.main_src.0.is_empty() {
            v.push(serde_json::json!({ "src": self.main_src.0, "item": self.main_src.1, "screen": MAIN_SCREEN }));
        }
        let outputs = self.settings.lock().unwrap().outputs.clone();
        for c in &self.channels {
            let enabled = outputs.iter().any(|o| o.id == c.id && o.enabled);
            if enabled && !c.src.is_empty() && c.shown.is_some() {
                let item = c.state()["item"].as_u64().unwrap_or(0);
                v.push(serde_json::json!({ "src": c.src, "item": item, "screen": c.id }));
            }
        }
        v
    }

    fn update_main_excluded(&mut self) {
        let ex = !self.routed(MAIN_SCREEN);
        if ex != self.main_excluded {
            // Going to other screens only: Main keeps showing what it had.
            self.main_hold = if ex { self.last_main_frame.clone() } else { None };
            self.main_excluded = ex;
            self.composed = None;
        }
    }

    /// The slide of Main a following screen `id` shows (or holds under Clear). A slide still up
    /// from an item not meant for this screen stays off it.
    fn follower_shown(&self, id: &str) -> Option<usize> {
        let shown = self.visible_slide().or(self.shown.filter(|_| self.slide_cleared));
        shown.filter(|i| self.slides.get(*i).is_some_and(|s| self.item_routes.get(s.item).cloned().flatten().is_none_or(|l| l.iter().any(|x| x == id))))
    }

    /// The main screen's channel while it doesn't show Main: it plays its lane, or it was cleared by itself.
    fn main_screen_apart(&self) -> Option<&channel::Channel> {
        self.channels.iter().find(|c| c.id == MAIN_SCREEN && (c.is_held() || self.lanes.has(MAIN_SCREEN)))
    }

    /// Brings following screens up to date with the main show.
    fn sync_followers(&mut self) {
        let apart = self.main_screen_apart().is_some();
        self.sync_channels();
        // Cleared by itself until now: the main window draws Main again.
        if apart && self.main_screen_apart().is_none() {
            self.redraw_main();
        }
    }

    fn sync_channels(&mut self) {
        if self.channels.is_empty() {
            return;
        }
        let media = self.media.as_ref().and_then(|m| {
            let pic = m.picture()?;
            Some((m.r.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default(), Arc::new(pic.clone()), m.r.scale))
        });
        let shown: Vec<Option<usize>> = self.channels.iter().map(|c| self.follower_shown(&c.id)).collect();
        // A screen on a lane keeps to it (Main doesn't reach it) until the lane ends.
        let routed: Vec<bool> = self.channels.iter().map(|c| self.routed(&c.id) && !self.lanes.has(&c.id)).collect();
        // Every screen shows what's routed to it (All = every screen); "own slides" screens
        // can also be sent slides directly, until the next presentation routed to them.
        let mkey = media.as_ref().map(|m| m.0.clone());
        let now = (self.shown, self.slide_cleared, self.black, self.index, mkey);
        let changed = self.deck_gen != self.last_synced.0 || now != self.last_synced.1;
        if changed {
            self.last_synced = (self.deck_gen, now);
        }
        // Fades for this change start when Main's did, so every screen is in step.
        let started = [self.slide_fade, self.media_fade, self.black_fade].iter().flatten().filter(|f| !f.done()).map(|f| f.start).max().unwrap_or_else(Instant::now);
        for (ci, (c, ok)) in self.channels.iter_mut().zip(routed).enumerate() {
            // Own-slides screens only take the show when it changes (so their own slides stay put meanwhile).
            if !c.follow && !changed {
                c.keep_media_playing(media.clone());
                continue;
            }
            if ok {
                c.sync(&self.src, self.deck_gen, &self.raw_slides, &self.title, &self.items, shown[ci], self.index, self.slide_cleared, self.black, media.clone(), (self.slide_effect, self.slide_dur), started);
            } else {
                // Not this screen's presentation: it keeps what it shows (its video keeps playing).
                c.keep_media_playing(media.clone());
            }
        }
    }

    /// Refreshes NDI frames, extra windows and channel previews (≈30 fps at most).
    fn update_extras(&mut self) {
        // Together with Main: at Main's pace (~60 fps); alone: ~30 fps. A change goes out at once.
        let pace = if self.joint() { 16 } else { 33 };
        if !self.extras_now.get() && self.last_extras.elapsed() < Duration::from_millis(pace) {
            return;
        }
        self.extras_now.set(false);
        let mut windows = Vec::new();
        self.last_extras = Instant::now();
        self.extras_dirty.set(false);
        let snap = |a: &Self| (a.on_screens(), a.channels.iter().map(|c| c.state()).collect::<Vec<_>>());
        let before = snap(self);
        self.sync_followers();
        if snap(self) != before {
            self.publish();
        }
        let ui = self.ui.clone();
        let outputs = self.settings.lock().unwrap().outputs.clone();
        // NDI only carries the show while presenting; otherwise it sends an empty frame.
        let live = self.output.is_some();
        for ci in 0..self.channels.len() {
            let id = self.channels[ci].id.clone();
            // The main screen's lane channel is drawn at the main window's size and shown by it
            // (`paint_output`), only when its picture changed.
            if id == MAIN_SCREEN && self.output.is_none() {
                // Not presenting: the main screen's lane only feeds the live preview (a few times a second).
                if self.main_screen_apart().is_none() {
                    if self.last_main_lane_preview.is_some() {
                        self.forget_main_lane_preview();
                    }
                    continue;
                }
                if self.chan_drawn.get(&id).is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
                    self.extras_dirty.set(true);
                    continue;
                }
                self.chan_drawn.insert(id.clone(), Instant::now());
                let c = &mut self.channels[ci];
                c.frame(&mut self.renderer, 1920, 1080, false);
                if c.frame_seq != self.main_lane_seq || self.last_main_lane_preview.is_none() {
                    self.main_lane_seq = c.frame_seq;
                    self.last_main_lane_preview = Some(Instant::now());
                    if let (Some(ui), Some(img)) = (&ui, c.last_frame()) {
                        ui.set_channel_preview(MAIN_SCREEN, img);
                    }
                }
                continue;
            }
            if id == MAIN_SCREEN {
                let size = self.output.as_ref().filter(|_| self.main_screen_apart().is_some()).map(|o| o.window.inner_size());
                if let Some(size) = size {
                    let c = &mut self.channels[ci];
                    c.frame(&mut self.renderer, size.width.max(1), size.height.max(1), false);
                    if c.frame_seq != self.main_lane_seq {
                        self.main_lane_seq = c.frame_seq;
                        self.redraw_main();
                    }
                }
                continue;
            }
            let cfg = outputs.iter().find(|o| o.id == id);
            let running = self.extras.iter().position(|e| e.cfg.id == id);
            let transparent = cfg.is_some_and(|c| c.kind == "ndi" && c.transparent);
            // NDI on standby (not presenting) sends nothing but an empty frame.
            let standby = !live && running.is_some_and(|i| matches!(self.extras[i].kind, ExtraKind::Ndi(_)));
            // A screen that isn't open (or is on standby) only feeds the small preview, which
            // the page polls a few times a second: no need to draw it every video frame.
            if (running.is_none() || standby) && self.chan_drawn.get(&id).is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
                self.extras_dirty.set(true);
                continue;
            }
            self.chan_drawn.insert(id.clone(), Instant::now());
            // Render once at the screen's real size; the preview is scaled from that.
            let (w, h) = match running.map(|i| &self.extras[i].kind) {
                Some(ExtraKind::Window(o)) => {
                    let s = o.window.inner_size();
                    (s.width.max(1), s.height.max(1))
                }
                Some(ExtraKind::Ndi(_)) if !standby => (1920, 1080),
                _ => (960, 540),
            };
            self.channels[ci].frame(&mut self.renderer, w, h, transparent);
            timing(&format!("rendered {id} {w}x{h}{}", if self.channels[ci].frame_settled() { "" } else { " (fading)" }));
            let seq = self.channels[ci].frame_seq;
            let Some(img) = self.channels[ci].last_frame() else { continue };
            // Same picture (and presenting state) as last time: nothing to send or re-shrink.
            let mark = seq | (u64::from(live) << 63);
            if self.chan_sent.get(&id) == Some(&mark) {
                continue;
            }
            self.chan_sent.insert(id.clone(), mark);
            if let Some(i) = running {
                match &self.extras[i].kind {
                    ExtraKind::Ndi(snd) if live => {
                        snd.set_frame(img, transparent);
                        timing(&format!("ndi {id}"));
                    }
                    ExtraKind::Ndi(snd) => snd.set_standby(1920, 1080, transparent),
                    ExtraKind::Window(_) => windows.push(i),
                }
            }
            if let Some(ui) = &ui {
                ui.set_channel_preview(&id, img);
            }
        }
        // Everything is drawn: now Main and the other screens show it together.
        if self.joint() && self.main_dirty.replace(false) {
            self.paint_output();
        }
        for i in windows {
            self.present_extra(i);
        }
    }

    /// Shows an extra window's latest frame (already drawn).
    fn present_extra(&mut self, i: usize) {
        let id = self.extras[i].cfg.id.clone();
        let Some(frame) = self.channels.iter().find(|c| c.id == id).and_then(|c| c.last_frame()).cloned() else { return self.paint_extra(i) };
        let ExtraKind::Window(o) = &mut self.extras[i].kind else { return };
        let size = o.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        if frame.width != size.width || frame.height != size.height {
            return o.window.request_redraw();
        }
        if o.surface.resize(w, h).is_err() {
            return;
        }
        if let Ok(mut buf) = o.surface.buffer_mut() {
            frame.copy_to_0rgb(&mut buf);
            let _ = buf.present();
        }
        timing(&format!("window {} {}x{}", self.extras[i].cfg.name, size.width, size.height));
    }

    fn paint_extra(&mut self, i: usize) {
        let ExtraKind::Window(o) = &self.extras[i].kind else { return };
        let size = o.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let cfg = self.extras[i].cfg.clone();
        let frame = self.extra_frame(&cfg, size.width, size.height);
        let ExtraKind::Window(o) = &mut self.extras[i].kind else { return };
        if o.surface.resize(w, h).is_err() {
            return;
        }
        if let Ok(mut buf) = o.surface.buffer_mut() {
            frame.copy_to_0rgb(&mut buf);
            let _ = buf.present();
        }
        timing(&format!("window {} {}x{}", cfg.name, size.width, size.height));
    }

    /// Mobile-app visibility: remote on + Bonjour advert, or advert off.
    fn sync_mobile(&mut self) {
        // A safe start leaves sharing off until it is turned on.
        if safestart::holding() {
            return;
        }
        let st = self.settings.lock().unwrap().clone();
        // Other computers reach this one's playlists through the remote service too.
        if st.peers_on() || st.mobile_on() {
            self.start_remote(true);
        }
        let port = self.remote_info.as_ref().and_then(|(u, _)| u.rsplit(':').next()?.trim_end_matches('/').parse::<u16>().ok());
        self.lan.set_remote(port.filter(|_| st.peers_on() || st.mobile_on()));
        if st.mobile_on() {
            if let (None, Some(port)) = (&self.bonjour, port) {
                let name = self.lan.name.lock().unwrap().clone();
                let pin = if self.pin_required { "pin=yes" } else { "pin=no" };
                // Clear announcements left behind by an earlier run of this computer's app.
                #[cfg(unix)]
                let _ = std::process::Command::new("/usr/bin/pkill").args(["-f", &format!("_openpresenter._tcp local .*id={}", self.lan.id)]).status();
                // macOS has dns-sd built in; on Windows it comes with Apple's Bonjour.
                let mut dns_sd = std::process::Command::new(if cfg!(windows) { "dns-sd" } else { "/usr/bin/dns-sd" });
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    dns_sd.creation_flags(0x0800_0000); // no console window
                }
                match dns_sd
                    .args(["-R", &name, "_openpresenter._tcp", "local", &port.to_string()])
                    // "app=OpenPresenter" is the network ID from before the rename; kept for phone apps.
                    .args(["app=OpenPresenter", "v=1", pin, &format!("id={}", self.lan.id), &format!("version={}", env!("CARGO_PKG_VERSION"))])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    Ok(c) => {
                        // Ends the announcement when the app quits, however it quits.
                        #[cfg(unix)]
                        let _ = std::process::Command::new("/bin/sh")
                            .args(["-c", "while kill -0 \"$1\" 2>/dev/null; do sleep 2; done; kill \"$2\" 2>/dev/null", "sh"])
                            .args([std::process::id().to_string(), c.id().to_string()])
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .spawn();
                        println!("mobile app: advertising _openpresenter._tcp on port {port}");
                        self.bonjour = Some(c);
                    }
                    Err(e) => eprintln!("warning: can't advertise to the mobile app (on Windows this needs Apple's Bonjour): {e}"),
                }
            }
        } else {
            if let Some(mut c) = self.bonjour.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    /// Testing windows switched on/off: reopen open screens the new way.
    fn reopen_if_windowing_changed(&mut self, el: &ActiveEventLoop) {
        let now = self.settings.lock().unwrap().main_window;
        if now == self.last_windowed {
            return;
        }
        self.last_windowed = now;
        if self.output.is_some() {
            self.output = None;
            self.composed = None;
            self.slide_layer = None;
            self.open_output(el);
        }
    }

    /// Applies changed settings to the running show.
    fn apply_settings(&mut self) {
        // Changing Settings after a safe start turns on what they say.
        safestart::resume();
        self.sync_mobile();
        let st = self.settings.lock().unwrap().clone();
        self.default_transition = st.transition;
        self.screen = st.output_screen;
        #[cfg(any(target_os = "macos", windows))]
        {
            if let Some(a) = &self.audio
                && self.audio_fade.is_none()
            {
                a.set_volume(self.app_volume());
            }
            self.apply_video_gain();
        }
        // Backgrounds on/off: rebuild the live deck in place.
        self.rebuild_live();
        self.redraw_all();
    }

    /// Reopens the live deck where it is (after look changes).
    fn rebuild_live(&mut self) {
        if !self.src.is_empty() {
            let (i, cleared, black) = (self.index, self.slide_cleared, self.black);
            let blacks: Vec<(String, bool)> = self.channels.iter().map(|c| (c.id.clone(), c.black)).collect();
            let src = self.src.clone();
            self.reloading = true;
            self.open_src_with_black(&src, i, true);
            self.reloading = false;
            self.slide_cleared = cleared;
            self.black = black;
            for c in &mut self.channels {
                if let Some((_, b)) = blacks.iter().find(|(id, _)| *id == c.id) {
                    c.black = *b;
                }
            }
        }
    }

    /// A presentation changed on disk (saved in Edit mode).
    fn reload(&mut self, src: &str) {
        self.edits += 1;
        let shared = src.strip_prefix("op:").is_some_and(|id| teams::team_of(id).is_some())
            || src.strip_prefix("file:").is_some_and(|path| teams::is_cache_path(Path::new(path)));
        if shared {
            self.service_playback_changed(Some(team_live::LibraryScope::Team));
            return;
        }
        // Live deck edited (or a live playlist holding it): reload it, staying on the
        // same slide even if slides were added or removed before it.
        let in_live_playlist = self.src.starts_with("op:") && self.raw_slides.iter().any(|s| s.source == src);
        if (src == self.src || in_live_playlist) && !self.slides.is_empty() {
            let Ok((title, items, mut fresh)) = deck::load(&self.src) else { return self.publish() };
            if self.settings.lock().unwrap().ignore_backgrounds {
                deck::strip_backgrounds(&mut fresh);
            }
            let follow = |index| follow_slide(&self.raw_slides, index, &fresh).or_else(|| team_live::follow_replaced(&self.raw_slides, index, &fresh));
            let (next, next_shown) = (follow(self.index), self.shown.and_then(follow));
            if let Some(place) = next.and_then(|next| self.undone_picture(&fresh, next)) {
                self.keep_undone_picture((title, items, fresh), place);
                return self.publish();
            }
            // Another picture took the place of the live slide's own: it stays up.
            let own = self.raw_slides.get(self.index).and_then(team_live::visual);
            let other_up = own.is_some() && self.media.as_ref().is_some_and(|m| m.r.path.as_deref() != own);
            if let Some(next) = next.filter(|_| other_up) {
                self.swap_deck((title, items, fresh), next, next_shown);
                return self.publish();
            }
            let cleared = self.place_cleared();
            let (i, gone) = match next {
                Some(i) => (i, false),
                None => (self.index.min(fresh.len().saturating_sub(1)), true),
            };
            let up = self.visible_slide().is_some();
            let src = self.src.clone();
            self.reloading = true;
            self.open_src_with_black(&src, i, true);
            self.reloading = false;
            if gone && up {
                // Its item was removed while it was up: it leaves the screens rather than
                // something else taking its place.
                self.clear_gone();
            } else if cleared {
                self.slide_cleared = true;
                self.changed();
            }
        }
        self.publish();
    }

    /// The live slide (and its picture or video) leaves the screens; audio keeps playing.
    fn clear_gone(&mut self) {
        if self.visible_slide().is_some() {
            self.slide_effect = Default::default();
            self.begin_slide_fade(self.default_transition);
        }
        self.slide_cleared = true;
        if self.media.is_some() {
            self.begin_media_fade(self.default_transition);
            self.hide_media();
        }
        self.changed();
    }

    /// Sends a fresh live-preview frame to the workspace (≈15 fps at most).
    fn update_preview(&mut self) {
        let Some(ui) = self.ui.clone() else { return };
        if self.last_preview.elapsed() < Duration::from_millis(66) {
            return;
        }
        let (w, h) = self
            .output
            .as_ref()
            .map(|o| o.window.inner_size())
            .filter(|s| s.width > 0 && s.height > 0)
            // Not presenting: the picture only feeds the 640 px preview.
            .map_or((1280, 720), |s| (s.width, s.height));
        self.compose(w, h);
        if let Some((_, img)) = &self.composed {
            ui.set_preview(img);
            if !self.main_excluded {
                self.last_main_frame = Some(img.clone()); // shares the picture, no copy
            }
        }
        self.preview_dirty.set(false);
        self.last_preview = Instant::now();
    }
}

impl ApplicationHandler<Ev> for App {
    fn user_event(&mut self, el: &ActiveEventLoop, ev: Ev) {
        struct Slow(String, Instant);
        impl Drop for Slow {
            fn drop(&mut self) {
                slow(&self.0, self.1);
            }
        }
        let _slow = Slow(match &ev {
            Ev::Routes => "event Routes".into(),
            Ev::Undoing(on) => format!("event Undoing {on}"),
            Ev::TeamChanged => "event TeamChanged".into(),
            Ev::PersonalLibraryChanged => "event PersonalLibraryChanged".into(),
            Ev::Settings => "event Settings".into(),
            ev => format!("event {:?}", std::mem::discriminant(ev)),
        }, Instant::now());
        if self.terminating {
            #[cfg(target_os = "macos")]
            if let Ev::ProjectDialog { reply, .. } = ev {
                let _ = reply.send(Ok(None));
            }
            return;
        }
        match ev {
            #[cfg(target_os = "macos")]
            Ev::ProjectDialog { name, extension, reply } => {
                let result = churchshow::platform::choose_document_file(name.as_deref(), &extension).map_err(|e| e.to_string());
                let _ = reply.send(result);
            }
            Ev::ProjectOpened => {
                self.cmd(Cmd::ClearAll);
                self.src.clear(); self.main_src = (String::new(), 0); self.main_label.clear();
                self.slides.clear(); self.raw_slides.clear(); self.items.clear(); self.index = 0; self.shown = None;
                // Nothing from the old project comes back (Media, Resume service, its alerts and stage message).
                self.media_hidden = None; self.unplanned = None; self.trivia = None; self.main_hold = None;
                self.alert = None; self.main_alert = None; self.stage_msg = None;
                self.item_routes.clear(); self.item_nostage.clear();
                self.update_remote_slides();
                self.channels.clear(); self.last_synced.0 = 0;
                self.forget_main_lane_preview();
                self.lanes.reset(); self.lane_sig = None; self.lane_section = None; self.vmix_reset();
                self.compute_routes(); self.publish();
            }
            // The web workspace has no question for it: the phone's request runs out.
            Ev::PhoneAsk { .. } => {}
            Ev::AssistantChanged(_) => {}
            Ev::ComeForward => {
                if let Some(w) = &self.workspace {
                    w.window.set_minimized(false);
                    w.window.focus_window();
                }
            }
            Ev::RemoteMoved(url) => {
                if let Some((old, pin)) = &mut self.remote_info {
                    *old = url.clone();
                    self.remote_qr = qr::svg(&qr::remote_link(&url, pin.as_deref()));
                    // Lyrics QR codes on slides carry the address too: they are drawn again when next opened.
                    if let Some(ui) = &self.ui {
                        ui.forget_decks();
                    }
                    println!("remote:  {url}        stage: {url}stage");
                    self.publish();
                }
            }
            Ev::ProjectTitle(name) => {
                if let Some(w) = &self.workspace {
                    let title = if name.is_empty() { "Church Show".into() } else { format!("Church Show — {name}") };
                    w.window.set_title(&title);
                }
            }
            Ev::Cmd(c) => self.cmd(c),
            // The same verses again (a click on a picked verse) stay where they are.
            Ev::SendLive(src) if src != self.src => {
                // Clicking more verses keeps the first place to go back to.
                if self.unplanned.is_none() && !self.src.is_empty() && !self.src.starts_with("scripture:") {
                    self.unplanned = Some((String::new(), self.src.clone(), self.index));
                }
                if let Some(u) = self.unplanned.as_mut() {
                    u.0 = src.clone();
                }
                self.open_src(&src, 0);
                self.publish();
            }
            Ev::SendLive(_) => {}
            Ev::Resume => {
                self.resume();
                self.publish();
            }
            Ev::Open { src, slide } => {
                if self.unplanned.as_ref().is_some_and(|u| u.0 != src) {
                    self.unplanned = None;
                }
                if src == self.src && !self.slides.is_empty() {
                    self.cmd(Cmd::Go(slide));
                } else {
                    self.open_src(&src, slide);
                    self.publish();
                }
            }
            Ev::Media { path, kind } => self.play_file(path, kind),
            Ev::OpenItem { src, item } => {
                self.unplanned = None;
                if src != self.src || self.slides.is_empty() {
                    self.open_src(&src, 0);
                }
                self.cmd(Cmd::GoItem(item));
            }
            Ev::Output(on) => {
                if on {
                    self.open_output(el)
                } else {
                    self.close_output()
                }
            }
            Ev::Stage(on) => {
                self.stage = if on { Some(self.stage.take().unwrap_or_else(|| stage::Stage::new(el, None))) } else { None };
                self.redraw_all();
            }
            Ev::Remote => self.start_remote(true),
            Ev::Reload(src) => self.reload(&src),
            Ev::Removed(src) => {
                if src == self.src {
                    self.clear_gone();
                }
            }
            Ev::Routes => {
                // The lanes are worked out again (a lane may have been edited).
                self.lane_recheck = true;
                // A playlist or service changed: the live one follows (items added, moved,
                // removed), unless only something like its screens changed.
                if self.src.starts_with("op:") {
                    let changed = deck::load(&self.src).is_ok_and(|(_, _, fresh)| !same_items(&self.raw_slides, &fresh));
                    if changed {
                        let src = self.src.clone();
                        self.reload(&src);
                    }
                }
                self.compute_routes();
                self.redraw_all();
                self.extras_changed();
            }
            Ev::Undoing(on) => self.undoing = on,
            Ev::TeamChanged => self.service_playback_changed(Some(team_live::LibraryScope::Team)),
            Ev::PersonalLibraryChanged => self.service_playback_changed(Some(team_live::LibraryScope::Personal)),
            Ev::TeamApplyLive => self.service_playback_changed(None),
            Ev::SafeStartResume => {
                safestart::resume();
                let st = self.settings.lock().unwrap().clone();
                self.lan.set_enabled(st.peers_on(), st.computer_name.clone().unwrap_or_else(lan::computer_name));
                if st.remote_at_launch {
                    self.start_remote(true);
                }
                self.sync_mobile();
            }
            Ev::Update => self.publish(),
            Ev::Settings => {
                self.reopen_if_windowing_changed(el);
                self.apply_settings();
                self.sync_outputs(el);
            }
            Ev::ChannelOpen { id, src, slide } => {
                let strip = self.settings.lock().unwrap().ignore_backgrounds;
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
                    if c.src == src && !c.slides.is_empty() {
                        c.go(slide, &mut self.renderer);
                    } else if let Err(e) = c.open(&src, slide, &mut self.renderer, strip) {
                        eprintln!("warning: can't open {src}: {e}");
                    }
                }
                self.extras_changed();
            }
            Ev::Alert { text, screens, seconds } => self.show_alert(text, screens, seconds),
            Ev::AlertClear => self.clear_alert(),
            Ev::SnapStage(path) => {
                let v = self.stage_view();
                let _ = stage::render(&v, &mut self.renderer, 1280, 720).write_png(&path);
            }
            Ev::StageMessage { text, seconds } => {
                // An empty message would only put an empty band on the Stage screen.
                let text = text.trim().to_string();
                if !text.is_empty() {
                    self.stage_msg = Some(alerts::StageMessage { text, until: alerts::deadline(seconds) });
                    self.redraw_all();
                }
            }
            Ev::StageMessageClear => {
                self.stage_msg = None;
                self.redraw_all();
            }
            Ev::ScreenMain(id) => self.screen_main(&id),
            Ev::ScreenClear(id) => self.screen_clear(&id),
            Ev::ServiceLive(id) => self.service_live(id),
            Ev::LaneSection { list, key } => self.lane_section_pick(list, key),
            Ev::LanePlay { list, key, lane, item, slide } => self.lane_play(list, key, lane, item, slide),
            Ev::LaneStop { lane, clear } => self.lane_stop(&lane, clear),
            Ev::LaneClear { lane, media } => self.lane_clear(&lane, media),
            Ev::ChannelCmd { id, cmd } => {
                if cmd == Cmd::ClearAll {
                    self.lanes.end_screen(&id, &self.lane_plans);
                }
                let main = self.main_state_for(&id);
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
                    if cmd == Cmd::ClearAll { c.hold_clear(&mut self.renderer, main) } else { c.cmd(cmd, &mut self.renderer) }
                }
                self.extras_changed();
            }
            Ev::Menu(id) => self.menu_pick(el, &id),
            // The lanes or the services changed (also the list in Settings → Lanes, here or by sync).
            Ev::RecheckLanes => self.sync_main_channel(),
            Ev::QuitDecision(ok) => {
                self.quit_asked = None;
                if !ok && let Some(ui) = &self.ui {
                    // A restart for an update was cancelled: it waits for the next quit.
                    ui.updater.quit_cancelled();
                }
                if ok {
                    self.quit_now(el);
                } else {
                    // Cancel: the app stays open (and a logout or shutdown stops).
                    terminate::reply(false);
                }
            }
            Ev::QuitSeen => {
                if let Some((_, seen)) = &mut self.quit_asked {
                    *seen = true;
                }
            }
        }
    }

    /// Runs once as the app ends, however it ends (also when macOS ends it after
    /// Dock Quit or logout, where `run_app` never returns).
    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(mut c) = self.bonjour.take() {
            let _ = c.kill();
        }
        self.lan.stop();
        servicelog::quit();
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.workspace.is_some() || self.output.is_some() {
            return;
        }
        self.refresh_displays(el);
        self.menu = Some(menu::build(self.proxy.clone(), self.native));
        self.sync_mobile();
        self.sync_outputs(el);
        if let Some(ui) = self.ui.as_ref().filter(|_| !self.no_window && !self.native) {
            let dropper = ui.clone();
            let on_drop: Box<dyn Fn(Vec<PathBuf>)> = Box::new(move |paths| dropper.import_dropped(paths));
            let current_project = project::Session::load();
            let window_title = current_project.path.file_name().map(|n| format!("Church Show — {}", n.to_string_lossy())).unwrap_or_else(|| "Church Show".into());
            match web::WebWindow::open(el, &window_title, &ui.url, 1440.0, 900.0, Some(on_drop)) {
                Ok(w) => {
                    #[cfg(windows)]
                    if let Some(m) = &self.menu {
                        let _ = menu::attach_to_window(m, &w.window, false);
                    }
                    self.workspace = Some(w)
                }
                Err(e) => {
                    eprintln!("warning: can't open the workspace window: {e}");
                    #[cfg(windows)]
                    webview2_missing();
                }
            }
        }
        if self.output_on || (self.workspace.is_none() && !self.no_window && !self.native) {
            self.open_output(el);
        }
        if let Some(on) = self.stage_on {
            self.stage = Some(stage::Stage::new(el, on));
        }
        if let Some(s) = &mut self.snapshot {
            s.1 = Instant::now();
        }
        self.compute_routes();
        if !self.slides.is_empty() {
            self.go(self.start);
        }
        self.publish();
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.lanes_update();
        self.lanes_tick();
        self.track_service_playback();
        self.alerts_tick();
        self.trivia_tick();
        // After the trivia, which goes from a question to its answer by itself.
        if self.loop_tick() {
            self.lanes_update();
        }
        let trivia_moving = self.trivia.is_some() && !self.slide_cleared && !self.black;
        if trivia_moving {
            self.redraw_main();
            self.preview_dirty.set(true);
        }
        if self.tick_media() {
            self.redraw_main();
            self.preview_dirty.set(true);
        }
        let now_s = chrono::Local::now().timestamp();
        if now_s != self.last_tick_second {
            self.last_tick_second = now_s;
            self.log_service();
            self.refresh_displays(el);
            // Stage clock / video countdown tick once a second.
            if let Some(st) = &self.stage {
                st.window.request_redraw();
            }
            // The service countdown on the audience screen.
            // Once more when it ends, so its last number doesn't stay up.
            let countdown = crate::countdown::text().is_some();
            if std::mem::replace(&mut self.countdown_up, countdown) || countdown {
                self.redraw_main();
                self.preview_dirty.set(true);
            }
            // A countdown item in a lane: its screen's clock changes too.
            if self.channels.iter().any(channel::Channel::counting_down) {
                self.extras_dirty.set(true);
            }
        }
        if (self.video_playing() || self.audio_running()) && self.last_publish.elapsed() >= Duration::from_secs(1) {
            self.last_publish = Instant::now();
            self.publish();
        }
        if let Some((_, _, n)) = &self.snapshot
            && *n >= 2
        {
            return el.exit();
        }
        let animating = self.animating();
        if !animating && !self.video_playing() {
            self.frames.rest();
        }
        if animating {
            self.redraw_main();
            self.preview_dirty.set(true);
        } else if self.finish_fades() {
            // Final, settled frame.
            self.redraw_all();
        }
        if self.preview_dirty.get() {
            self.update_preview();
        }
        let chan_anim = self.channels.iter().any(|c| c.animating());
        if !self.extras.is_empty() || !self.channels.is_empty() {
            // A fade that ended since its last picture needs one more: the finished one.
            if chan_anim || animating || self.video_playing() || self.channels.iter().any(channel::Channel::unsettled) {
                self.extras_dirty.set(true);
            }
            if self.extras_dirty.get() {
                self.update_extras();
            }
        }
        if trivia_moving && !(animating || chan_anim || self.video_playing() || self.snapshot.is_some()) {
            // Video-style trivia: about 15 pictures a second is smooth enough.
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(66)));
        } else if (animating || chan_anim) && !(self.video_playing() || self.audio_fade.is_some() || self.snapshot.is_some()) {
            // A fade: one frame per refresh of the audience screen, on the refresh boundary.
            let starts = [self.slide_fade, self.media_fade, self.black_fade].into_iter().flatten().filter(|f| !f.done()).map(|f| f.start);
            let wait = starts.chain(self.channels.iter().filter_map(channel::Channel::fade_start)).map(until_next_frame).min().unwrap_or(Duration::from_millis(8));
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + wait));
        } else if animating || chan_anim || self.video_playing() || self.audio_fade.is_some() || self.snapshot.is_some() || self.preview_dirty.get() || self.extras_dirty.get() {
            // ~120 Hz: video polling (AVPlayer paces actual playback) and pending redraws.
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(8)));
        } else {
            // Refresh connected displays and the stage clock once a second.
            let mut ms = 1000 - chrono::Local::now().timestamp_subsec_millis().min(999) as u64;
            // Lanes, loops and timed alerts are checked a few times a second.
            if self.lanes.any() || self.looping.is_some() || self.alert.as_ref().is_some_and(|a| a.until.is_some()) || self.stage_msg.as_ref().is_some_and(|m| m.until.is_some()) {
                ms = ms.min(250);
            }
            el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(ms)));
        }
        self.snapshot_tick(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let is_output = self.output.as_ref().is_some_and(|o| o.window.id() == id);
        let is_stage = self.stage.as_ref().is_some_and(|st| st.window.id() == id);
        let is_workspace = self.workspace.as_ref().is_some_and(|w| w.window.id() == id);
        let extra = self.extras.iter().position(|e| matches!(&e.kind, ExtraKind::Window(o) if o.window.id() == id));
        match event {
            WindowEvent::CloseRequested if extra.is_some() => {
                self.extras.remove(extra.unwrap());
                self.publish();
            }
            WindowEvent::RedrawRequested if extra.is_some() => { let t = Instant::now(); self.paint_extra(extra.unwrap()); slow("paint screen", t) }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } if extra.is_some() => self.extras_changed(),
            WindowEvent::KeyboardInput { event: KeyEvent { logical_key, state: ElementState::Pressed, .. }, .. } if extra.is_some() => {
                self.key(el, logical_key.as_ref());
            }
            WindowEvent::CloseRequested => {
                if is_stage {
                    self.stage = None;
                    self.publish();
                } else if is_output && (self.workspace.is_some() || self.native) {
                    // Closing the output only stops presenting; the workspace stays open.
                    self.close_output();
                    self.publish();
                } else if is_workspace || is_output {
                    self.request_quit(el);
                }
            }
            WindowEvent::KeyboardInput { event: KeyEvent { logical_key, state: ElementState::Pressed, .. }, .. }
                if is_output || is_stage =>
            {
                self.key(el, logical_key.as_ref());
            }
            WindowEvent::RedrawRequested if is_stage => self.paint_stage(),
            WindowEvent::Focused(true) if is_stage => {
                if let Some(st) = &mut self.stage {
                    st.front.stage_focused();
                }
            }
            WindowEvent::RedrawRequested if is_output => {
                let t = Instant::now();
                self.paint_output();
                slow("paint main", t)
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } if is_workspace => {
                if let Some(w) = &self.workspace {
                    w.fit();
                }
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } if is_output || is_stage => self.redraw_all(),
            _ => {}
        }
    }
}

/// Windows has no launcher to catch the app's messages: send them to
/// %LOCALAPPDATA%\Church Show\Logs\present.log (Help → Show Log Files).
#[cfg(windows)]
fn log_to_file() {
    use std::os::windows::io::IntoRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    let dir = churchshow::platform::logs_dir();
    let _ = std::fs::create_dir_all(&dir);
    let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("present.log")) else { return };
    let Ok(f2) = f.try_clone() else { return };
    // SAFETY: the handles are kept open for the life of the process.
    unsafe {
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, HANDLE(f.into_raw_handle()));
        let _ = SetStdHandle(STD_ERROR_HANDLE, HANDLE(f2.into_raw_handle()));
    }
    std::println!();
    println!("--- Church Show {} started ---", churchshow::version_label());
}

/// The same items in the same order (each item by its source and its slides' ids).
fn same_items(old: &[deck::Slide], fresh: &[deck::Slide]) -> bool {
    old.len() == fresh.len() && old.iter().zip(fresh).all(|(a, b)| a.item == b.item && a.source == b.source && a.uuid == b.uuid)
}

/// Where the live slide `index` of `old` is in `fresh` after its deck changed: in the same
/// item (matched by source, the n-th copy to the n-th copy), by its id, by its words (a song the
/// service got its own copy of has new ids), where it was dragged to, else at the same place in
/// that item. None when that item is gone.
fn follow_slide(old: &[deck::Slide], index: usize, fresh: &[deck::Slide]) -> Option<usize> {
    let s = old.get(index)?;
    // Which copy of its source this item is (a playlist can hold one presentation twice).
    let items_of = |deck: &[deck::Slide], source: &str| {
        let mut items: Vec<usize> = deck.iter().filter(|x| x.source == source).map(|x| x.item).collect();
        items.dedup();
        items
    };
    let item = if let Some(id) = &s.team_item_id {
        fresh.iter().find(|slide| slide.team_item_id.as_ref() == Some(id))?.item
    } else {
        let nth = items_of(old, &s.source).iter().position(|&i| i == s.item)?;
        *items_of(fresh, &s.source).get(nth)?
    };
    let range: Vec<usize> = (0..fresh.len()).filter(|&i| fresh[i].item == item).collect();
    if !s.uuid.is_empty()
        && let Some(&i) = range.iter().find(|&&i| fresh[i].uuid == s.uuid)
    {
        return Some(i);
    }
    let first = old.iter().position(|x| x.item == s.item)?;
    let offset = index - first;
    let same = |i: usize| !s.text.is_empty() && fresh[i].text == s.text;
    if !range.get(offset).is_some_and(|&i| same(i)) {
        // The n-th slide with these words (a chorus can come more than once).
        let nth = old[first..index].iter().filter(|x| x.text == s.text).count();
        let found: Vec<usize> = range.iter().copied().filter(|&i| same(i)).collect();
        if let Some(&i) = found.get(nth).or(found.last()) {
            return Some(i);
        }
        // Dragged out of its item: it's elsewhere, and no slide was deleted.
        let had = old.iter().filter(|x| x.item == s.item).count();
        if range.len() < had && fresh.len() >= old.len() && let Some(i) = (0..fresh.len()).find(|&i| same(i)) {
            return Some(i);
        }
    }
    range.get(offset.min(range.len().saturating_sub(1))).copied()
}

/// A file from Explorer or Finder that opens in the workspace (a presentation or a project).
fn opens_in_workspace(arg: &str) -> bool {
    churchshow::doc::is_native_path(Path::new(arg)) || arg.to_ascii_lowercase().ends_with(".finn")
}

/// Church Show is open but doesn't answer: says what to do.
fn already_open() {
    let text = "Church Show is already open, but it isn't answering.\n\nWait a moment and look for its window. If it still doesn't answer, close it in Task Manager, then start Church Show again.";
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_SETFOREGROUND, MessageBoxW};
        use windows::core::HSTRING;
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Church Show"), MB_ICONWARNING | MB_SETFOREGROUND);
    }
    #[cfg(not(windows))]
    eprintln!("{}", text.replace("Task Manager", "Activity Monitor"));
}

fn main() -> anyhow::Result<()> {
    // The AI assistant helper (Claude, ChatGPT): talks MCP on stdin/stdout to the Church Show that is open.
    // Nothing else of the app starts (no settings, no safe-start note, no window).
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        return assistant::run_helper();
    }
    cover::no_tabs();
    // First start after the rename from OpenPresenter: move the old folders over
    // (before anything reads settings or the library).
    let moved = churchshow::platform::move_old_folders();
    // Already open: that window comes to the front, with any files this start was given, and this one ends. (Not for
    // the starts that only answer something and end, or run without a window.)
    let quiet = ["--list-screens", "--snapshot", "--no-window"];
    if !std::env::args().any(|a| quiet.contains(&a.as_str())) {
        let given: Vec<PathBuf> = std::env::args().skip(1).filter(|a| opens_in_workspace(a)).map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into())).collect();
        match onecopy::start(&given) {
            onecopy::Start::First => {}
            onecopy::Start::Handed => return Ok(()),
            onecopy::Start::Stuck => {
                already_open();
                return Ok(());
            }
        }
    }
    // What the last run left open, if it didn't quit normally (read before this run notes its own).
    let _ = livesession::left_behind();
    // The last start ended in its first 30 seconds: this one leaves off what starts by itself.
    if safestart::begin() {
        println!("safe start: the last start ended early, so the screens, the Remote and sharing stay off until turned on");
    }
    std::thread::spawn(|| {
        std::thread::sleep(safestart::FINE_AFTER);
        safestart::started_fine();
    });
    // The free space the sync server is told about: read in the background now, so the first sync has it.
    thiscomputer::warm();
    #[cfg(windows)]
    log_to_file();
    for m in moved {
        println!("rename: {m}");
    }
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();
    let mut file = None;
    let (mut screen, mut windowed, mut list, mut with_control) = (None, false, false, true);
    let (mut start, mut snapshot, mut download) = (1usize, None, false);
    let (mut remote_port, mut stage_on): (Option<u16>, Option<Option<usize>>) = (None, None);
    let mut remote_pin: Option<String> = None;
    let mut default_transition = 0.5f32;
    let mut no_window = false;
    // The native (Slint) workspace instead of the web one.
    // The native workspace is Church Show's workspace (since 0.28.0); --web opens the old
    // web workspace, kept for now as a fallback and no longer changed.
    let mut native = cfg!(feature = "native-workspace");
    let mut opened: Vec<PathBuf> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--screen" => screen = Some(it.next().ok_or_else(|| anyhow::anyhow!("--screen needs a number"))?.parse()?),
            "--windowed" => windowed = true,
            "--no-control" => with_control = false,
            "--remote" => {
                // Optional port number.
                let port = it.clone().next().and_then(|p| p.parse::<u16>().ok());
                if port.is_some() {
                    it.next();
                }
                remote_port = Some(port.unwrap_or(1025));
            }
            "--remote-pin" => {
                let pin = it.next().ok_or_else(|| anyhow::anyhow!("--remote-pin needs a PIN"))?.trim().to_string();
                anyhow::ensure!(pin.len() >= 4, "--remote-pin must be at least 4 characters");
                remote_pin = Some(pin);
            }
            "--remote-no-pin" => eprintln!("warning: --remote-no-pin is no longer supported: controlling the show always needs the PIN"),
            "--transition" => {
                default_transition = it.next().ok_or_else(|| anyhow::anyhow!("--transition needs seconds"))?.parse()?;
                anyhow::ensure!((0.0..=10.0).contains(&default_transition), "--transition must be 0–10 seconds");
            }
            "--stage" => stage_on = Some(stage_on.flatten()),
            "--stage-screen" => {
                stage_on = Some(Some(it.next().ok_or_else(|| anyhow::anyhow!("--stage-screen needs a number"))?.parse()?))
            }
            "--list-screens" => list = true,
            // Testing: run the workspace server without opening its window.
            "--no-window" => no_window = true,
            "--native" if cfg!(feature = "native-workspace") => native = true,
            "--web" => native = false,
            "--download-media" => download = true,
            "--start" => start = it.next().ok_or_else(|| anyhow::anyhow!("--start needs a slide number"))?.parse()?,
            "--snapshot" => {
                let dir = PathBuf::from(it.next().ok_or_else(|| anyhow::anyhow!("--snapshot needs a directory"))?);
                std::fs::create_dir_all(&dir)?;
                snapshot = Some((dir, Instant::now(), 0));
            }
            // A .bcog opened from Explorer/Finder: show it in the workspace (like a drop).
            _ if opens_in_workspace(a) => opened.push(PathBuf::from(a)),
            _ => file = Some(a.clone()),
        }
    }
    // The native workspace runs on Slint's event loop (made later); the web one on ours.
    let event_loop = if native && !list { None } else { Some(EventLoop::<Ev>::with_user_event().build()?) };
    if list {
        struct Lister;
        impl ApplicationHandler<Ev> for Lister {
            fn resumed(&mut self, el: &ActiveEventLoop) {
                for (i, m) in el.available_monitors().enumerate() {
                    let s = m.size();
                    std::println!("{i}: {} {}x{}", m.name().unwrap_or_default(), s.width, s.height);
                }
                el.exit();
            }
            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
        }
        let Some(event_loop) = event_loop else { return Ok(()) };
        event_loop.run_app(&mut Lister)?;
        return Ok(());
    }
    servicelog::catch_crashes();
    let mut st = settings::Settings::load();
    // Lanes set up on their own (0.47): the first run gives each screen a lane named after it.
    if lanelist::first_run(&mut st) && let Err(e) = st.save() {
        eprintln!("warning: can't save the screens' lanes: {e}");
    }
    // Pictures and videos used to go into a temporary project folder; from now on
    // they go into the real media folder (projects link to them).
    if st.media_folder.as_deref().is_some_and(|f| Path::new(f).starts_with(churchshow::platform::app_dir().join("ProjectWorkspaces"))) {
        st.media_folder = Some(churchshow::platform::default_library().join("Media").display().to_string());
        if let Err(e) = st.save() {
            eprintln!("warning: can't update the media folder setting: {e}");
        }
    }
    if !args.iter().any(|a| a == "--transition") {
        default_transition = st.transition;
    }
    let screen = screen.or(st.output_screen);
    let download = download || st.auto_download;
    if remote_pin.is_none() {
        remote_pin = st.remote_pin.clone();
    }
    let remote_wanted = remote_port.is_some() || (st.remote_at_launch && !safestart::active());
    let remote_port = remote_port.or(Some(st.remote_port));
    let src = match &file {
        Some(f) => {
            let p = std::fs::canonicalize(f).unwrap_or_else(|_| PathBuf::from(f));
            format!("file:{}", p.display())
        }
        None => String::new(),
    };
    let (title, items, mut slides) = if src.is_empty() {
        ("Church Show".to_string(), Vec::new(), Vec::new())
    } else {
        deck::load(&src)?
    };
    if st.ignore_backgrounds {
        deck::strip_backgrounds(&mut slides);
    }
    let raw_slides = slides.clone();
    let main_look = st.main_look.clone();
    deck::apply_look(&mut slides, &main_look);
    // Media check: missing files and cloud placeholders that would stall playback.
    let mut seen = std::collections::HashSet::new();
    for m in slides.iter().filter_map(|s| s.media.as_ref()) {
        match &m.path {
            None if m.original.is_empty() => {}
            None => eprintln!("warning: media not found: {}", m.original),
            Some(path) if seen.insert(path.clone()) && media::is_online_only(path) => {
                if download {
                    println!("downloading (online-only): {}", path.display());
                    media::download_in_background(path.clone());
                } else {
                    eprintln!(
                        "warning: online-only in cloud storage, won't play until downloaded (use --download-media): {}",
                        path.display()
                    );
                }
            }
            _ => {}
        }
    }
    if !slides.is_empty() {
        if items.len() > 1 {
            for (i, name) in items.iter().enumerate() {
                println!("  {}. {name}", i + 1);
            }
        }
        println!("{title} — {} slides", slides.len());
    }
    #[cfg(feature = "native-workspace")]
    let native_queue = std::sync::Arc::new(std::sync::Mutex::new(std::collections::VecDeque::new()));
    let proxy = match &event_loop {
        Some(el) => proxy::Proxy::Winit(el.create_proxy()),
        #[cfg(feature = "native-workspace")]
        None => proxy::Proxy::Queue(native_queue.clone()),
        #[cfg(not(feature = "native-workspace"))]
        None => unreachable!("--native needs the native-workspace feature"),
    };
    // Dock → Quit, logout and shutdown ask the same question as ⌘Q.
    let quitter = proxy.clone();
    terminate::install(Box::new(move || {
        let _ = quitter.send_event(Ev::Menu("quit".into()));
    }));
    let output_at_launch = st.output_at_launch && !safestart::active();
    let test_windows = st.main_window;
    let lan = lan::Lan::start(st.peers_on() && !safestart::active(), st.computer_name.clone().unwrap_or_else(lan::computer_name));
    lan.set_manual(st.manual_peers.clone());
    let shared_settings = Arc::new(std::sync::Mutex::new(st));
    let ui = if with_control {
        let ui = ui::Ui::start(proxy.clone(), shared_settings.clone(), lan.clone())?;
        #[cfg(feature = "sandbox")]
        println!("workspace: {}", ui.url);
        ui.start_update_checks();
        // The library and its folders are ready before the first change.
        let ready = ui.clone();
        std::thread::spawn(move || ready.get_ready());
        // Clips no service has used for 30 days go to Church Show's Trash (nothing is on the screens yet).
        let sweeper = ui.clone();
        std::thread::spawn(move || match sweeper.remove_long_unused_service_clips() {
            Ok(0) => {}
            Ok(n) => println!("moved {n} unused service clip(s) to Church Show's Trash"),
            Err(e) => eprintln!("warning: couldn't check for unused service clips: {e}"),
        });
        // Double-clicked .bcog files (and files dropped on the Dock icon) come in like a Finder drop.
        // Church Show started again while it's open: the same, and the window comes to the front.
        let (again, front) = (ui.clone(), proxy.clone());
        onecopy::on_second_start(Box::new(move |files| {
            if !files.is_empty() {
                again.import_dropped(files);
            }
            let _ = front.send_event(Ev::ComeForward);
        }));
        let opener = ui.clone();
        open_files::install(Box::new(move |paths| opener.import_dropped(paths)));
        if !opened.is_empty() {
            ui.import_dropped(std::mem::take(&mut opened));
        }
        Some(ui)
    } else {
        None
    };
    // The native workspace makes its event loop later, and attaches these then.
    if event_loop.is_some() {
        terminate::attach();
        open_files::attach();
    }
    let mut app = App {
        output_on: !src.is_empty() || output_at_launch,
        src,
        settings: shared_settings,
        screens: Vec::new(),
        menu: None,
        lan: lan.clone(),
        bonjour: None,
        channels: Vec::new(),
        lanes: Default::default(),
        countdown_up: false,
        looping: None,
        lane_sig: None,
        lane_recheck: false,
        lane_section: None,
        vmix: Default::default(),
        lane_plans: Default::default(),
        alert: None,
        main_alert: None,
        stage_msg: None,
        item_nostage: Vec::new(),
        extras: Vec::new(),
        output_errors: Default::default(),
        extras_dirty: Cell::new(true),
        last_extras: Instant::now(),
        main_dirty: Cell::new(false),
        main_lane_seq: 0,
        extras_now: Cell::new(false),
        raw_slides,
        deck_gen: 1,
        main_media: main_look.media,
        no_window,
        main_hold: None,
        main_label: String::new(),
        chan_drawn: Default::default(),
        chan_sent: Default::default(),
        main_src: (String::new(), 0),
        unplanned: None,
        media_hidden: None,
        reloading: false,
        undoing: false,
        last_main_frame: None,
        last_synced: (0, (None, false, false, 0, None)),
        last_windowed: test_windows,
        item_routes: Vec::new(),
        quit_asked: None,
        terminating: false,
        main_excluded: false,
        action: (0, String::new()),
        proxy,
        ui,
        workspace: None,
        edits: 0,
        displays: 1,
        preview_dirty: Cell::new(true),
        last_preview: Instant::now() - Duration::from_secs(1),
        last_main_lane_preview: None,
        remote_port: remote_port.unwrap_or(1025),
        remote_pin,
        remote_info: None,
        remote_qr: None,
        audio_name: None,
        title,
        items,
        slides,
        index: 0,
        shown: None,
        slide_cleared: false,
        steps: 0,
        black: false,
        paused: false,
        held: false,
        media: None,
        #[cfg(any(target_os = "macos", windows))]
        audio: None,
        #[cfg(any(target_os = "macos", windows))]
        audio_path: None,
        audio_paused: false,
        video_level: 1.0,
        video_muted: false,
        audio_fade: None,
        screen,
        windowed,
        renderer: Renderer::new(),
        output: None,
        slide_layer: None,
        start: start.saturating_sub(1),
        snapshot,
        composed: None,
        pin_required: false,
        shared: None,
        stage_on,
        stage: None,
        last_stage_frame: None,
        last_tick_second: 0,
        frames: Default::default(),
        logged: None,
        last_publish: Instant::now(),
        default_transition,
        slide_prev: None,
        slide_fade: None,
        slide_effect: Default::default(),
        trivia: None,
        #[cfg(any(target_os = "macos", windows))]
        trivia_sound: None,
        slide_dur: 0.0,
        native: false,
        media_prev: None,
        media_fade: None,
        black_from: 0.0,
        black_fade: None,
    };
    if remote_wanted {
        app.start_remote(true);
    }
    match event_loop {
        Some(event_loop) => event_loop.run_app(&mut app)?,
        #[cfg(feature = "native-workspace")]
        None => {
            app.native = true;
            let ran = native::run(app, native_queue);
            servicelog::quit();
            ran?;
        }
        #[cfg(not(feature = "native-workspace"))]
        None => {}
    }
    Ok(())
}

/// Windows: the workspace window needs Microsoft's WebView2 Runtime. Without it,
/// say so and offer the download page, then quit (there'd be nothing to use).
#[cfg(windows)]
fn webview2_missing() {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONWARNING, MB_YESNO};
    use windows::core::HSTRING;
    let text = HSTRING::from(
        "Church Show needs the Microsoft Edge WebView2 Runtime, which isn't installed on this PC.\n\nOpen the download page now?",
    );
    let answer = unsafe { MessageBoxW(None, &text, &HSTRING::from("Church Show"), MB_YESNO | MB_ICONWARNING) };
    if answer == IDYES {
        churchshow::platform::open("https://developer.microsoft.com/microsoft-edge/webview2/");
    }
    std::process::exit(1);
}

/// A video-style trivia slide on screen.
struct TriviaClock {
    index: usize,
    start: Instant,
    /// How long the slide stays up.
    secs: f32,
    /// A question (it shows the timer bar), or an answer.
    ask: bool,
    theme: churchshow::trivia::Theme,
    /// Its tick and chime are on.
    sound: bool,
    /// The last second that ticked.
    ticked: Option<i64>,
}

/// Video-style trivia: a soft glow drifts over the slide, and on a question a bar fills as
/// the think time runs out, with the seconds left in the top corner.
fn draw_trivia_motion(r: &mut Renderer, out: &mut Image, area: PxRect, elapsed: f32, secs: f32, ask: bool, theme: churchshow::trivia::Theme) {
    use churchshow::scene::{Gradient, GradientKind, Paint};
    use churchshow::trivia::Theme;
    let (w, h) = (area.w(), area.h());
    let light = matches!(theme, Theme::Light | Theme::Parchment);
    // The glow goes round slowly (once every 18 seconds).
    let a = elapsed / 18.0 * std::f32::consts::TAU;
    let size = h * 1.1;
    let (cx, cy) = (area.x0 + w * (0.5 + 0.32 * a.cos()), area.y0 + h * (0.45 + 0.25 * (2.0 * a).sin()));
    let glow = if light { Rgba(1.0, 1.0, 1.0, 0.35) } else { Rgba(1.0, 1.0, 1.0, 0.10) };
    let paint = Paint::Gradient(Gradient { kind: GradientKind::Radial, angle: 0.0, stops: vec![(0.0, glow), (0.7, Rgba(1.0, 1.0, 1.0, 0.0))] });
    out.fill(PxRect::new(cx - size / 2.0, cy - size / 2.0, size, size), area, &paint, 1.0, &mut r.images);
    if !ask {
        return;
    }
    let accent = match theme {
        Theme::Midnight => Rgba(0.96, 0.72, 0.30, 1.0),
        Theme::Gameshow => Rgba(1.0, 0.82, 0.25, 1.0),
        Theme::Parchment => Rgba(0.48, 0.31, 0.11, 1.0),
        Theme::Light => Rgba(0.23, 0.44, 0.97, 1.0),
        Theme::Kids => Rgba(0.14, 0.07, 0.29, 1.0),
    };
    let track = if light || theme == Theme::Kids { Rgba(0.0, 0.0, 0.0, 0.12) } else { Rgba(1.0, 1.0, 1.0, 0.16) };
    let k = (elapsed / secs).clamp(0.0, 1.0);
    let bar = PxRect::new(area.x0 + w * 0.08, area.y0 + h * 0.925, w * 0.84, (h * 0.014).max(3.0));
    out.fill_color(bar, track);
    out.fill_color(PxRect::new(bar.x0, bar.y0, bar.w() * k, bar.h()), accent);
    let left = (secs - elapsed).ceil().max(0.0) as i64;
    let size = h * 0.075;
    r.draw_label(out, PxRect::new(area.x0 + w * 0.76, area.y0 + h * 0.05, w * 0.16, size * 1.3), &left.to_string(), size, accent, true, churchshow::rtf::Align::Right);
}

#[cfg(test)]
mod live_follow_tests {
    use super::{deck::Slide, follow_slide, same_items};

    #[test]
    fn team_playback_follows_the_same_item_when_duplicate_sources_trade_places() {
        let mut before = [slide(0, "file:same.bcog", "first-slide"), slide(1, "file:same.bcog", "first-slide")];
        before[0].team_item_id = Some("item-a".into());
        before[1].team_item_id = Some("item-b".into());
        let mut after = [before[1].clone(), before[0].clone()];
        after[0].item = 0;
        after[1].item = 1;
        assert_eq!(follow_slide(&before, 1, &after), Some(0));
    }

    fn slide(item: usize, source: &str, uuid: &str) -> Slide {
        Slide { group: String::new(), text: String::new(), notes: String::new(), uuid: uuid.into(), group_color: None, scene: None, media: None, item, transition: None, effect: None, source: source.into(), team_item_id: None, service_item: None }
    }

    // A service: a song (2 slides), trivia (2 slides), the sermon (2 slides).
    fn service() -> Vec<Slide> {
        vec![slide(0, "song", "a"), slide(0, "song", "b"), slide(1, "trivia", "t1"), slide(1, "trivia", "t2"), slide(2, "sermon", "s1"), slide(2, "sermon", "s2")]
    }

    #[test]
    fn a_removed_item_that_was_up_is_gone() {
        let old = service();
        let fresh = vec![slide(0, "song", "a"), slide(0, "song", "b"), slide(1, "sermon", "s1"), slide(1, "sermon", "s2")];
        assert_eq!(follow_slide(&old, 3, &fresh), None, "trivia was up: it leaves the screens");
        assert_eq!(follow_slide(&old, 5, &fresh), Some(3), "the sermon stays on its slide");
    }

    #[test]
    fn the_live_slide_follows_its_item_when_others_move_or_change() {
        let old = service();
        let moved = vec![slide(0, "sermon", "s1"), slide(0, "sermon", "s2"), slide(1, "song", "a"), slide(1, "song", "b"), slide(2, "trivia", "t1"), slide(2, "trivia", "t2")];
        assert_eq!(follow_slide(&old, 1, &moved), Some(3));
        // New trivia questions (new ids): the same place in the same item.
        let reshuffled = vec![slide(0, "song", "a"), slide(0, "song", "b"), slide(1, "trivia", "x1"), slide(1, "trivia", "x2"), slide(2, "sermon", "s1"), slide(2, "sermon", "s2")];
        assert_eq!(follow_slide(&old, 3, &reshuffled), Some(3));
    }

    #[test]
    fn the_live_words_stay_up_when_slides_are_dragged() {
        let words = |item: usize, source: &str, uuid: &str, text: &str| Slide { text: text.into(), team_item_id: Some(format!("item-{item}")), ..slide(item, source, uuid) };
        let old = vec![words(0, "song", "a", "Verse 1"), words(0, "song", "b", "Chorus"), words(0, "song", "c", "Verse 2"), words(0, "song", "d", "Chorus")];
        // The service's own copy of the song has new ids.
        let moved = vec![words(0, "file", "n3", "Verse 2"), words(0, "file", "n1", "Verse 1"), words(0, "file", "n2", "Chorus"), words(0, "file", "n4", "Chorus")];
        assert_eq!(follow_slide(&old, 0, &moved), Some(1));
        assert_eq!(follow_slide(&old, 1, &moved), Some(2), "the first chorus");
        assert_eq!(follow_slide(&old, 3, &moved), Some(3), "the second chorus");
        // Dragged out into a group of its own.
        let out = vec![words(0, "file", "n1", "Verse 1"), words(0, "file", "n2", "Chorus"), words(0, "file", "n4", "Chorus"), words(1, "file", "m", "Verse 2")];
        assert_eq!(follow_slide(&old, 2, &out), Some(3));
        // Its words were edited, or it was deleted: the same place.
        let edited = vec![words(0, "file", "n1", "New words"), words(0, "file", "n2", "Chorus"), words(0, "file", "n3", "Verse 2"), words(0, "file", "n4", "Chorus")];
        assert_eq!(follow_slide(&old, 0, &edited), Some(0));
        assert_eq!(follow_slide(&old, 0, &edited[1..]), Some(0));
    }

    #[test]
    fn a_presentation_twice_matches_copy_to_copy() {
        let old = vec![slide(0, "song", "a"), slide(1, "song", "a"), slide(2, "sermon", "s1")];
        let first_removed = vec![slide(0, "song", "a"), slide(1, "sermon", "s1")];
        assert_eq!(follow_slide(&old, 0, &first_removed), Some(0));
        assert_eq!(follow_slide(&old, 1, &first_removed), None, "the second copy is gone");
    }

    #[test]
    fn same_items_ignores_nothing_that_is_shown() {
        assert!(same_items(&service(), &service()));
        let mut other = service();
        other.pop();
        assert!(!same_items(&service(), &other));
    }
}
