//! Network remote: a small HTTP server for phones/tablets/stage screens.
//!
//!   GET  /                      remote control page
//!   GET  /stage                 stage display page (current/next text, notes, clock, video timer)
//!   GET  /api/slides            all slides; optional ?revision=N rejects a changed list
//!   GET  /api/state?since=N     live state; long-polls up to 20 s until the version passes N
//!   POST /api/cmd/<name>[/<n>]  next, prev, go/N, item/N, next_item, prev_item, clear_all,
//!                               clear_slide, clear_media, clear_audio, black, pause, restart
//!   GET  /api/services          services and playlists (src, name, date, time, current, sections)
//!   GET  /api/deck?src=S        a service's (or the live deck's) slides with their section names
//!   GET  /api/thumb?src=S&i=N&w=W  a slide's picture (PNG)
//!   POST /api/open?src=S&slide=N   makes S live at slide N (PIN)
//!   GET  /lyrics, /api/lyrics   the congregation's Lyrics page: today's songs (any section or lane), words only
//! `src` there is a service or playlist ("op:<id>") or whatever is live now; nothing else is read.
//!
//! PIN: everything that *controls* the show (POST /api/cmd/*, /api/open, /api/play)
//! always needs the PIN, sent as an `X-PIN` header (never in the address). Read-only views
//! (pages, /api/state) stay open so stage screens need no PIN. `POST /api/auth` checks a PIN (204 / 401). After 5 wrong PINs a client
//! address is locked out (429) for 30 s, doubling on each further miss (max 1 h).
//! Phones: a browser (it sends Origin or Referer) also needs the operator to allow it on the computer before
//! any control works (/api/cmd, /api/open, /api/play).
//! `POST /api/phone` (PIN) answers 204 for an allowed phone, 202 `{wait}`, 503 (too many waiting) or 403 (turned
//! away in the last minute); `GET /api/phone/wait?id=` (no PIN) gives 202 (waiting), 204 + the `cs_phone`
//! cookie (allowed), 403, 404.
//! Apps (Companion, Stream Deck, other Church Show computers) send neither header and stay PIN-only.
//! The server only runs when started with --remote.

use crate::ui::{header, json};
use crate::{Cmd, Ev};
use serde::Serialize;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tiny_http::{Method, Request, Response, Server};

#[derive(Debug, Clone, Serialize, Default, PartialEq, Eq)]
pub struct SlideInfo {
    pub index: usize,
    pub item: usize,
    pub group: String,
    /// "#rrggbb" group color, if set.
    pub color: Option<String>,
    pub text: String,
    pub notes: String,
    pub uuid: String,
    /// "video" / "audio" / "image" when the cue triggers media.
    pub media: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Live {
    pub version: u64,
    pub slides_version: u64,
    pub title: String,
    /// What is live ("op:<id>", "file:…"): the Remote reads its slides and pictures by it.
    pub src: String,
    pub items: Vec<String>,
    pub index: usize,
    pub item: Option<usize>,
    /// Slide on the slide layer (None when nothing has been shown yet).
    pub shown: Option<usize>,
    pub slide_cleared: bool,
    /// The slide Next puts up (the same one again after clearing).
    pub next: usize,
    pub black: bool,
    pub media: Option<String>,
    pub media_is_video: bool,
    pub audio: bool,
    /// Which of Main's layers are on screen (the same answer as the live pane's lights).
    pub lit: crate::layers::Lit,
    pub paused: bool,
    pub video_position: Option<f64>,
    pub video_duration: Option<f64>,
    pub status: String,
    /// Controls need a PIN (the remote page asks for one).
    pub pin_required: bool,
    /// A stage message, for the browser Stage page (never shown anywhere else).
    pub stage_message: Option<String>,
    /// Items marked "Don't show on stage" (their numbers): the browser Stage page leaves their words out.
    pub nostage_items: Vec<usize>,
}

#[derive(Default)]
pub struct Shared {
    /// Controls are allowed (the operator turned on the Remote). Off while only a lyrics QR code started the server:
    /// then phones get words, pictures and status, and every control is refused.
    control: std::sync::atomic::AtomicBool,
    /// The app's library: slide pictures and service decks for the phone Remote.
    pub ui: std::sync::OnceLock<Arc<crate::ui::Ui>>,
    slides: Mutex<Vec<SlideInfo>>,
    slides_version: AtomicU64,
    pub live: Mutex<Live>,
    changed: Condvar,
}

impl Shared {
    pub fn allow_control(&self) {
        self.control.store(true, Ordering::Release);
    }

    pub fn set_slides(&self, slides: Vec<SlideInfo>) {
        let mut current = self.slides.lock().unwrap();
        if *current != slides {
            *current = slides;
            self.slides_version.fetch_add(1, Ordering::Release);
        }
    }

    fn slides_at(&self, revision: Option<u64>) -> Option<Vec<SlideInfo>> {
        let slides = self.slides.lock().unwrap();
        if revision.is_some_and(|v| v != self.slides_version.load(Ordering::Acquire)) { return None; }
        Some(slides.clone())
    }

    /// Publishes new live state (version is bumped) and wakes long-pollers.
    pub fn publish(&self, mut live: Live) {
        let mut cur = self.live.lock().unwrap();
        live.version = cur.version + 1;
        live.slides_version = self.slides_version.load(Ordering::Acquire);
        *cur = live;
        self.changed.notify_all();
    }
}

/// This computer's phone server address ("http://192.168.1.20:1025/"), once it has started.
static URL: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_url(url: &str) {
    *URL.write().unwrap_or_else(|e| e.into_inner()) = url.to_string();
}

/// The Lyrics page's address on this computer: the running server's, else where it will start.
pub fn lyrics_url() -> String {
    let url = URL.read().unwrap_or_else(|e| e.into_inner()).clone();
    if !url.is_empty() {
        return format!("{url}lyrics");
    }
    let host = lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "localhost".into());
    format!("http://{host}:{}/lyrics", crate::settings::Settings::load().remote_port)
}

/// PIN check with a lockout for each address, and one for all of them together.
pub struct Auth {
    pin: String,
    failures: Mutex<Failures>,
    /// Signed-in phones: a random token (an HttpOnly, same-site cookie) and when it runs out. A phone signs in once
    /// with the PIN; its pictures and lists then come with the cookie, never the PIN in an address.
    sessions: Mutex<HashMap<String, Instant>>,
}

/// How long a phone stays signed in.
const SESSION_LIFE: Duration = Duration::from_secs(12 * 3600);
const MAX_SESSIONS: usize = 2000;
const SESSION_COOKIE: &str = "cs_session";

const FREE_TRIES: u32 = 5;

/// Wrong PINs from everyone together before devices that haven't signed in have to wait, and how long each counts.
/// It stops a guesser who keeps changing address. This computer, addresses that gave the right PIN and allowed or
/// signed-in phones are never held up by it, so guessing can't take the controls away from the team.
const ALL_TRIES: usize = 30;
const ALL_WINDOW: Duration = Duration::from_secs(10 * 60);
/// An address's wrong PINs are forgotten this long after its last wait ended.
const FORGET_AFTER: Duration = Duration::from_secs(3600);

