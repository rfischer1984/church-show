//! vMix control (docs/vmix.md). Church Show asks a vMix on the same computer (or another one)
//! over its web API to start and stop the stream and recording, to show the right input for
//! the section on screen and to mute the sound board's input for the stream.
//!
//! Every call to vMix is made on one background thread with short timeouts; the rest of the
//! app only sends it a message or reads the last state it saw, so vMix being off, slow or
//! gone never slows a slide. The "stream controller" is a small trait so another program
//! (OBS) can be added later behind the same button; vMix is the only one.
//!
//! The settings are in vmix.json next to settings.json (settings.json itself is untouched, so
//! older files load as they are).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Seconds between pressing Go live and the stream starting.
pub const COUNTDOWN_SECS: u64 = 10;

// ---------------------------------------------------------------- settings

/// An input in vMix, remembered by its key (stays when it is renamed) and its title (for people).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InputRef {
    pub key: String,
    pub title: String,
}

/// What vMix shows while a section is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shows {
    /// Church Show's picture (its NDI input), full screen. A Stream lane gives it the countdown, a
    /// "Thanks for joining" slide and so on.
    Slides,
    Camera,
    /// The camera, with Church Show's picture over it while a Bible verse is up.
    CameraVerse,
    /// The hold screen input.
    Hold,
    /// vMix's picture is left as it is.
    #[serde(other)]
    Nothing,
}

impl Shows {
    pub const ALL: [Shows; 5] = [Shows::Slides, Shows::Camera, Shows::CameraVerse, Shows::Hold, Shows::Nothing];

    pub fn label(self) -> &'static str {
        match self {
            Shows::Slides => "Slides full screen",
            Shows::Camera => "Camera",
            Shows::CameraVerse => "Camera, slides small when a verse is up",
            Shows::Hold => "Hold screen",
            Shows::Nothing => "Leave as it is",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Shows::Slides => "slides",
            Shows::Camera => "camera",
            Shows::CameraVerse => "camera_verse",
            Shows::Hold => "hold",
            Shows::Nothing => "nothing",
        }
    }

    pub fn parse(s: &str) -> Shows {
        Shows::ALL.into_iter().find(|k| k.key() == s).unwrap_or(Shows::Nothing)
    }
}

/// The program that makes the stream. OBS Studio is only a placeholder in 0.40.0: nothing is ever sent to it.
/// Off: Church Show controls no stream and the Go live button is hidden (a Mac starts this way; vMix only runs on Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Software {
    Off,
    Obs,
    #[default]
    #[serde(other)]
    Vmix,
}

impl Software {
    pub fn label(self) -> &'static str {
        match self {
            Software::Vmix => "vMix",
            Software::Obs => "OBS Studio",
            Software::Off => "None",
        }
    }
}

/// One row of the table: what vMix does while the section with this name is on screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub section: String,
    pub shows: Shows,
    /// The stream hears the sound board (false mutes its input in vMix; the room still hears it).
    pub sound: bool,
}