#[derive(Default)]
struct Failures {
    /// Each address's wrong PINs, and when it may try again.
    by_ip: HashMap<IpAddr, (u32, Instant)>,
    /// When the latest wrong PINs came, from any address, oldest first.
    all: std::collections::VecDeque<Instant>,
    /// Addresses that gave the right PIN since Church Show opened.
    known: std::collections::HashSet<IpAddr>,
}

impl Auth {
    pub fn new(pin: String) -> Auth {
        Auth { pin, failures: Mutex::default(), sessions: Mutex::new(HashMap::new()) }
    }

    /// A new signed-in session (after the right PIN), as the Set-Cookie value.
    fn new_session(&self) -> String {
        let token = random_hex(32);
        let mut s = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        s.retain(|_, until| *until > now);
        if s.len() >= MAX_SESSIONS {
            // The oldest goes (a full table never stops the newest phone signing in).
            if let Some(oldest) = s.iter().min_by_key(|(_, u)| **u).map(|(k, _)| k.clone()) {
                s.remove(&oldest);
            }
        }
        s.insert(token.clone(), now + SESSION_LIFE);
        format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", SESSION_LIFE.as_secs())
    }

    /// The request carries a live session cookie. The PIN header is only ever compared in `check`, which
    /// counts wrong PINs.
    fn has_session(&self, req: &Request) -> bool {
        let cookie = req.headers().iter().find(|h| h.field.equiv("Cookie")).map(|h| h.value.as_str().to_string());
        let token = cookie.and_then(|c| c.split(';').find_map(|kv| kv.trim().strip_prefix(SESSION_COOKIE)?.strip_prefix('=').map(str::to_string)));
        token.is_some_and(|t| {
            let s = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            s.iter().any(|(k, until)| constant_time_eq(k.as_bytes(), t.as_bytes()) && *until > Instant::now())
        })
    }

    /// Ok if `supplied` is the PIN; otherwise the response to send. `trusted`: the request carries the cookie of an
    /// allowed or signed-in phone.
    fn check(&self, ip: Option<IpAddr>, supplied: Option<&str>, trusted: bool) -> Result<(), Reply> {
        self.check_at(ip, supplied, trusted, Instant::now())
    }

    fn check_at(&self, ip: Option<IpAddr>, supplied: Option<&str>, trusted: bool, now: Instant) -> Result<(), Reply> {
        let pin = &self.pin;
        let ip = ip.unwrap_or(IpAddr::from([0, 0, 0, 0]));
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        let failures = &mut *failures;
        let wait_until = |until: Instant| {
            let wait = (until - now).as_secs().max(1);
            Err(json(&serde_json::json!({ "error": "too many wrong PINs", "retry_after": wait }))
                .with_status_code(429)
                .with_header(header("Retry-After", &wait.to_string())))
        };
        if let Some((_, until)) = failures.by_ip.get(&ip)
            && *until > now
        {
            return wait_until(*until);
        }
        while failures.all.front().is_some_and(|t| *t + ALL_WINDOW <= now) {
            failures.all.pop_front();
        }
        // Before the PIN is looked at: a right guess gets the same answer as a wrong one.
        if supplied.is_some()
            && failures.all.len() >= ALL_TRIES
            && !(trusted || ip.is_loopback() || failures.known.contains(&ip))
        {
            return wait_until(failures.all[failures.all.len() - ALL_TRIES] + ALL_WINDOW);
        }
        if supplied.is_some_and(|s| constant_time_eq(s.trim().as_bytes(), pin.as_bytes())) {
            failures.by_ip.remove(&ip);
            failures.known.insert(ip);
            return Ok(());
        }
        if supplied.is_none() {
            // A missing PIN isn't a guess; don't count it toward lockout.
            return Err(json(&serde_json::json!({ "error": "PIN required" })).with_status_code(401));
        }
        failures.all.push_back(now);
        if failures.all.len() == ALL_TRIES {
            eprintln!("remote: {ALL_TRIES} wrong PINs in {} minutes; devices that haven't signed in have to wait", ALL_WINDOW.as_secs() / 60);
        }
        failures.by_ip.retain(|_, (_, until)| *until + FORGET_AFTER > now);
        let entry = failures.by_ip.entry(ip).or_insert((0, now));
        entry.0 += 1;
        if entry.0 >= FREE_TRIES {
            let secs = 30u64.saturating_mul(1 << (entry.0 - FREE_TRIES).min(7)).min(3600);
            entry.1 = now + Duration::from_secs(secs);
            eprintln!("remote: {ip} locked out for {secs}s after {} wrong PINs", entry.0);
        }
        Err(json(&serde_json::json!({ "error": "wrong PIN" })).with_status_code(401))
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `n` random bytes from the system's random source (on every platform), as hex.
pub(crate) fn random_hex(n: usize) -> String {
    use ring::rand::SecureRandom;
    let mut b = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut b).expect("the system random source works");
    churchshow::library::hex(&b)
}

/// A random 6-digit PIN from the system's random source. (PINs made before 0.53.6 had 4 digits and keep working.)
pub fn generate_pin() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 4];
    ring::rand::SystemRandom::new().fill(&mut b).expect("the system random source works");
    format!("{:06}", u32::from_le_bytes(b) % 1_000_000)
}

const REMOTE_HTML: &str = include_str!("web/remote.html");
const STAGE_HTML: &str = include_str!("web/stage.html");
const LYRICS_HTML: &str = include_str!("web/lyrics.html");

fn html(s: &'static str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(s.as_bytes().to_vec()).with_header(header("Content-Type", "text/html; charset=utf-8"))
}

fn empty(code: u16) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_data(Vec::new()).with_status_code(code)
}

fn parse_cmd(parts: &[&str]) -> Option<Cmd> {
    parse_cmd_name(parts.first()?, parts.get(1).and_then(|v| v.parse::<usize>().ok()))
}

/// A command by name ("next", "go" + n, "clear_all", …), shared with the workspace UI.
pub fn parse_cmd_name(name: &str, n: Option<usize>) -> Option<Cmd> {
    let n = || n;
    Some(match name {
        "next" => Cmd::Next,
        "prev" | "previous" => Cmd::Prev,
        "go" => Cmd::Go(n()?),
        "item" => Cmd::GoItem(n()?),
        "next_item" => Cmd::NextItem,
        "prev_item" => Cmd::PrevItem,
        "clear_all" => Cmd::ClearAll,
        "clear_slide" => Cmd::ToggleClearSlide,
        "clear_media" => Cmd::ClearMedia,
        "hide_media" => Cmd::HideMedia,
        "clear_audio" => Cmd::ClearAudio,
        "pause_audio" => Cmd::ToggleAudioPause,
        "fade_audio" => Cmd::FadeOutAudio,
        "black" => Cmd::ToggleBlack,
        "pause" => Cmd::TogglePause,
        "restart" => Cmd::RestartVideo,
        "mute_video" => Cmd::ToggleVideoMute,
        "video_level" => Cmd::SetVideoLevel(n()?.min(100) as u8),
        _ => return None,
    })
}