impl Default for Row {
    fn default() -> Row {
        Row { section: String::new(), shows: Shows::Nothing, sound: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Which program Church Show controls ("vmix", "obs" or "off"); older files have none and mean vMix.
    #[serde(default)]
    pub software: Software,
    /// The computer running vMix; empty = this computer.
    pub host: String,
    pub port: u16,
    pub camera: Option<InputRef>,
    /// Church Show's NDI input in vMix.
    pub slides: Option<InputRef>,
    /// The sound board's input.
    pub sound: Option<InputRef>,
    /// A picture for "Hold screen" rows (any vMix input).
    pub hold: Option<InputRef>,
    pub rows: Vec<Row>,
}

impl Default for Config {
    fn default() -> Config {
        let row = |s: &str, shows, sound| Row { section: s.into(), shows, sound };
        Config {
            software: if cfg!(target_os = "macos") { Software::Off } else { Software::Vmix },
            host: String::new(),
            port: 8088,
            camera: None,
            slides: None,
            sound: None,
            hold: None,
            rows: vec![
                row("Pre-Service", Shows::Slides, false),
                row("Worship", Shows::Hold, false),
                row("Announcements", Shows::Slides, true),
                row("Message", Shows::CameraVerse, true),
                row("Response", Shows::Hold, false),
                row("Post-Service", Shows::Slides, false),
            ],
        }
    }
}

impl Config {
    pub fn address(&self) -> String {
        let host = self.host.trim();
        format!("{}:{}", if host.is_empty() { "127.0.0.1" } else { host }, self.port)
    }

    /// vMix is set to run on this computer.
    fn on_this_computer(&self) -> bool {
        matches!(self.host.trim().to_ascii_lowercase().as_str(), "" | "localhost" | "127.0.0.1" | "::1")
    }

    /// On a Mac, vMix on this computer can't be right (it only runs on Windows): off. A vMix on another computer stays.
    fn settle(mut self, mac: bool) -> Config {
        if mac && self.software == Software::Vmix && self.on_this_computer() {
            self.software = Software::Off;
        }
        self
    }

    /// The table row for a section name (case aside).
    pub fn row_for(&self, section: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.section.trim().eq_ignore_ascii_case(section.trim()))
    }

    /// Checks values; a message for the first bad one.
    pub fn validate(&mut self) -> Result<(), String> {
        self.host = self.host.trim().to_string();
        let bad_address = "The vMix address is a name or an IP address like 192.168.1.20, or empty for this computer.";
        // "192.168.1.20:8088" typed as the address: the part after the colon is the port.
        if let Some((host, port)) = self.host.clone().split_once(':') {
            match port.trim().parse::<u16>() {
                Ok(p) if p > 0 && !host.trim().is_empty() => {
                    self.host = host.trim().to_string();
                    self.port = p;
                }
                _ => return Err(bad_address.into()),
            }
        }
        if self.host.len() > 255 || self.host.contains(|c: char| c.is_whitespace() || c == '/' || c == '?' || c == '#' || c == '@') {
            return Err(bad_address.into());
        }
        if cfg!(target_os = "macos") && self.software == Software::Vmix && self.on_this_computer() {
            return Err("vMix doesn't run on a Mac. In Settings → Streaming, enter the address of the PC running vMix, or set Streaming software to None.".into());
        }
        if self.port == 0 {
            return Err("The vMix port is a number such as 8088.".into());
        }
        self.rows.retain(|r| !r.section.trim().is_empty());
        self.rows.truncate(50);
        Ok(())
    }
}

fn path() -> PathBuf {
    churchshow::platform::app_dir().join("vmix.json")
}

/// False switches vMix and OBS off and hides them: no thread starts, nothing is sent, and no button, menu line or
/// Settings page shows. The saved vmix.json stays as it is. Off since 0.89.0.
pub const FEATURE: bool = false;

pub fn read() -> Config {
    let saved = read_checked().unwrap_or_default();
    if FEATURE { saved } else { Config { software: Software::Off, ..saved } }
}

fn read_checked() -> anyhow::Result<Config> {
    match std::fs::read(path()) {
        Ok(b) => serde_json::from_slice::<Config>(&b).map(|c| c.settle(cfg!(target_os = "macos"))).map_err(|e| anyhow::anyhow!("vmix.json can't be read ({e}), so it was left as it is. Fix or remove the file, then try again")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

/// Changes the stored settings (`f` gets them), saves them and tells the background thread.
/// A damaged vmix.json is never written over.
pub fn change<T>(f: impl FnOnce(&mut Config) -> T) -> anyhow::Result<T> {
    let mut c = read_checked()?;
    let out = f(&mut c);
    c.validate().map_err(|e| anyhow::anyhow!(e))?;
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(&c)?)?;
    handle().send(Cmd::Config(c));
    Ok(out)
}

// ---------------------------------------------------------------- what vMix says

#[derive(Debug, Clone, PartialEq)]
pub struct InputInfo {
    pub key: String,
    pub number: u32,
    pub title: String,
    pub kind: String,
}

/// vMix's state as far as Church Show cares.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub version: String,
    pub inputs: Vec<InputInfo>,
    pub streaming: bool,
    pub recording: bool,
}

impl State {
    /// "28" from "28.0.0.39".
    pub fn major(&self) -> &str {
        self.version.split('.').next().unwrap_or("").trim()
    }
}

/// Reads vMix's /api XML (the fields it uses: version, inputs, streaming, recording).
pub fn parse_state(xml: &str) -> Result<State, String> {
    use quick_xml::Reader;
    use quick_xml::events::Event;
    let mut r = Reader::from_str(xml);
    let mut st = State::default();
    let mut path: Vec<String> = Vec::new();
    let mut seen_root = false;
    loop {
        match r.read_event() {
            Err(e) => return Err(format!("vMix sent something Church Show can't read ({:#})", anyhow::Error::from(e))),
            Ok(Event::Eof) => break,
            Ok(ev @ (Event::Start(_) | Event::Empty(_))) => {
                let (e, empty) = match &ev {
                    Event::Start(e) => (e, false),
                    Event::Empty(e) => (e, true),
                    _ => unreachable!(),
                };
                let name = e.name().as_ref().to_string();
                if path.is_empty() {
                    if name != "vmix" {
                        return Err("That address answered, but it isn't vMix.".into());
                    }
                    seen_root = true;
                }
                if name == "input" && path.last().map(String::as_str) == Some("inputs") {
                    let mut i = InputInfo { key: String::new(), number: 0, title: String::new(), kind: String::new() };
                    for a in e.attributes().flatten() {
                        let v = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default();
                        match a.key.as_ref() {
                            "key" => i.key = v,
                            "number" => i.number = v.parse().unwrap_or(0),
                            "title" => i.title = v,
                            "type" => i.kind = v,
                            _ => {}
                        }
                    }
                    st.inputs.push(i);
                }
                if !empty {
                    path.push(name);
                }
            }
            Ok(Event::End(_)) => {
                path.pop();
            }
            Ok(Event::Text(t)) => {
                let text = t.trim().to_string();
                if path.len() == 2 && path[0] == "vmix" {
                    match path[1].as_str() {
                        "version" => st.version = text,
                        "streaming" => st.streaming |= text.eq_ignore_ascii_case("true"),
                        "recording" => st.recording = text.eq_ignore_ascii_case("true"),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    if !seen_root {
        return Err("That address answered, but it isn't vMix.".into());
    }
    Ok(st)
}

// ---------------------------------------------------------------- the stream controller

/// One function call to the program that makes the stream.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub function: String,
    pub input: Option<String>,
}

impl Call {
    pub fn new(function: &str, input: Option<&str>) -> Call {
        Call { function: function.into(), input: input.map(str::to_string) }
    }
}

/// What the stream button needs from the program behind it. vMix is the only one today; OBS can
/// implement the same trait later.
pub trait StreamController: Send {
    /// Reads the program's state; an error is why it can't be reached.
    fn state(&mut self) -> Result<State, String>;
    /// Runs one function; an error is why it didn't work.
    fn call(&mut self, call: &Call) -> Result<(), String>;
    fn start_stream(&mut self) -> Call;
    fn stop_stream(&mut self) -> Call;
    fn start_recording(&mut self) -> Call;
    fn stop_recording(&mut self) -> Call;
}

/// vMix over its web API.
pub struct Vmix {
    base: String,
    http: reqwest::blocking::Client,
}

impl Vmix {
    pub fn new(cfg: &Config) -> Vmix {
        let http = reqwest::blocking::Client::builder().connect_timeout(Duration::from_millis(800)).timeout(Duration::from_millis(2500)).no_proxy().build().expect("an HTTP client");
        Vmix { base: format!("http://{}/api", cfg.address()), http }
    }
}

impl StreamController for Vmix {
    fn state(&mut self) -> Result<State, String> {
        let resp = self.http.get(&self.base).send().map_err(|e| why(&e))?;
        if !resp.status().is_success() {
            return Err(format!("vMix answered with an error ({})", resp.status()));
        }
        parse_state(&resp.text().map_err(|e| why(&e))?)
    }

    fn call(&mut self, call: &Call) -> Result<(), String> {
        let mut q: Vec<(&str, &str)> = vec![("Function", call.function.as_str())];
        if let Some(i) = &call.input {
            q.push(("Input", i.as_str()));
        }
        let resp = self.http.get(format!("{}/", self.base)).query(&q).send().map_err(|e| why(&e))?;
        if resp.status().is_success() { Ok(()) } else { Err(format!("vMix couldn't do {} ({})", call.function, resp.status())) }
    }

    fn start_stream(&mut self) -> Call {
        Call::new("StartStreaming", None)
    }
    fn stop_stream(&mut self) -> Call {
        Call::new("StopStreaming", None)
    }
    fn start_recording(&mut self) -> Call {
        Call::new("StartRecording", None)
    }
    fn stop_recording(&mut self) -> Call {
        Call::new("StopRecording", None)
    }
}

/// OBS Studio, for later: it answers nothing and is never contacted. When OBS control is built, this is the
/// type that gets the WebSocket code; the button, countdown, questions and table don't change.
pub struct Obs;

impl StreamController for Obs {
    fn state(&mut self) -> Result<State, String> {
        Err("OBS control is coming in a later version".into())
    }
    fn call(&mut self, _: &Call) -> Result<(), String> {
        Err("OBS control is coming in a later version".into())
    }
    fn start_stream(&mut self) -> Call {
        Call::new("StartStream", None)
    }
    fn stop_stream(&mut self) -> Call {
        Call::new("StopStream", None)
    }
    fn start_recording(&mut self) -> Call {
        Call::new("StartRecord", None)
    }
    fn stop_recording(&mut self) -> Call {
        Call::new("StopRecord", None)
    }
}

/// The controller for the program the settings name.
pub fn controller(cfg: &Config) -> Box<dyn StreamController> {
    match cfg.software {
        Software::Vmix => Box::new(Vmix::new(cfg)),
        // Neither answers or sends anything.
        Software::Obs | Software::Off => Box::new(Obs),
    }
}

/// A short, plain reason a request failed (with the system's own words in brackets, to help find the cause).
fn why(e: &reqwest::Error) -> String {
    let mut cause = String::new();
    let mut src = std::error::Error::source(e);
    while let Some(s) = src {
        cause = s.to_string();
        src = s.source();
    }
    let detail = if cause.is_empty() { String::new() } else { format!(" ({cause})") };
    if e.is_connect() {
        format!("nothing is listening there{detail}. Is vMix running, with its web controller on in Settings → Web Controller?")
    } else if e.is_timeout() {
        "vMix didn't answer in time".into()
    } else {
        format!("vMix can't be reached{detail}")
    }
}

/// "Connected to vMix 28" (or the reason), and what vMix has, for the pickers.
pub fn test_connection(cfg: &Config) -> Result<State, String> {
    Vmix::new(cfg).state().map_err(|e| format!("Can't connect to vMix at {}: {e}", cfg.address()))
}

// ---------------------------------------------------------------- the service's side

/// What vMix is told when the running section changes: its row's plan, or, for a section with no row
/// (or when nothing runs any more, `row` None), only Church Show's picture taken off the camera if it put it there.
pub fn plan_section(cfg: &Config, row: Option<(Shows, bool)>, verse_up: bool, overlay_was_on: bool) -> (Vec<Call>, bool) {
    match row {
        Some((shows, sound)) => plan(cfg, shows, sound, verse_up, overlay_was_on),
        None if overlay_was_on => (vec![Call::new("OverlayInput1Out", None)], false),
        None => (Vec::new(), false),
    }
}

/// The switch to make when `newer` replaces a switch not made yet (only the newest is made): `newer`,
/// plus taking Church Show's picture off the camera when the older one would have and `newer`, planned as
/// if it had been, says nothing about it.
pub fn newest(older: Option<Vec<Call>>, mut newer: Vec<Call>) -> Vec<Call> {
    let took_down = older.is_some_and(|o| o.iter().any(|c| c.function == "OverlayInput1Out"));
    if took_down && !newer.iter().any(|c| c.function.starts_with("OverlayInput1")) {
        let at = newer.iter().position(|c| c.function.starts_with("Audio")).unwrap_or(newer.len());
        newer.insert(at, Call::new("OverlayInput1Out", None));
    }
    newer
}

/// What the section on screen asks of vMix, as calls. `overlay_was_on` is whether Church Show put
/// its picture over the camera before (so it only takes down what it put up).
pub fn plan(cfg: &Config, shows: Shows, sound: bool, verse_up: bool, overlay_was_on: bool) -> (Vec<Call>, bool) {
    let key = |i: &Option<InputRef>| i.as_ref().map(|i| i.key.clone()).filter(|k| !k.is_empty());
    let mut calls = Vec::new();
    let mut overlay = false;
    let mut cut = |i: Option<String>| {
        if let Some(i) = i {
            calls.push(Call::new("CutDirect", Some(&i)));
        }
    };
    match shows {
        Shows::Slides => cut(key(&cfg.slides)),
        Shows::Camera => cut(key(&cfg.camera)),
        Shows::Hold => cut(key(&cfg.hold)),
        Shows::CameraVerse => {
            cut(key(&cfg.camera));
            overlay = verse_up && key(&cfg.slides).is_some();
        }
        Shows::Nothing => {}
    }
    if overlay {
        calls.push(Call::new("OverlayInput1In", key(&cfg.slides).as_deref()));
    } else if overlay_was_on {
        calls.push(Call::new("OverlayInput1Out", None));
    }
    if let Some(s) = key(&cfg.sound) {
        calls.push(Call::new(if sound { "AudioOn" } else { "AudioOff" }, Some(&s)));
    }
    (calls, overlay)
}

/// What a service's section says about vMix: the table's row, unless the section's own
/// "vmix" heading field overrides it ({"shows": "camera", "sound": false}; either may be left out).
pub fn row_for_section(cfg: &Config, name: &str, own: Option<&serde_json::Value>) -> Option<(Shows, bool)> {
    let base = cfg.row_for(name);
    let shows = own.and_then(|o| o["shows"].as_str()).map(Shows::parse).or(base.map(|r| r.shows));
    let sound = own.and_then(|o| o["sound"].as_bool()).or(base.map(|r| r.sound));
    match (shows, sound) {
        (None, None) => None,
        (s, snd) => Some((s.unwrap_or(Shows::Nothing), snd.unwrap_or(true))),
    }
}

/// A question to put at the bottom of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nudge {
    /// "The message is starting. Go live?"
    GoLive,
    /// "The message has ended. Stop the stream?"
    Stop,
}

impl Nudge {
    pub fn text(self) -> &'static str {
        match self {
            Nudge::GoLive => "The message is starting. Go live?",
            Nudge::Stop => "The message has ended. Stop the stream?",
        }
    }
    pub fn yes(self) -> &'static str {
        match self {
            Nudge::GoLive => "Go live",
            Nudge::Stop => "Stop",
        }
    }
}

/// A section as the nudges see it.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionRef {
    pub key: String,
    pub is_message: bool,
}

/// The nudge for the running section changing from `before` to `now`. Never automatic: it only asks.
pub fn nudge(before: Option<&SectionRef>, now: &SectionRef, live: bool, reachable: bool) -> Option<Nudge> {
    if before.is_some_and(|b| b.key == now.key) {
        return None;
    }
    if now.is_message && !live && reachable {
        return Some(Nudge::GoLive);
    }
    if before.is_some_and(|b| b.is_message) && !now.is_message && live {
        return Some(Nudge::Stop);
    }
    None
}

// ---------------------------------------------------------------- the background thread

/// What the rest of the app may read.
#[derive(Debug, Clone, Default)]
pub struct Shared {
    /// Which program is chosen (OBS is a placeholder: the button says so and nothing is sent).
    pub software: Software,
    /// Answering: false until the first answer, and again only after `MISSES_UNTIL_OFF` missed looks in a row.
    pub reachable: bool,
    pub state: State,
    /// When Church Show first saw the stream running (kept while vMix misses a look or two).
    pub live_since: Option<Instant>,
    /// The 10-second countdown ends then.
    pub countdown_until: Option<Instant>,
    /// StartStreaming was sent then, and vMix hasn't said yet that the stream runs ("Starting…").
    pub starting: Option<Instant>,
    /// A question waiting at the bottom.
    pub nudge: Option<Nudge>,
    /// Something went wrong that the person should hear once (stream didn't start…).
    pub problem: Option<String>,
    /// The last Test connection: Ok("Connected to vMix 28") with the inputs, or why not.
    pub test: Option<Result<(String, Vec<InputInfo>), String>>,
}

/// Looks at vMix that may fail in a row before it counts as off (one missed answer is a blip, not vMix gone).
pub const MISSES_UNTIL_OFF: u32 = 3;
/// How long "Starting…" waits for vMix to say the stream runs.
pub const STARTING_SECS: u64 = 15;

pub enum Cmd {
    Config(Config),
    StartStream,
    StopStream,
    StartRecording,
    StopRecording,
    /// Make vMix match this. Empty cancels a pending switch, retaining required overlay removal.
    Apply(Vec<Call>),
}

/// The shared state, even after a panic on another thread (the button keeps working).
fn lock(m: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The way to vMix, shared by the whole app.
#[derive(Clone)]
pub struct Handle {
    tx: Sender<Cmd>,
    pub shared: Arc<Mutex<Shared>>,
}

impl Handle {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    pub fn get(&self) -> Shared {
        lock(&self.shared).clone()
    }

    /// vMix's inputs for the pickers: what it last said, or what the last Test read.
    pub fn inputs(&self) -> Vec<InputInfo> {
        let s = lock(&self.shared);
        match (&s.test, s.state.inputs.is_empty()) {
            (Some(Ok((_, inputs))), true) => inputs.clone(),
            _ => s.state.inputs.clone(),
        }
    }

    /// Starts the 10 seconds before the stream goes live (does nothing if already counting, starting or live).
    pub fn begin_countdown(&self, now: Instant) {
        let mut s = lock(&self.shared);
        if s.reachable && !s.state.streaming && s.countdown_until.is_none() && s.starting.is_none() {
            s.countdown_until = Some(now + Duration::from_secs(COUNTDOWN_SECS));
        }
    }

    pub fn cancel_countdown(&self) {
        lock(&self.shared).countdown_until = None;
    }

    /// Called often by the window: starts the stream when the countdown ends.
    pub fn tick(&self, now: Instant) {
        let go = {
            let mut s = lock(&self.shared);
            match s.countdown_until {
                Some(t) if now >= t => {
                    s.countdown_until = None;
                    s.starting = Some(now);
                    s.nudge = None;
                    true
                }
                _ => false,
            }
        };
        if go {
            self.send(Cmd::StartStream);
        }
    }

    pub fn set_nudge(&self, n: Option<Nudge>) {
        lock(&self.shared).nudge = n;
    }

    pub fn take_problem(&self) -> Option<String> {
        lock(&self.shared).problem.take()
    }

    pub fn start_test(&self, cfg: Config) {
        let shared = self.shared.clone();
        lock(&shared).test = None;
        std::thread::spawn(move || {
            let r = test_connection(&cfg).map(|s| (format!("Connected to vMix {}", s.major()), s.inputs));
            lock(&shared).test = Some(r);
        });
    }
}

static HANDLE: OnceLock<Handle> = OnceLock::new();

/// The app-wide handle; the background thread starts the first time it is asked for.
pub fn handle() -> &'static Handle {
    HANDLE.get_or_init(|| if FEATURE { spawn(read(), controller) } else { quiet() })
}

/// A handle nobody listens to: what it's sent goes nowhere.
fn quiet() -> Handle {
    Handle { tx: mpsc::channel().0, shared: Arc::new(Mutex::new(Shared { software: Software::Off, ..Shared::default() })) }
}

/// Starts the background thread with a way to make a controller from the settings (tests give a fake).
pub fn spawn(cfg: Config, make: impl Fn(&Config) -> Box<dyn StreamController> + Send + 'static) -> Handle {
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Mutex::new(Shared { software: cfg.software, ..Shared::default() }));
    let h = Handle { tx, shared: shared.clone() };
    std::thread::Builder::new().name("vmix".into()).spawn(move || run(cfg, make, rx, shared)).expect("the vMix thread");
    h
}

/// Everything the app asked for since the thread last looked: the newest settings, the stream and
/// recording buttons in order, and only the newest switch.
#[derive(Default)]
struct Inbox {
    config: Option<Config>,
    stream: Vec<Cmd>,
    apply: Option<Vec<Call>>,
}

impl Inbox {
    fn add(&mut self, c: Cmd) {
        match c {
            Cmd::Config(c) => self.config = Some(c),
            Cmd::Apply(calls) => self.apply = Some(newest(self.apply.take(), calls)),
            c => self.stream.push(c),
        }
    }

    /// Takes in everything already waiting; false when the app has gone.
    fn drain(&mut self, rx: &Receiver<Cmd>) -> bool {
        loop {
            match rx.try_recv() {
                Ok(c) => self.add(c),
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => return false,
            }
        }
    }
}

struct Worker<F> {
    cfg: Config,
    make: F,
    ctl: Box<dyn StreamController>,
    shared: Arc<Mutex<Shared>>,
    /// The switch waiting to be made (while vMix is off, or behind a slow answer).
    pending: Option<Vec<Call>>,
    /// Looks in a row that vMix didn't answer.
    misses: u32,
}

impl<F: Fn(&Config) -> Box<dyn StreamController>> Worker<F> {
    /// New settings first, then the stream and recording buttons (they never wait behind a switch), then the newest switch.
    fn take(&mut self, inbox: Inbox) {
        if let Some(c) = inbox.config {
            self.cfg = c;
            lock(&self.shared).software = self.cfg.software;
            self.ctl = (self.make)(&self.cfg);
            self.misses = 0;
        }
        for c in inbox.stream {
            self.stream(c);
        }
        if let Some(calls) = inbox.apply {
            self.pending = Some(newest(self.pending.take(), calls));
        }
    }

    fn stream(&mut self, c: Cmd) {
        let starting = matches!(c, Cmd::StartStream);
        let (call, what) = match c {
            Cmd::StartStream => (self.ctl.start_stream(), "The stream didn't start"),
            Cmd::StopStream => (self.ctl.stop_stream(), "The stream didn't stop"),
            Cmd::StartRecording => (self.ctl.start_recording(), "Recording didn't start"),
            _ => (self.ctl.stop_recording(), "Recording didn't stop"),
        };
        if let Err(e) = self.ctl.call(&call) {
            let mut s = lock(&self.shared);
            if starting {
                s.starting = None;
            }
            s.problem = Some(format!("{what}: {e}"));
        }
    }