type Reply = Response<std::io::Cursor<Vec<u8>>>;

/// What a request needs before it is answered (`decide` says whether it has it).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Need {
    /// Pages, the words that are up, the Lyrics page, a phone's wait.
    Nothing,
    /// This computer's playlist names, for other Church Show computers: the Remote turned on (not only a lyrics
    /// QR code).
    RemoteOn,
    /// Every service and playlist, notes, the stage words: signed in (a session cookie or the PIN header).
    SignedIn,
    /// A service's slides or pictures: signed in, except that the live presentation's stay open while the Remote
    /// is on.
    SignedInOrLive,
    /// Signing in and asking to be allowed: the PIN.
    Pin,
    /// Changing the show: the PIN, and a browser must be a phone the operator allowed. Apps (Companion, Stream
    /// Deck, other Church Show computers) send no Origin or Referer and stay PIN-only.
    Control,
}

fn need(method: &Method, parts: &[&str]) -> Need {
    match (method, parts) {
        (Method::Post, ["api", "auth" | "phone"]) => Need::Pin,
        (Method::Post, ["api", "cmd" | "play", ..] | ["api", "open"]) => Need::Control,
        (_, ["api", "deck" | "thumb"]) => Need::SignedInOrLive,
        (_, ["api", "services" | "slides"]) => Need::SignedIn,
        (_, ["api", "catalog" | "playlists"]) => Need::RemoteOn,
        _ => Need::Nothing,
    }
}

/// What the Remote knows about who sent a request, read once from it.
#[derive(Default)]
struct Caller {
    /// It named this computer by address, not a web domain (see `host_ok`).
    host_ok: bool,
    /// The operator turned the Remote on (not only a lyrics QR code).
    remote_on: bool,
    /// The Remote is on and it carries a session cookie, or the right PIN header (see `sign_in_with_pin`).
    signed_in: bool,
    /// A web page on another host sent it.
    foreign: bool,
    /// A web browser sent it (not an app).
    browser: bool,
    /// It carries the cookie of a phone the operator allowed.
    phone_allowed: bool,
    /// The `src` it asks for is live now.
    live_src: bool,
}

impl Caller {
    fn of(req: &Request, query: &str, shared: &Shared, auth: &Auth) -> Caller {
        let remote_on = shared.control.load(Ordering::Acquire);
        Caller {
            host_ok: host_ok(req),
            remote_on,
            signed_in: remote_on && auth.has_session(req),
            foreign: foreign_origin(req),
            browser: from_browser(req),
            phone_allowed: allowed_phone(req),
            live_src: query_value(query, "src").is_some_and(|s| !s.is_empty() && shared.live.lock().unwrap().src == s),
        }
    }
}

/// Signs a reading request in by its PIN header, through the same check (and lockout) as the controls. Every
/// answer that differs for the right PIN comes after this, so no route can be used to guess it. Returns the PIN
/// check's answer when it refused. Controls and signing in check the PIN themselves, in `decide`.
fn sign_in_with_pin(who: &mut Caller, need: Need, ip: Option<IpAddr>, x_pin: Option<&str>, auth: &Auth) -> Option<Reply> {
    if x_pin.is_none() || who.signed_in || !who.host_ok || !who.remote_on || who.foreign || matches!(need, Need::Pin | Need::Control) {
        return None;
    }
    let refused = auth.check(ip, x_pin, who.phone_allowed).err();
    who.signed_in = refused.is_none();
    refused
}

/// Why the Remote turned a request away.
enum Refusal {
    Host,
    ListsOff,
    ReadOff,
    ControlOff,
    NeedPin,
    ForeignPage,
    /// The PIN check's own answer (missing, wrong, locked out).
    Pin(Reply),
    PhoneNotAllowed,
}

impl Refusal {
    fn reply(self) -> Reply {
        const OFF: &str = "The Remote is off. Turn it on with Remote on the Church Show computer.";
        match self {
            Refusal::Host => Response::from_string("Open Church Show by the computer's address.").with_status_code(403),
            Refusal::ListsOff => json(&serde_json::json!({ "error": "The Remote is off." })).with_status_code(403),
            Refusal::ReadOff => json(&serde_json::json!({ "error": OFF })).with_status_code(403),
            Refusal::ControlOff => Response::from_string(OFF).with_status_code(403),
            Refusal::NeedPin => json(&serde_json::json!({ "error": "PIN required" })).with_status_code(401),
            Refusal::ForeignPage => Response::from_string("Not allowed from another web page.").with_status_code(403),
            Refusal::Pin(reply) => reply,
            Refusal::PhoneNotAllowed => json(&serde_json::json!({ "error": "Allow this phone on the Church Show computer first.", "allow": true })).with_status_code(403),
        }
    }
}

/// The one place the Remote decides whether to answer. `pin` checks the PIN header (it counts wrong PINs toward a
/// lockout), so it runs only for requests that need it, after the cheaper checks.
fn decide(need: Need, c: &Caller, pin: impl FnOnce() -> Result<(), Reply>) -> Result<(), Refusal> {
    if !c.host_ok {
        return Err(Refusal::Host);
    }
    match need {
        Need::Nothing => Ok(()),
        Need::RemoteOn if c.remote_on => Ok(()),
        Need::RemoteOn => Err(Refusal::ListsOff),
        Need::SignedIn | Need::SignedInOrLive => {
            if c.signed_in || (need == Need::SignedInOrLive && c.remote_on && c.live_src) {
                Ok(())
            } else if c.remote_on {
                Err(Refusal::NeedPin)
            } else {
                Err(Refusal::ReadOff)
            }
        }
        Need::Pin | Need::Control => {
            if !c.remote_on {
                return Err(Refusal::ControlOff);
            }
            // A web page from somewhere else (another site, a rebinding trick) can't drive the show.
            if c.foreign {
                return Err(Refusal::ForeignPage);
            }
            pin().map_err(Refusal::Pin)?;
            if need == Need::Control && c.browser && !c.phone_allowed {
                return Err(Refusal::PhoneNotAllowed);
            }
            Ok(())
        }
    }
}

/// A web browser sent this: it names the page it came from. Apps (Companion, Stream Deck, other Church Show
/// computers) don't.
fn from_browser(req: &Request) -> bool {
    req.headers().iter().any(|h| h.field.equiv("Origin") || h.field.equiv("Referer"))
}

/// The request carries the cookie of a phone the operator allowed.
fn allowed_phone(req: &Request) -> bool {
    let cookie = req.headers().iter().find(|h| h.field.equiv("Cookie")).map(|h| h.value.as_str().to_string());
    let token = cookie.and_then(|c| c.split(';').find_map(|kv| kv.trim().strip_prefix(crate::phones::COOKIE)?.strip_prefix('=').map(str::to_string)));
    token.is_some_and(|t| crate::phones::with(|p| p.allowed(&t)))
}

/// A browser request whose Origin (or, for a plain link or picture, Referer) names another host than this server.
/// Apps (Bitfocus Companion, Stream Deck) send neither.
fn foreign_origin(req: &Request) -> bool {
    let get = |name: &'static str| req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string());
    let Some(host) = get("Host") else { return false };
    let from = get("Origin").or_else(|| get("Referer"));
    from.is_some_and(|f| {
        let after = f.split_once("://").map_or(f.as_str(), |(_, rest)| rest);
        after.split('/').next().unwrap_or_default() != host
    })
}

/// The Host a browser named is this computer by address (or localhost, or a .local name), not a domain name: a page
/// on some web site can't reach this server through a domain it points at the church's network (DNS rebinding).
fn host_ok(req: &Request) -> bool {
    let Some(host) = req.headers().iter().find(|h| h.field.equiv("Host")).map(|h| h.value.as_str().to_ascii_lowercase()) else { return true };
    let name = if host.starts_with('[') { host.split(']').next().unwrap_or_default().trim_start_matches('[').to_string() } else { host.rsplit_once(':').map_or(host.clone(), |(h, _)| h.to_string()) };
    name.parse::<IpAddr>().is_ok() || name == "localhost" || name.ends_with(".local")
}

/// Services and playlists in their stored order (/api/play goes by it). A presentation's own list isn't one of them.
fn named_lists() -> Vec<crate::oplist::List> {
    crate::oplist::read().into_iter().filter(|l| l.presentation().is_none()).collect()
}

/// Query parameter `key`, percent-decoded ("+" is a space).
fn query_value(query: &str, key: &str) -> Option<String> {
    let raw = query.split('&').find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))?;
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16) {
                    Ok(b) => out.push(b),
                    Err(_) => return None,
                }
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// A source the phone Remote may read or open: a service or playlist, or what is live now.
fn remote_src(shared: &Shared, src: &str) -> bool {
    src.strip_prefix("op:").is_some_and(|id| crate::oplist::find(id).is_some()) || (!src.is_empty() && shared.live.lock().unwrap().src == src)
}