    /// Looks at vMix, makes the waiting switch if it answers, and says how long until the next look
    /// (None: the app has gone).
    fn poll(&mut self, rx: &Receiver<Cmd>) -> Option<Duration> {
        match self.ctl.state() {
            Ok(st) => {
                self.misses = 0;
                self.seen(st);
                if !self.apply_pending(rx) {
                    return None;
                }
                // A newer switch came in while one was being made: look again at once.
                Some(if self.pending.is_some() { Duration::ZERO } else { Duration::from_secs(1) })
            }
            Err(e) => {
                self.misses += 1;
                Some(self.missed(&e))
            }
        }
    }

    fn seen(&mut self, st: State) {
        let mut s = lock(&self.shared);
        s.reachable = true;
        if st.streaming {
            s.live_since.get_or_insert_with(Instant::now);
            // Live (by Church Show or in vMix itself): no countdown or "Starting…" is left over.
            s.countdown_until = None;
            s.starting = None;
        } else {
            s.live_since = None;
            if s.starting.is_some_and(|t| Instant::now().saturating_duration_since(t) >= Duration::from_secs(STARTING_SECS)) {
                s.starting = None;
                s.problem = Some("vMix hasn't started the stream. Check the stream settings in vMix.".into());
            }
        }
        s.state = st;
    }