fn handle(req: Request, shared: &Shared, proxy: &crate::proxy::Proxy, auth: &Auth) {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let parts: Vec<&str> = path.trim_matches('/').split('/').filter(|p| !p.is_empty()).collect();
    let send = |c: Cmd| proxy.send_event(Ev::Cmd(c)).is_ok();
    let method = req.method().clone();
    // Only the header: a PIN in an address ends up in browser history and logs.
    let x_pin = req.headers().iter().find(|h| h.field.equiv("X-PIN")).map(|h| h.value.as_str().to_string());
    let need = need(&method, &parts);
    let ip = req.remote_addr().map(|a| a.ip());
    let mut who = Caller::of(&req, query, shared, auth);
    let wrong_pin = sign_in_with_pin(&mut who, need, ip, x_pin.as_deref(), auth);
    if let Err(refusal) = decide(need, &who, || auth.check(ip, x_pin.as_deref(), who.phone_allowed || who.signed_in)) {
        let reply = match (refusal, wrong_pin) {
            // Says "wrong PIN" or "locked out", not only that a PIN is needed.
            (Refusal::NeedPin, Some(reply)) => reply,
            (refusal, _) => refusal.reply(),
        };
        let _ = req.respond(reply);
        return;
    }
    let (control_on, signed_in) = (who.remote_on, who.signed_in);
    let resp = match (method, parts.as_slice()) {
        (Method::Get, ["api", "catalog"]) => json(&serde_json::json!({
            "playlists": named_lists().iter().map(|l| serde_json::json!({
                "name":l.label(), "items":l.items.iter().filter(|e| !e.is_section()).map(|e| serde_json::json!({"name":e.name})).collect::<Vec<_>>()
            })).collect::<Vec<_>>(),
            "presentations": crate::ui::shared_presentations().iter().map(|p| serde_json::json!({
                "name":p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            })).collect::<Vec<_>>()
        })),
        // This computer's Church Show playlists (names only), for other computers on the network.
        (Method::Get, ["api", "playlists"]) => json(&named_lists().iter().map(|l| serde_json::json!({
            "name": l.label(),
            // Section headings aren't items to play.
            "items": l.items.iter().filter(|e| !e.is_section()).map(|e| serde_json::json!({ "name": e.name })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>()),
        // Play item `i` of playlist `p` (indexes from /api/playlists).
        (Method::Post, ["api", "play", p, i]) => {
            let lists = named_lists();
            match (p.parse::<usize>().ok().and_then(|p| lists.get(p)), i.parse::<usize>()) {
                (Some(l), Ok(i)) if i < l.items.iter().filter(|e| !e.is_section()).count() => {
                    if proxy.send_event(Ev::OpenItem { src: format!("op:{}", l.id), item: i }).is_ok() { empty(204) } else { empty(503) }
                }
                _ => empty(404),
            }
        }
        // Right PIN (checked above): this phone is signed in for a while.
        (Method::Post, ["api", "auth"]) => empty(204).with_header(header("Set-Cookie", &auth.new_session())),
        // Right PIN (checked above): an allowed phone may control the show; another one asks the operator.
        (Method::Post, ["api", "phone"]) if who.phone_allowed => empty(204),
        (Method::Post, ["api", "phone"]) => {
            let name = crate::phones::clean_name(req.headers().iter().find(|h| h.field.equiv("X-Phone-Name")).map(|h| h.value.as_str()));
            let ip = req.remote_addr().map(|a| a.ip()).unwrap_or(IpAddr::from([0, 0, 0, 0]));
            match crate::phones::with(|p| p.ask(&name, ip)) {
                crate::phones::Asked::New { id, label } => {
                    let _ = proxy.send_event(Ev::PhoneAsk { id: id.clone(), name: label });
                    json(&serde_json::json!({ "wait": id })).with_status_code(202)
                }
                crate::phones::Asked::Again(id) => json(&serde_json::json!({ "wait": id })).with_status_code(202),
                crate::phones::Asked::Full => json(&serde_json::json!({ "error": "Other phones are waiting. Answer them on the Church Show computer, then try again." })).with_status_code(503),
                crate::phones::Asked::TooSoon => json(&serde_json::json!({ "error": "The Church Show computer didn't allow this phone. Wait a minute, then try again." })).with_status_code(403),
            }
        }
        (Method::Get, ["api", "phone", "wait"]) if control_on => {
            let id = query_value(query, "id").unwrap_or_default();
            match crate::phones::with(|p| p.poll(&id)) {
                crate::phones::Answer::Waiting => json(&serde_json::json!({ "waiting": true })).with_status_code(202),
                crate::phones::Answer::Allowed(token) => empty(204).with_header(header(
                    "Set-Cookie",
                    &format!("{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}", crate::phones::COOKIE, crate::phones::COOKIE_LIFE),
                )),
                crate::phones::Answer::Denied => json(&serde_json::json!({ "error": "The Church Show computer didn't allow this phone." })).with_status_code(403),
                crate::phones::Answer::Gone => json(&serde_json::json!({ "error": "Nobody answered on the Church Show computer. Try again." })).with_status_code(404),
            }
        }
        // The phone Remote's home: services (current and upcoming first) and playlists.
        (Method::Get, ["api", "services"]) => {
            let lists = crate::oplist::listed();
            let current = crate::oplist::current_id(&lists);
            json(&lists.iter().map(|l| serde_json::json!({
            "src": format!("op:{}", l.id),
            "name": l.name,
            "date": l.date,
            "time": l.time,
            "service": l.is_service(),
            "current": current.as_deref() == Some(l.id.as_str()),
            "sections": l.headings(),
            "items": l.items.iter().filter(|e| !e.is_section()).count(),
        })).collect::<Vec<_>>())
        }
        // The congregation's Lyrics page: no PIN, words only.
        (Method::Get, ["lyrics"]) => html(LYRICS_HTML),
        (Method::Get, ["api", "lyrics"]) => match shared.ui.get() {
            Some(ui) => {
                let (src, index, showing) = { let l = shared.live.lock().unwrap(); (l.src.clone(), l.index, l.shown.is_some() && !l.slide_cleared && !l.black) };
                let mut v = ui.remote_lyrics(&src, index);
                if !showing { v["live"] = serde_json::Value::Null; }
                json(&v)
            }
            None => empty(404),
        },
        (Method::Get, ["api", "deck"]) => match (query_value(query, "src"), shared.ui.get()) {
            (Some(src), Some(ui)) if remote_src(shared, &src) => match ui.remote_deck(&src) {
                Ok(mut v) => {
                    // Following without the PIN: the slides on screen, not the speaker's notes.
                    if !signed_in {
                        for s in v["slides"].as_array_mut().into_iter().flatten() {
                            s["notes"] = "".into();
                        }
                    }
                    json(&v)
                }
                Err(_) => empty(404),
            },
            _ => empty(404),
        },
        (Method::Get, ["api", "thumb"]) => {
            let i = query_value(query, "i").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            let w = query_value(query, "w").and_then(|v| v.parse::<u32>().ok()).unwrap_or(480);
            match (query_value(query, "src"), shared.ui.get()) {
                (Some(src), Some(ui)) if remote_src(shared, &src) => match ui.remote_thumb(&src, i, w) {
                    Ok(png) => Response::from_data((*png).clone())
                        .with_header(header("Content-Type", "image/png"))
                        .with_header(header("Cache-Control", "max-age=300")),
                    Err(_) => empty(404),
                },
                _ => empty(404),
            }
        }
        (Method::Post, ["api", "open"]) => {
            let slide = query_value(query, "slide").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            match query_value(query, "src") {
                Some(src) if remote_src(shared, &src) => {
                    if proxy.send_event(Ev::Open { src, slide }).is_ok() { empty(204) } else { empty(503) }
                }
                _ => empty(404),
            }
        }
        (Method::Get, []) => html(REMOTE_HTML),
        (Method::Get, ["stage"]) => html(STAGE_HTML),
        (Method::Get, ["api", "slides"]) => {
            let revision = query.split('&').find_map(|kv| kv.strip_prefix("revision=")).and_then(|v| v.parse().ok());
            match shared.slides_at(revision) { Some(slides) => json(&slides), None => empty(409) }
        },
        (Method::Get, ["api", "state"]) => {
            let since: u64 = query.split('&').find_map(|kv| kv.strip_prefix("since=")).and_then(|v| v.parse().ok()).unwrap_or(0);
            let guard = shared.live.lock().unwrap_or_else(|e| e.into_inner());
            // Waits only while nothing changed. A version past ours (Church Show restarted) answers at once.
            let (guard, _) = shared
                .changed
                .wait_timeout_while(guard, Duration::from_secs(20), |l| l.version == since)
                .unwrap_or_else(|e| e.into_inner());
            let mut v = serde_json::to_value(&*guard).unwrap_or_default();
            drop(guard);
            // The stage message is for the stage: phones that aren't signed in (the congregation) don't get it.
            if !signed_in {
                v["stage_message"] = serde_json::Value::Null;
            }
            json(&v)
        }
        (Method::Post, ["api", "cmd", rest @ ..]) => match parse_cmd(rest) {
            Some(c) if send(c) => empty(204),
            Some(_) => empty(503),
            None => empty(404),
        },
        (Method::Options, _) => empty(204)
            .with_header(header("Access-Control-Allow-Methods", "GET, POST, OPTIONS"))
            .with_header(header("Access-Control-Allow-Headers", "Content-Type, X-PIN, X-Phone-Name")),
        _ => empty(404),
    };
    let _ = req.respond(resp);
}

/// Address other devices on the local network can use to reach this computer (no packets are sent).
/// The way out to the internet can be a VPN, whose address phones on the Wi-Fi can't reach, so the
/// address of a Wi-Fi or Ethernet connection wins over it.
pub fn lan_ip() -> Option<std::net::IpAddr> {
    // Tests: the address comes from a file, so a change of network can be acted out.
    if let Some(f) = std::env::var_os("OPENPRESENTER_TEST_LAN_IP_FILE") {
        return std::fs::read_to_string(f).ok()?.trim().parse().ok();
    }
    let routed = (|| {
        let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        s.connect("192.0.2.1:9").ok()?; // TEST-NET address; connect() on UDP only picks a route
        s.local_addr().ok().map(|a| a.ip())
    })();
    let local: Vec<(String, std::net::Ipv4Addr)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        // An unplugged cable or switched-off Wi-Fi can still hold an address.
        .filter(|i| i.is_oper_up())
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4) => Some((i.name, v4)),
            std::net::IpAddr::V6(_) => None,
        })
        .collect();
    pick_lan_ip(routed, &local)
}

/// A VPN or virtual adapter: its address isn't one phones on the same Wi-Fi can reach.
fn is_tunnel(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["utun", "tun", "tap", "ppp", "ipsec", "wg", "gif", "stf", "awdl", "llw", "bridge", "vmnet", "vboxnet", "docker", "veth", "zt"].iter().any(|p| n.starts_with(p))
        || ["vpn", "tunnel", "wireguard", "tailscale", "zerotier", "virtual", "vethernet", "hyper-v", "vmware", "loopback"].iter().any(|w| n.contains(w))
}

fn pick_lan_ip(routed: Option<std::net::IpAddr>, local: &[(String, std::net::Ipv4Addr)]) -> Option<std::net::IpAddr> {
    let usable: Vec<std::net::Ipv4Addr> = local.iter().filter(|(name, ip)| !ip.is_loopback() && !ip.is_link_local() && !is_tunnel(name)).map(|(_, ip)| *ip).collect();
    if let Some(r) = routed.filter(|r| matches!(r, std::net::IpAddr::V4(v4) if usable.contains(v4))) {
        return Some(r);
    }
    usable.iter().find(|ip| ip.is_private()).or(usable.first()).map(|ip| std::net::IpAddr::V4(*ip)).or(routed)
}

/// At most this many requests are handled at once (pictures, lists, other computers); more get "busy"
/// instead of tying up the computer. Phones waiting for the next change (Lyrics, Stage, Remote: a whole
/// congregation) have their own, larger allowance, and controls are never refused for being busy.
const MAX_BUSY: usize = 48;
const MAX_WAITING: usize = 1000;

/// Gives a request's place back when it finishes, even if it panics.
struct Slot(Option<Arc<std::sync::atomic::AtomicUsize>>);

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(n) = self.0.take() {
            n.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

/// What every listener shares: the show, the way to send it commands, the PIN and the request counts.
#[derive(Clone)]
struct Ctx {
    shared: Arc<Shared>,
    proxy: crate::proxy::Proxy,
    auth: Arc<Auth>,
    busy: Arc<std::sync::atomic::AtomicUsize>,
    waiting: Arc<std::sync::atomic::AtomicUsize>,
}

/// How often the Wi-Fi/Ethernet address is checked, so the Remote follows a laptop to another network.
const ADDRESS_CHECK: Duration = Duration::from_secs(10);

/// Starts the server. It listens on this computer (localhost) and on its Wi-Fi or Ethernet address only, never on a
/// VPN or a second network; when that address changes (another network, Wi-Fi back on) it moves to the new one.
/// Each request gets its own thread (long-polls block). Returns an error if the port is taken.
pub fn start(port: u16, shared: Arc<Shared>, proxy: crate::proxy::Proxy, auth: Arc<Auth>) -> anyhow::Result<()> {
    let ctx = Ctx { shared, proxy, auth, busy: Default::default(), waiting: Default::default() };
    let local = Server::http(("127.0.0.1", port)).map_err(|e| anyhow::anyhow!("can't listen on port {port}: {e}"))?;
    let mut lan_ip = lan_ip();
    let mut lan = match lan_ip {
        Some(ip) => Some(Arc::new(Server::http((ip, port)).map_err(|e| anyhow::anyhow!("can't listen on {ip} port {port}: {e}"))?)),
        None => None,
    };
    serve(Arc::new(local), ctx.clone())?;
    if let Some(s) = &lan {
        serve(s.clone(), ctx.clone())?;
    }
    std::thread::Builder::new().name("remote-address".into()).spawn(move || loop {
        std::thread::sleep(ADDRESS_CHECK);
        let now = self::lan_ip();
        if now == lan_ip {
            continue;
        }
        if let Some(old) = lan.take() {
            old.unblock();
        }
        lan = now.and_then(|ip| match Server::http((ip, port)) {
            Ok(s) => Some(Arc::new(s)),
            Err(e) => {
                eprintln!("remote: can't listen on {ip} port {port}: {e}");
                None
            }
        });
        if let Some(s) = &lan {
            if serve(s.clone(), ctx.clone()).is_err() {
                lan = None;
            } else if let Some(ip) = now {
                let url = format!("http://{ip}:{port}/");
                set_url(&url);
                // The workspace's address and QR code (Remote, Settings) follow.
                let _ = ctx.proxy.send_event(Ev::RemoteMoved(url));
            }
        }
        // Not listening yet: try again at the next check.
        lan_ip = if lan.is_some() { now } else { None };
    })?;
    Ok(())
}

/// Answers one listener's requests on a background thread until it is unblocked.
fn serve(server: Arc<Server>, ctx: Ctx) -> anyhow::Result<()> {
    std::thread::Builder::new().name("remote".into()).spawn(move || {
        use std::sync::atomic::Ordering::SeqCst;
        let Ctx { shared, proxy, auth, busy, waiting } = ctx;
        for req in server.incoming_requests() {
            let path = req.url().split('?').next().unwrap_or_default().to_string();
            let parts: Vec<&str> = path.trim_matches('/').split('/').filter(|p| !p.is_empty()).collect();
            let counter = if matches!(need(req.method(), &parts), Need::Pin | Need::Control) {
                None
            } else if parts == ["api", "state"] {
                Some((waiting.clone(), MAX_WAITING))
            } else {
                Some((busy.clone(), MAX_BUSY))
            };
            let slot = match counter {
                Some((n, most)) => {
                    if n.fetch_add(1, SeqCst) >= most {
                        n.fetch_sub(1, SeqCst);
                        let _ = req.respond(Response::from_string("busy").with_status_code(503));
                        continue;
                    }
                    Slot(Some(n))
                }
                None => Slot(None),
            };
            let (shared, proxy, auth) = (shared.clone(), proxy.clone(), auth.clone());
            // A thread that can't start drops the request (the connection closes) and gives its place back.
            let _ = std::thread::Builder::new().name("remote-req".into()).spawn(move || {
                let _slot = slot;
                // One request going wrong never takes the server down.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle(req, &shared, &proxy, &auth)));
            });
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn remote_address_is_the_wifi_one_when_a_vpn_carries_internet_traffic() {
        use std::net::{IpAddr, Ipv4Addr};
        let local = vec![
            ("lo0".to_string(), Ipv4Addr::new(127, 0, 0, 1)),
            ("en0".to_string(), Ipv4Addr::new(192, 168, 20, 91)),
            ("utun8".to_string(), Ipv4Addr::new(192, 168, 8, 3)),
            ("utun9".to_string(), Ipv4Addr::new(10, 10, 1, 2)),
        ];
        let vpn = Some(IpAddr::V4(Ipv4Addr::new(192, 168, 8, 3)));
        assert_eq!(super::pick_lan_ip(vpn, &local), Some(IpAddr::V4(Ipv4Addr::new(192, 168, 20, 91))));
        // No VPN: the routed Wi-Fi address as before.
        let wifi = Some(IpAddr::V4(Ipv4Addr::new(192, 168, 20, 91)));
        assert_eq!(super::pick_lan_ip(wifi, &local), wifi);
        // Windows adapter names.
        let win = vec![("WireGuard Tunnel".to_string(), Ipv4Addr::new(10, 0, 0, 2)), ("Wi-Fi".to_string(), Ipv4Addr::new(192, 168, 1, 40))];
        assert_eq!(super::pick_lan_ip(Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2))), &win), Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 40))));
        // A wired church computer (Windows names), with a VPN and a Hyper-V switch too.
        let wired = vec![
            ("vEthernet (Default Switch)".to_string(), Ipv4Addr::new(172, 20, 0, 1)),
            ("Ethernet".to_string(), Ipv4Addr::new(10, 0, 5, 20)),
            ("Tailscale".to_string(), Ipv4Addr::new(100, 64, 0, 3)),
        ];
        assert_eq!(super::pick_lan_ip(Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 3))), &wired), Some(IpAddr::V4(Ipv4Addr::new(10, 0, 5, 20))));
        assert_eq!(super::pick_lan_ip(Some(IpAddr::V4(Ipv4Addr::new(10, 0, 5, 20))), &wired), Some(IpAddr::V4(Ipv4Addr::new(10, 0, 5, 20))));
        // Wired and Wi-Fi both connected on a Mac: the one the system uses.
        let both = vec![("en0".to_string(), Ipv4Addr::new(192, 168, 1, 20)), ("en7".to_string(), Ipv4Addr::new(192, 168, 1, 21))];
        assert_eq!(super::pick_lan_ip(Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 21))), &both), Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 21))));
        // Only a tunnel: keep what the system routes to.
        assert_eq!(super::pick_lan_ip(vpn, &local[2..3]), vpn);
    }

    #[test]
    fn slide_revision_tracks_edits_and_rejects_an_outdated_state() {
        let shared = super::Shared::default();
        let before = super::SlideInfo { text: "Before".into(), ..Default::default() };
        shared.set_slides(vec![before.clone()]);
        shared.publish(Default::default());
        let first = shared.live.lock().unwrap().slides_version;
        assert!(first > 0);
        shared.set_slides(vec![before]);
        shared.publish(Default::default());
        assert_eq!(shared.live.lock().unwrap().slides_version, first);
        let after = super::SlideInfo { text: "After".into(), notes: "Edited notes".into(), ..Default::default() };
        shared.set_slides(vec![after]);
        assert!(shared.slides_at(Some(first)).is_none());
        shared.publish(Default::default());
        let second = shared.live.lock().unwrap().slides_version;
        assert_eq!(second, first + 1);
        assert_eq!(shared.slides_at(Some(second)).unwrap()[0].notes, "Edited notes");
        assert_eq!(shared.slides_at(None).unwrap()[0].text, "After");
        shared.set_slides(Vec::new());
        assert!(shared.slides_at(Some(second)).is_none());
    }

    use super::*;

    fn code(r: Result<(), Response<std::io::Cursor<Vec<u8>>>>) -> u16 {
        r.err().map_or(200, |r| r.status_code().0)
    }

    #[test]
    fn pin_lockout() {
        let a = Auth::new("4821".into());
        let ip = Some(IpAddr::from([10, 0, 0, 7]));
        let other = Some(IpAddr::from([10, 0, 0, 8]));
        assert_eq!(code(a.check(ip, None, false)), 401);
        assert_eq!(code(a.check(ip, Some("4821"), false)), 200);
        for _ in 0..4 {
            assert_eq!(code(a.check(ip, Some("0000"), false)), 401);
        }
        // 5th wrong guess locks this address, even for the right PIN.
        assert_eq!(code(a.check(ip, Some("0000"), false)), 401);
        assert_eq!(code(a.check(ip, Some("4821"), false)), 429);
        // Other devices are unaffected.
        assert_eq!(code(a.check(other, Some("4821"), false)), 200);
    }

    #[test]
    fn guessing_from_many_addresses_is_stopped_without_locking_out_the_team() {
        let a = Auth::new("482193".into());
        let at = |n: usize| Some(IpAddr::from([10, 0, (n / 250) as u8, (n % 250) as u8]));
        let start = Instant::now();
        let pastor = Some(IpAddr::from([10, 9, 0, 1]));
        assert_eq!(code(a.check_at(pastor, Some("482193"), false, start)), 200);
        // Each guess comes from a new address, so no address is ever locked out by itself.
        for n in 0..ALL_TRIES {
            assert_eq!(code(a.check_at(at(n), Some("000000"), false, start)), 401);
        }
        assert_eq!(code(a.check_at(at(900), Some("000000"), false, start)), 429);
        assert_eq!(code(a.check_at(at(901), Some("482193"), false, start)), 429, "the right PIN looks the same");
        assert_eq!(code(a.check_at(at(902), None, false, start)), 401, "no PIN isn't a guess");
        // The team keeps control: an address that signed in, an allowed phone on a new address, this computer.
        assert_eq!(code(a.check_at(pastor, Some("482193"), false, start)), 200);
        assert_eq!(code(a.check_at(at(903), Some("482193"), true, start)), 200);
        assert_eq!(code(a.check_at(Some(IpAddr::from([127, 0, 0, 1])), Some("482193"), false, start)), 200);
        // Refused guesses don't make the wait longer.
        let later = start + ALL_WINDOW;
        assert_eq!(code(a.check_at(at(904), Some("482193"), false, later)), 200);
    }

    #[test]
    fn query_values_are_decoded_and_sources_are_limited() {
        assert_eq!(super::query_value("src=op%3Aabc&i=2", "src").as_deref(), Some("op:abc"));
        assert_eq!(super::query_value("src=file%3A%2FUsers%2Fa+b.bcog", "src").as_deref(), Some("file:/Users/a b.bcog"));
        assert_eq!(super::query_value("i=2", "src"), None);
        assert_eq!(super::query_value("src=bad%2", "src"), Some("bad%2".into()));
        let shared = super::Shared::default();
        // Nothing live, no such service: refused.
        assert!(!super::remote_src(&shared, "file:/etc/passwd"));
        assert!(!super::remote_src(&shared, ""));
        shared.live.lock().unwrap().src = "file:/x.bcog".into();
        assert!(super::remote_src(&shared, "file:/x.bcog"));
        assert!(!super::remote_src(&shared, "file:/y.bcog"));
    }

    #[test]
    fn generated_pins_are_six_random_digits() {
        let pins: std::collections::HashSet<String> = (0..50).map(|_| generate_pin()).collect();
        assert!(pins.iter().all(|p| p.len() == 6 && p.bytes().all(|b| b.is_ascii_digit())), "{pins:?}");
        assert!(pins.len() > 40, "random, not one PIN over and over");
        assert_eq!(random_hex(32).len(), 64);
    }

    #[test]
    fn every_route_says_what_it_needs() {
        for p in [&["api", "services"][..], &["api", "slides"]] {
            assert_eq!(need(&Method::Get, p), Need::SignedIn, "{p:?}");
        }
        assert_eq!(need(&Method::Get, &["api", "deck"]), Need::SignedInOrLive);
        assert_eq!(need(&Method::Get, &["api", "thumb"]), Need::SignedInOrLive);
        for p in [&["api", "state"][..], &["api", "lyrics"], &["lyrics"], &[], &["stage"], &["api", "phone", "wait"]] {
            assert_eq!(need(&Method::Get, p), Need::Nothing, "{p:?} stays public");
        }
        assert_eq!(need(&Method::Get, &["api", "catalog"]), Need::RemoteOn);
        assert_eq!(need(&Method::Get, &["api", "playlists"]), Need::RemoteOn);
        assert_eq!(need(&Method::Post, &["api", "auth"]), Need::Pin);
        assert_eq!(need(&Method::Post, &["api", "phone"]), Need::Pin);
        for (m, p) in [
            (Method::Post, &["api", "cmd", "next"][..]),
            (Method::Post, &["api", "play", "0", "1"]),
            (Method::Post, &["api", "open"]),
        ] {
            assert_eq!(need(&m, p), Need::Control, "{p:?}");
        }
    }

    fn verdict(need: Need, c: &Caller, pin_ok: bool) -> &'static str {
        let pin = || if pin_ok { Ok(()) } else { Err(empty(401)) };
        match decide(need, c, pin) {
            Ok(()) => "ok",
            Err(Refusal::Host) => "host",
            Err(Refusal::ListsOff) => "lists off",
            Err(Refusal::ReadOff) => "read off",
            Err(Refusal::ControlOff) => "control off",
            Err(Refusal::NeedPin) => "need pin",
            Err(Refusal::ForeignPage) => "foreign",
            Err(Refusal::Pin(_)) => "pin",
            Err(Refusal::PhoneNotAllowed) => "phone",
        }
    }

    #[test]
    fn only_a_lyrics_qr_code_on_shows_the_words_and_nothing_else() {
        let c = Caller { host_ok: true, live_src: true, ..Default::default() };
        assert_eq!(verdict(Need::Nothing, &c, true), "ok");
        assert_eq!(verdict(Need::RemoteOn, &c, true), "lists off");
        assert_eq!(verdict(Need::SignedInOrLive, &c, true), "read off");
        assert_eq!(verdict(Need::Control, &c, true), "control off");
        assert_eq!(verdict(Need::Nothing, &Caller::default(), true), "host", "a web domain pointed at the church");
    }

    #[test]
    fn with_the_remote_on_private_reads_need_signing_in_except_whats_live() {
        let c = Caller { host_ok: true, remote_on: true, ..Default::default() };
        assert_eq!(verdict(Need::SignedIn, &c, true), "need pin");
        assert_eq!(verdict(Need::SignedInOrLive, &c, true), "need pin");
        let live = Caller { live_src: true, ..c };
        assert_eq!(verdict(Need::SignedInOrLive, &live, true), "ok", "the live slides and pictures");
        assert_eq!(verdict(Need::SignedIn, &live, true), "need pin", "every service still needs the PIN");
        let signed = Caller { host_ok: true, remote_on: true, signed_in: true, ..Default::default() };
        assert_eq!(verdict(Need::SignedIn, &signed, true), "ok");
    }

    #[test]
    fn controls_need_the_pin_and_an_allowed_phone_but_apps_only_the_pin() {
        let app = Caller { host_ok: true, remote_on: true, ..Default::default() };
        assert_eq!(verdict(Need::Control, &app, true), "ok");
        assert_eq!(verdict(Need::Control, &app, false), "pin");
        let phone = Caller { browser: true, ..app };
        assert_eq!(verdict(Need::Control, &phone, true), "phone");
        assert_eq!(verdict(Need::Pin, &phone, true), "ok", "a phone may sign in and ask to be allowed");
        let allowed = Caller { host_ok: true, remote_on: true, browser: true, phone_allowed: true, ..Default::default() };
        assert_eq!(verdict(Need::Control, &allowed, true), "ok");
        let foreign = Caller { foreign: true, ..allowed };
        let mut asked = false;
        assert!(matches!(decide(Need::Control, &foreign, || { asked = true; Ok(()) }), Err(Refusal::ForeignPage)));
        assert!(!asked, "a page from another site never reaches the PIN check (no lockout counted)");
    }

    #[test]
    fn reading_with_a_wrong_pin_counts_toward_the_lockout() {
        let ip = Some(IpAddr::from([10, 0, 0, 7]));
        let caller = || Caller { host_ok: true, remote_on: true, ..Default::default() };
        let read = |a: &Auth, need: Need, pin: Option<&str>| {
            let mut who = caller();
            let refused = sign_in_with_pin(&mut who, need, ip, pin, a);
            (who.signed_in, refused.map(|r| r.status_code().0))
        };
        // Each kind of reading route, `/api/state` included, shares one count.
        for need in [Need::SignedIn, Need::SignedInOrLive, Need::Nothing, Need::RemoteOn] {
            let a = Auth::new("482193".into());
            assert_eq!(read(&a, need, Some("482193")), (true, None), "{need:?}: apps read with the PIN header");
            for _ in 0..5 {
                assert_eq!(read(&a, need, Some("000000")), (false, Some(401)), "{need:?}");
            }
            assert_eq!(read(&a, need, Some("482193")), (false, Some(429)), "{need:?}: the right PIN looks the same while locked out");
            assert_eq!(code(a.check(ip, Some("482193"), false)), 429, "the controls are locked too");
            assert_eq!(read(&a, need, None), (false, None), "public reading goes on");
        }
        // Controls check the PIN in `decide`: a wrong one isn't counted here as well.
        let a = Auth::new("482193".into());
        for _ in 0..10 {
            assert_eq!(read(&a, Need::Control, Some("000000")), (false, None));
        }
        assert_eq!(code(a.check(ip, Some("482193"), false)), 200);
        // Another web page, or the Remote off, never reaches the PIN.
        for mut who in [Caller { foreign: true, ..caller() }, Caller { remote_on: false, ..caller() }, Caller { host_ok: false, ..caller() }] {
            assert!(sign_in_with_pin(&mut who, Need::SignedIn, ip, Some("482193"), &a).is_none() && !who.signed_in);
        }
    }

    #[test]
    fn only_the_cookie_signs_a_request_in_without_the_pin_check() {
        let a = Auth::new("482193".into());
        let request = |name: &str, value: &str| -> Request { tiny_http::TestRequest::new().with_header(header(name, value)).into() };
        assert!(!a.has_session(&request("X-PIN", "482193")));
        let session = a.new_session();
        assert!(a.has_session(&request("Cookie", session.split(';').next().unwrap())));
        // A signed-in phone stays signed in while its address is locked out.
        let ip = Some(IpAddr::from([10, 0, 0, 7]));
        for _ in 0..5 { let _ = a.check(ip, Some("000000"), false); }
        let mut who = Caller { host_ok: true, remote_on: true, signed_in: true, ..Default::default() };
        assert!(sign_in_with_pin(&mut who, Need::SignedIn, ip, Some("000000"), &a).is_none() && who.signed_in);
    }

    #[test]
    fn sessions_expire_and_old_ones_make_room() {
        let a = Auth::new("123456".into());
        let cookie = a.new_session();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        let token = cookie.split(';').next().unwrap().trim_start_matches("cs_session=").to_string();
        assert!(a.sessions.lock().unwrap().contains_key(&token));
        a.sessions.lock().unwrap().insert(token.clone(), Instant::now() - Duration::from_secs(1));
        a.new_session();
        assert!(!a.sessions.lock().unwrap().contains_key(&token), "expired sessions are dropped");
    }
}