    /// vMix didn't answer: a blip is waited out; after `MISSES_UNTIL_OFF` in a row it is off, and a countdown or
    /// a stream starting is called off, with a message. Returns the wait before the next look.
    fn missed(&mut self, why: &str) -> Duration {
        if self.misses < MISSES_UNTIL_OFF {
            return Duration::from_secs(1);
        }
        let mut s = lock(&self.shared);
        s.reachable = false;
        s.state.streaming = false;
        s.state.recording = false;
        if s.countdown_until.take().is_some() {
            s.problem = Some(format!("Going live was called off: vMix stopped answering ({why})."));
        }
        if s.starting.take().is_some() {
            s.problem = Some(format!("vMix stopped answering while the stream was starting ({why}). Check vMix."));
        }
        // Quietly: 2, 4, 6… up to 10 seconds between tries.
        Duration::from_secs((2 * (self.misses - MISSES_UNTIL_OFF + 1) as u64).min(10))
    }

    /// Makes the waiting switch, call by call. Before each call it looks for newer requests: stream and
    /// recording buttons go at once, and newer settings or a newer switch take over what is left.
    /// False when the app has gone.
    fn apply_pending(&mut self, rx: &Receiver<Cmd>) -> bool {
        let Some(mut calls) = self.pending.take() else { return true };
        let mut failed = None;
        let mut i = 0;
        while i < calls.len() {
            let mut inbox = Inbox::default();
            if !inbox.drain(rx) {
                return false;
            }
            if inbox.config.is_some() || inbox.apply.is_some() {
                self.pending = Some(calls.split_off(i));
                self.take(inbox);
                return true;
            }
            for c in inbox.stream {
                self.stream(c);
            }
            if let Err(e) = self.ctl.call(&calls[i]) {
                failed.get_or_insert(e);
            }
            i += 1;
        }
        if let Some(e) = failed {
            lock(&self.shared).problem = Some(format!("vMix didn't switch for this section: {e}"));
        }
        true
    }
}

fn run(cfg: Config, make: impl Fn(&Config) -> Box<dyn StreamController>, rx: Receiver<Cmd>, shared: Arc<Mutex<Shared>>) {
    let ctl = make(&cfg);
    let mut w = Worker { cfg, make, ctl, shared, pending: None, misses: 0 };
    let mut wait = Duration::from_millis(200);
    // Waits for a request (or the time to look at vMix again), takes in everything waiting, then looks at vMix:
    // once a second while it answers, less and less often while it doesn't.
    loop {
        let mut inbox = Inbox::default();
        match rx.recv_timeout(wait) {
            Ok(c) => inbox.add(c),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        if !inbox.drain(&rx) {
            return;
        }
        w.take(inbox);
        match w.poll(&rx) {
            Some(d) => wait = d,
            None => return,
        }
    }
}

// ---------------------------------------------------------------- the button

/// What the Go live button looks like.
#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    /// 0 vMix off (gray), 1 ready (red outline), 2 counting down or starting, 3 live (solid red).
    pub kind: u8,
    pub label: String,
}

pub fn clock(secs: u64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60) } else { format!("{}:{:02}", secs / 60, secs % 60) }
}

pub fn button(s: &Shared, now: Instant) -> Button {
    if s.software == Software::Obs {
        return Button { kind: 0, label: "OBS – coming soon".into() };
    }
    if !s.reachable {
        return Button { kind: 0, label: "vMix off".into() };
    }
    if let Some(t) = s.countdown_until {
        let left = t.saturating_duration_since(now).as_secs_f32().ceil() as u64;
        return Button { kind: 2, label: format!("Going live in {left}… Cancel") };
    }
    if s.starting.is_some() && !s.state.streaming {
        return Button { kind: 2, label: "Starting…".into() };
    }
    if s.state.streaming {
        let secs = s.live_since.map_or(0, |t| now.saturating_duration_since(t).as_secs());
        return Button { kind: 3, label: format!("LIVE {}{}", clock(secs), if s.state.recording { " · REC" } else { "" }) };
    }
    Button { kind: 1, label: "Go live".into() }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A pretend vMix: serves /api state and records every function call.
    pub struct Fake {
        pub port: u16,
        pub calls: Arc<Mutex<Vec<String>>>,
        pub streaming: Arc<Mutex<bool>>,
        pub delay_ms: Arc<Mutex<u64>>,
        /// Looks at the state to leave unanswered (the connection just closes), as a vMix that misses some.
        pub drop_state: Arc<Mutex<u32>>,
        pub state_reads: Arc<Mutex<u32>>,
    }

    pub fn fake() -> Fake {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let f = Fake { port, calls: Default::default(), streaming: Default::default(), delay_ms: Default::default(), drop_state: Default::default(), state_reads: Default::default() };
        let (calls, streaming, delay, drops, reads) = (f.calls.clone(), f.streaming.clone(), f.delay_ms.clone(), f.drop_state.clone(), f.state_reads.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (calls, streaming, delay, drops, reads) = (calls.clone(), streaming.clone(), delay.clone(), drops.clone(), reads.clone());
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = req.split_whitespace().nth(1).unwrap_or("/").to_string();
                    std::thread::sleep(Duration::from_millis(*delay.lock().unwrap()));
                    let body = if let Some(q) = target.strip_prefix("/api/?") {
                        let f = q.split('&').find_map(|p| p.strip_prefix("Function=")).unwrap_or("");
                        let i = q.split('&').find_map(|p| p.strip_prefix("Input=")).map(|i| format!(" {i}")).unwrap_or_default();
                        match f {
                            "StartStreaming" => *streaming.lock().unwrap() = true,
                            "StopStreaming" => *streaming.lock().unwrap() = false,
                            _ => {}
                        }
                        calls.lock().unwrap().push(format!("{f}{i}"));
                        String::new()
                    } else {
                        *reads.lock().unwrap() += 1;
                        let mut d = drops.lock().unwrap();
                        if *d > 0 {
                            *d -= 1;
                            return;
                        }
                        xml(*streaming.lock().unwrap())
                    };
                    let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        f
    }

    pub fn xml(streaming: bool) -> String {
        format!(
            r#"<vmix><version>28.0.0.39</version><edition>Pro</edition><inputs>
<input key="aaaa-1" number="1" type="Capture" title="Camera 1" state="Running" muted="False">Camera 1</input>
<input key="aaaa-2" number="2" type="NDI" title="CHURCH-PC (Church Show)" state="Running" muted="False">CHURCH-PC (Church Show)</input>
<input key="aaaa-3" number="3" type="AudioCapture" title="Sound Board" state="Running" muted="False">Sound Board</input>
<input key="aaaa-4" number="4" type="Colour" title="Hold &amp; Wait" state="Running" muted="False" />
</inputs><overlays><overlay number="1" /></overlays><preview>1</preview><active>2</active>
<fadeToBlack>False</fadeToBlack><recording>False</recording><external>False</external><streaming>{}</streaming></vmix>"#,
            if streaming { "True" } else { "False" }
        )
    }

    pub fn cfg(port: u16) -> Config {
        let r = |k: &str, t: &str| Some(InputRef { key: k.into(), title: t.into() });
        Config { software: Software::Vmix, port, camera: r("aaaa-1", "Camera 1"), slides: r("aaaa-2", "Church Show"), sound: r("aaaa-3", "Sound Board"), hold: r("aaaa-4", "Hold"), ..Config::default() }
    }

    pub fn wait_for(what: &str, f: impl Fn() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    }

    #[test]
    fn reads_vmix_state() {
        let s = parse_state(&xml(true)).unwrap();
        assert_eq!(s.major(), "28");
        assert!(s.streaming && !s.recording);
        assert_eq!(s.inputs.len(), 4);
        assert_eq!(s.inputs[3].title, "Hold & Wait");
        assert_eq!(s.inputs[1].kind, "NDI");
        // Older vMix: the stream has a channel.
        let s = parse_state(r#"<vmix><version>25.0.0.1</version><inputs/><streaming channel="1">True</streaming><recording>True</recording></vmix>"#).unwrap();
        assert!(s.streaming && s.recording);
        assert!(parse_state("<html></html>").is_err());
        assert!(parse_state("nonsense").is_err());
    }

    #[test]
    fn old_and_odd_settings_files_load() {
        let c: Config = serde_json::from_str("{}").unwrap();
        // A file from before the choice was kept means vMix; a new computer starts with the system's default.
        assert_eq!(c, Config { software: Software::Vmix, ..Config::default() });
        assert_eq!(c.rows.len(), 6);
        let c: Config = serde_json::from_str(r#"{"port":9000,"rows":[{"section":"Message","shows":"from the future"}],"future":1}"#).unwrap();
        assert_eq!(c.port, 9000);
        assert_eq!(c.rows[0].shows, Shows::Nothing);
        assert!(c.rows[0].sound);
        assert_eq!(Config::default().row_for(" message ").unwrap().shows, Shows::CameraVerse);
        // settings.json is untouched: an old one loads without any vMix field.
        let s: crate::settings::Settings = serde_json::from_str(r#"{"volume": 80}"#).unwrap();
        assert_eq!(s.volume, 80);
    }

    #[test]
    fn plans_follow_the_table() {
        let c = cfg(1);
        let d = Config::default();
        let (calls, over) = plan(&c, Shows::CameraVerse, true, true, false);
        assert!(over);
        assert_eq!(calls, vec![Call::new("CutDirect", Some("aaaa-1")), Call::new("OverlayInput1In", Some("aaaa-2")), Call::new("AudioOn", Some("aaaa-3"))]);
        // The verse is gone: the picture goes, and only because Church Show put it there.
        let (calls, over) = plan(&c, Shows::CameraVerse, true, false, true);
        assert!(!over);
        assert_eq!(calls[1], Call::new("OverlayInput1Out", None));
        assert_eq!(plan(&c, Shows::Camera, true, false, false).0.len(), 2);
        // Sound off, and nothing to cut to without an input picked.
        assert_eq!(plan(&c, Shows::Hold, false, false, false).0, vec![Call::new("CutDirect", Some("aaaa-4")), Call::new("AudioOff", Some("aaaa-3"))]);
        assert!(plan(&d, Shows::Slides, false, false, false).0.is_empty());
        // A service's own row beats the table, field by field.
        let own = serde_json::json!({"shows": "camera"});
        assert_eq!(row_for_section(&d, "Worship", Some(&own)), Some((Shows::Camera, false)));
        assert_eq!(row_for_section(&d, "Message", None), Some((Shows::CameraVerse, true)));
        assert_eq!(row_for_section(&d, "Offering", None), None);
        assert_eq!(row_for_section(&d, "Offering", Some(&serde_json::json!({"sound": false}))), Some((Shows::Nothing, false)));
    }

    #[test]
    fn nudges_only_ask() {
        let r = |k: &str, m| SectionRef { key: k.into(), is_message: m };
        let (w, m, p) = (r("w", false), r("m", true), r("p", false));
        assert_eq!(nudge(Some(&w), &m, false, true), Some(Nudge::GoLive));
        assert_eq!(nudge(Some(&w), &m, true, true), None);
        assert_eq!(nudge(Some(&w), &m, false, false), None);
        assert_eq!(nudge(Some(&m), &p, true, true), Some(Nudge::Stop));
        assert_eq!(nudge(Some(&m), &p, false, true), None);
        assert_eq!(nudge(Some(&m), &m, false, true), None);
        assert_eq!(nudge(None, &m, false, true), Some(Nudge::GoLive));
    }

    #[test]
    fn talks_to_vmix_and_counts_down() {
        let f = fake();
        let h = spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        wait_for("reaching vMix", || h.get().reachable);
        assert_eq!(h.get().state.major(), "28");
        assert_eq!(button(&h.get(), Instant::now()).kind, 1);
        let t0 = Instant::now();
        h.begin_countdown(t0);
        assert_eq!(button(&h.get(), t0).label, "Going live in 10… Cancel");
        assert_eq!(button(&h.get(), t0 + Duration::from_secs(4)).label, "Going live in 6… Cancel");
        // Cancel: nothing is sent, even after the time would have passed.
        h.cancel_countdown();
        h.tick(t0 + Duration::from_secs(11));
        std::thread::sleep(Duration::from_millis(300));
        assert!(f.calls.lock().unwrap().is_empty());
        // Not cancelled: StartStreaming goes out only when the 10 seconds are up.
        h.begin_countdown(t0);
        h.tick(t0 + Duration::from_secs(9));
        std::thread::sleep(Duration::from_millis(300));
        assert!(f.calls.lock().unwrap().is_empty());
        h.tick(t0 + Duration::from_secs(10));
        wait_for("the stream", || h.get().state.streaming);
        assert_eq!(*f.calls.lock().unwrap(), vec!["StartStreaming"]);
        let b = button(&h.get(), Instant::now() + Duration::from_secs(754));
        assert_eq!(b.kind, 3);
        assert!(b.label.starts_with("LIVE 12:"), "{}", b.label);
        // Switching: applied in order.
        h.send(Cmd::Apply(plan(&cfg(f.port), Shows::Hold, false, false, false).0));
        wait_for("the switch", || f.calls.lock().unwrap().len() == 3);
        assert_eq!(f.calls.lock().unwrap()[1..], ["CutDirect aaaa-4", "AudioOff aaaa-3"]);
        h.send(Cmd::StopStream);
        wait_for("stopping", || !h.get().state.streaming);
    }

    #[test]
    fn vmix_off_is_quiet_and_never_blocks() {
        // Nothing listens on this port.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let h = spawn(cfg(port), |c| Box::new(Vmix::new(c)));
        let t = Instant::now();
        for _ in 0..1000 {
            h.send(Cmd::Apply(vec![Call::new("CutDirect", Some("x"))]));
            let _ = h.get();
        }
        assert!(t.elapsed() < Duration::from_millis(500), "the caller waited {:?}", t.elapsed());
        std::thread::sleep(Duration::from_millis(400));
        let s = h.get();
        assert!(!s.reachable);
        assert_eq!(button(&s, Instant::now()), Button { kind: 0, label: "vMix off".into() });
        // Going live is refused while it is off: no countdown starts.
        h.begin_countdown(Instant::now());
        assert!(h.get().countdown_until.is_none());
        assert!(test_connection(&cfg(port)).unwrap_err().contains("nothing is listening"));
    }

    #[test]
    fn a_waiting_change_is_made_when_vmix_comes_back() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let h = spawn(cfg(port), |c| Box::new(Vmix::new(c)));
        h.send(Cmd::Apply(vec![Call::new("CutDirect", Some("aaaa-1"))]));
        std::thread::sleep(Duration::from_millis(300));
        // vMix starts (the fake has its own port, so the thread is pointed at it).
        let f = fake();
        h.send(Cmd::Config(cfg(f.port)));
        wait_for("the waiting switch", || !f.calls.lock().unwrap().is_empty());
        assert_eq!(f.calls.lock().unwrap()[0], "CutDirect aaaa-1");
    }

    #[test]
    fn obs_is_only_a_placeholder() {
        // The setting: old files mean vMix, an odd value too, and "obs" is read.
        assert_eq!(serde_json::from_str::<Config>("{}").unwrap().software, Software::Vmix);
        assert_eq!(serde_json::from_str::<Config>(r#"{"software":"zoom"}"#).unwrap().software, Software::Vmix);
        let obs: Config = serde_json::from_str(r#"{"software":"obs"}"#).unwrap();
        assert_eq!(obs.software, Software::Obs);
        assert_eq!(serde_json::to_value(&obs).unwrap()["software"], "obs");
        // The button is gray, says so, and a click can't start anything.
        // A Mac starts with streaming off; a vMix on another computer stays, one "on this Mac" can't be.
        let on = |host: &str, mac| Config { software: Software::Vmix, host: host.into(), ..Config::default() }.settle(mac).software;
        assert_eq!((on("", true), on("localhost", true), on("192.168.1.20", true), on("", false)), (Software::Off, Software::Off, Software::Vmix, Software::Vmix));
        assert_eq!(Config::default().software == Software::Off, cfg!(target_os = "macos"));
        assert_eq!(serde_json::from_str::<Config>(r#"{"software":"off"}"#).unwrap().software, Software::Off);
        let h = spawn(obs, controller);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(button(&h.get(), Instant::now()), Button { kind: 0, label: "OBS – coming soon".into() });
        h.begin_countdown(Instant::now());
        assert!(h.get().countdown_until.is_none());
        // The controller never answers and never reaches out.
        assert!(Obs.state().unwrap_err().contains("later version"));
        assert!(Obs.call(&Call::new("StartStream", None)).is_err());
        // Back to vMix: the button follows the setting.
        h.send(Cmd::Config(cfg(1)));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(button(&h.get(), Instant::now()).label, "vMix off");
    }

    #[test]
    fn test_connection_says_what_happened() {
        let f = fake();
        let s = test_connection(&cfg(f.port)).unwrap();
        assert_eq!(format!("Connected to vMix {}", s.major()), "Connected to vMix 28");
        assert_eq!(s.inputs.len(), 4);
    }

    #[test]
    fn a_slow_vmix_times_out_without_holding_up_the_caller() {
        let f = fake();
        *f.delay_ms.lock().unwrap() = 6000;
        let h = spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        let t = Instant::now();
        h.send(Cmd::StartStream);
        let _ = h.get();
        assert!(t.elapsed() < Duration::from_millis(200));
        // The wait is cut off at a few seconds, and says so.
        wait_for("the timeout", || h.get().problem.is_some());
        assert!(h.take_problem().unwrap().contains("didn't answer in time"));
    }

    #[test]
    fn the_picture_over_the_camera_comes_down_when_no_row_or_nothing_runs() {
        let c = cfg(1);
        // Message with a verse up, then a section with no row (or presenting stops): only the overlay comes down.
        assert_eq!(plan_section(&c, None, false, true), (vec![Call::new("OverlayInput1Out", None)], false));
        assert_eq!(plan_section(&c, None, true, false), (Vec::new(), false));
        assert_eq!(plan_section(&c, Some((Shows::CameraVerse, true)), true, false), plan(&c, Shows::CameraVerse, true, true, false));
        // A newer switch that skipped the older one still takes the picture down; one that says anything about it wins.
        let down = vec![Call::new("CutDirect", Some("aaaa-1")), Call::new("OverlayInput1Out", None), Call::new("AudioOn", Some("aaaa-3"))];
        let hold = vec![Call::new("CutDirect", Some("aaaa-4")), Call::new("AudioOff", Some("aaaa-3"))];
        assert_eq!(newest(Some(down.clone()), hold.clone()), vec![Call::new("CutDirect", Some("aaaa-4")), Call::new("OverlayInput1Out", None), Call::new("AudioOff", Some("aaaa-3"))]);
        assert_eq!(newest(Some(hold.clone()), down.clone()), down);
        assert_eq!(newest(None, hold.clone()), hold);
        let up = plan(&c, Shows::CameraVerse, true, true, false).0;
        assert_eq!(newest(Some(down), up.clone()), up);
    }

    #[test]
    fn an_address_with_a_port_is_split() {
        let mut c = Config { host: " 192.168.1.20:9000 ".into(), ..Config::default() };
        c.validate().unwrap();
        assert_eq!((c.host.as_str(), c.port), ("192.168.1.20", 9000));
        assert_eq!(c.address(), "192.168.1.20:9000");
        for bad in ["192.168.1.20:", "192.168.1.20:http", ":8088", "fe80::1", "a:0"] {
            assert!(Config { host: bad.into(), ..Config::default() }.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn one_missed_look_is_not_vmix_gone() {
        let f = fake();
        *f.streaming.lock().unwrap() = true;
        let h = spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        wait_for("live", || h.get().state.streaming);
        let since = h.get().live_since;
        // One look goes unanswered: the button never turns gray and the LIVE clock keeps its start.
        *f.drop_state.lock().unwrap() = 1;
        for _ in 0..30 {
            let s = h.get();
            assert!(s.reachable && s.state.streaming, "a single miss showed vMix off");
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(*f.drop_state.lock().unwrap(), 0, "the miss happened");
        assert_eq!(h.get().live_since, since);
        // vMix really goes: off after the misses in a row, a countdown is called off and said so.
        *f.streaming.lock().unwrap() = false;
        wait_for("not live", || !h.get().state.streaming);
        h.begin_countdown(Instant::now());
        assert!(h.get().countdown_until.is_some());
        *f.drop_state.lock().unwrap() = 1000;
        wait_for("vMix off", || !h.get().reachable);
        let s = h.get();
        assert!(s.countdown_until.is_none());
        assert!(s.problem.unwrap().contains("Going live was called off"));
    }

    #[test]
    fn only_the_newest_switch_is_made_and_the_stream_button_goes_first() {
        let f = fake();
        *f.delay_ms.lock().unwrap() = 300;
        let h = spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        h.send(Cmd::Apply(vec![Call::new("CutDirect", Some("a")), Call::new("AudioOn", Some("aaaa-3"))]));
        std::thread::sleep(Duration::from_millis(50));
        h.send(Cmd::Apply(vec![Call::new("CutDirect", Some("b"))]));
        h.send(Cmd::Apply(vec![Call::new("CutDirect", Some("c"))]));
        h.send(Cmd::StartStream);
        wait_for("the newest switch", || f.calls.lock().unwrap().iter().any(|c| c == "CutDirect c"));
        std::thread::sleep(Duration::from_millis(700));
        let calls = f.calls.lock().unwrap().clone();
        assert!(!calls.iter().any(|c| c == "CutDirect a" || c == "CutDirect b"), "{calls:?}");
        let at = |n: &str| calls.iter().position(|c| c == n).unwrap();
        assert!(at("StartStreaming") < at("CutDirect c"), "{calls:?}");
    }

    #[test]
    fn going_live_shows_starting_until_vmix_says_live() {
        let mut s = Shared { reachable: true, starting: Some(Instant::now()), ..Shared::default() };
        assert_eq!(button(&s, Instant::now()), Button { kind: 2, label: "Starting…".into() });
        s.state.streaming = true;
        assert_eq!(button(&s, Instant::now()).kind, 3);
        // Live started in vMix itself during the 10 seconds: the countdown ends and nothing more is sent.
        let f = fake();
        let h = spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        wait_for("reaching vMix", || h.get().reachable);
        let t0 = Instant::now();
        h.begin_countdown(t0);
        *f.streaming.lock().unwrap() = true;
        wait_for("the countdown to end", || h.get().countdown_until.is_none());
        h.tick(t0 + Duration::from_secs(11));
        std::thread::sleep(Duration::from_millis(300));
        assert!(f.calls.lock().unwrap().is_empty());
        // While starting, a second Go live can't start another countdown.
        *f.streaming.lock().unwrap() = false;
        let g = spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        wait_for("reaching vMix", || g.get().reachable && !g.get().state.streaming);
        lock(&g.shared).starting = Some(Instant::now());
        g.begin_countdown(Instant::now());
        assert!(g.get().countdown_until.is_none());
    }

    #[test]
    fn the_pickers_use_what_test_read() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let h = spawn(cfg(port), |c| Box::new(Vmix::new(c)));
        assert!(h.inputs().is_empty());
        let f = fake();
        h.start_test(cfg(f.port));
        wait_for("the test", || h.get().test.is_some());
        assert_eq!(h.inputs().len(), 4);
    }
}
