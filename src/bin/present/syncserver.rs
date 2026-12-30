//! The sync server: which one it is, and how to reach it. Nothing else in Church Show builds a
//! server's URL or makes an HTTP client for it.
//!
//! The two are kept apart on purpose. `ServerName` is the Web Address a person typed, or the key they
//! confirmed on the local network: two churches can both have a server at 192.168.1.20. `SyncServer`
//! sends the requests.
//!
//! A server's word about its ID, name, key or Web Address proves nothing, because they're all public.
//! `SyncServer::proof` is the proof that an address belongs to the server with a key.

use crate::localserver::{self, Proof, ServerId, ServerKey};
use base64::Engine as _;
use reqwest::blocking::{Body, ClientBuilder, RequestBuilder, Response};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::io::Read as _;
use std::net::SocketAddr;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Which server, and why it's trusted: that never changes. Saved state is stored under it. Requests are
/// never sent to it: there's no `Display`, so it can't slip into a URL. Use `SyncServer` for requests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum ServerName {
    /// The server at a Web Address that a person typed.
    Web(WebName),
    /// The server with a key that a person confirmed by its Server Code.
    Local(LocalName),
}

/// A Web Address as a person typed it, checked and tidied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WebName(String);

/// A server's ID and its whole key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalName {
    pub id: ServerId,
    pub key: ServerKey,
}

/// What the text of a local name starts with. Versions before 0.91.0 can't read such a name as an address,
/// so to them this computer has no server.
const LOCAL: &str = "local:";

impl From<ServerName> for String {
    fn from(name: ServerName) -> String {
        name.saved()
    }
}

impl TryFrom<String> for ServerName {
    type Error = String;
    fn try_from(s: String) -> Result<ServerName, String> {
        let Some(rest) = s.strip_prefix(LOCAL) else { return Ok(ServerName::Web(WebName(s))) };
        let (id, key) = rest.split_once('-').ok_or("not a server's name")?;
        Ok(ServerName::Local(LocalName { id: id.to_string().try_into()?, key: key.to_string().try_into()? }))
    }
}

impl WebName {
    /// A server address as typed, checked and tidied: https, or plain http only for this
    /// computer (testing). https:// is added when it's left out. The name has no trailing slash.
    pub fn typed(typed: &str) -> Result<WebName, String> {
        let s = typed.trim().trim_end_matches('/');
        if s.is_empty() {
            return Err("Enter the server address, like https://sync.example.org".into());
        }
        let s = &if s.contains("://") { s.to_string() } else { format!("https://{s}") };
        let bad = || "Enter the server address, like https://sync.example.org".to_string();
        let url = reqwest::Url::parse(s).map_err(|_| bad())?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
        match url.scheme() {
            "https" => {}
            "http" if local => {}
            "http" => return Err("The server address must start with https:// so your password is sent securely.".into()),
            _ => return Err(bad()),
        }
        if url.host_str().is_none() || url.query().is_some() || url.fragment().is_some() || url.path() != "/" || !url.username().is_empty() {
            return Err(bad());
        }
        Ok(WebName(s.to_string()))
    }

    pub fn address(&self) -> &str {
        &self.0
    }
}

impl ServerName {
    /// Reads a name from the settings.
    pub fn from_saved(saved: &str) -> Option<ServerName> {
        match ServerName::try_from(saved.to_string()).ok()? {
            ServerName::Web(_) => WebName::typed(saved).ok().map(ServerName::Web),
            local => Some(local),
        }
    }

    /// The name as text: in the settings, and as the account name of the saved sign-in. Never for a
    /// URL, or to show (it can be an ID and a key).
    pub fn saved(&self) -> String {
        match self {
            ServerName::Web(name) => name.0.clone(),
            ServerName::Local(name) => format!("{LOCAL}{}-{}", name.id.as_str(), String::from(name.key)),
        }
    }

    /// Whether this way goes to what the name stands for: the typed address, or the confirmed key. Only
    /// there go an email and a password, and only a refusal from there means signed out.
    pub fn is_root(&self, way: &Way) -> bool {
        match (self, way) {
            (ServerName::Web(name), Way::Web(address)) => name.0 == *address,
            (ServerName::Local(name), Way::Local(_, key)) => name.key == *key,
            _ => false,
        }
    }

    /// The library preference that says how far this computer has read a space's changes.
    pub fn sync_key(&self, space: &str) -> String {
        format!("sync:{}:{space}", self.saved())
    }

    /// The library preference that lists a space's changes that couldn't be put in.
    pub fn sync_fail_key(&self, space: &str) -> String {
        format!("sync-fail:{}:{space}", self.saved())
    }

    /// Whose copy Shared with me is.
    pub fn shared_account(&self, personal_space: &str) -> String {
        format!("{}|{personal_space}", self.saved())
    }
}

/// A Web Address in small letters, without the usual port: the way servers give theirs.
pub fn tidy(address: &str) -> String {
    reqwest::Url::parse(address).map(|u| u.origin().ascii_serialization()).unwrap_or_else(|_| address.into())
}

/// A Web Address that a server gave, if it follows the rules for a typed one and is written the tidy way.
/// Only https, only plain names, and never an address on a local network.
pub fn web_address(given: &str) -> Option<String> {
    let plain = |name: &str| {
        let part = |p: &str| !p.is_empty() && p.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'));
        name != "localhost" && !name.ends_with(".localhost") && name.split('.').all(part)
    };
    let url = reqwest::Url::parse(given).ok()?;
    let host = url.host_str()?;
    let is_ip = host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok();
    let ok = url.scheme() == "https" && (is_ip || plain(host)) && localserver::typed(given).is_none() && WebName::typed(given).is_ok() && tidy(given) == given;
    ok.then(|| given.into())
}

/// Where requests are sent, and how the server there is checked.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    /// A Web Address: its certificate is checked as any website's is.
    Web(String),
    /// A Local Connection: the server must have this key.
    Local(SocketAddr, ServerKey),
}

/// How to reach a server now. Everything that talks to the server shares it, so a new way counts for
/// the next request everywhere. `connection` chooses it.
#[derive(Default)]
pub struct Route {
    now: Mutex<Now>,
    looked: Condvar,
    /// Wakes the thread that looks for a way.
    pub wake: Arc<Wake>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    /// None: there's no way to try.
    pub way: Option<Way>,
    /// The last look got no answer there. It's still tried: one slow answer doesn't mean the server is gone.
    pub silent: bool,
    pub trouble: Trouble,
    /// When a look found that.
    pub at: Stamp,
    /// Goes up with each new way.
    pub turn: u64,
    /// Requests wait for a look that isn't done yet: the first, and the first with a new sign-in.
    pub looking: bool,
    /// Which look that is. An earlier one that ends late doesn't count.
    look: u64,
}

/// What a look found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub way: Option<Way>,
    pub silent: bool,
    pub trouble: Trouble,
}

/// Why the server can't be used, or not on the local network.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Trouble {
    #[default]
    None,
    /// The server on the local network has another key than the one a person confirmed.
    OtherKey,
    /// The server's Web Address doesn't take the sign-in any more. Only the local network can say so for sure.
    SignInEnded,
    /// servers.json has nothing about this server: it's missing or was damaged.
    Lost,
}

/// A moment, by two clocks. One stops while a computer sleeps, and a person can set the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    ran: Instant,
    clock: SystemTime,
}

impl Default for Stamp {
    fn default() -> Stamp {
        Stamp { ran: Instant::now(), clock: SystemTime::now() }
    }
}

impl Stamp {
    /// Whether that's longer ago than this, or can't be told: the clock went back, or it went on while
    /// the computer slept.
    pub fn is_older_than(&self, age: Duration) -> bool {
        const DRIFT: Duration = Duration::from_secs(10);
        let ran = self.ran.elapsed();
        self.clock.elapsed().map_or(true, |clock| ran.max(clock) >= age || clock.saturating_sub(ran) > DRIFT)
    }
}

/// How long a request waits for a look, which usually takes less than 2 seconds.
const FIRST_LOOK: Duration = Duration::from_secs(5);

/// How long a proof of a Web Address lasts. `connection` asks for the next one before that.
const PROVED: Duration = Duration::from_secs(6 * 60);
/// How long a request waits for a new proof.
const PROVING: Duration = Duration::from_secs(20);

impl Now {
    /// Why the server can't be reached.
    fn problem(&self) -> &'static str {
        match self.trouble {
            Trouble::None => "Church Show can't reach your sync server from this network. Your work is safe on this computer and syncs once the server is in reach. If the server has a new address on this network, type it in Settings → Account → Local Address…",
            Trouble::OtherKey => "The server on your network has another key than the one you confirmed, so Church Show doesn't send it anything. See Settings → Account",
            Trouble::SignInEnded => "Your sign-in to the sync server may have ended. Your work is safe on this computer. Sign out and in again when you're on the server's network",
            Trouble::Lost => LOST,
        }
    }
}

/// What to do when servers.json has nothing about a confirmed server.
pub const LOST: &str = "Church Show doesn't have this server's details any more. Your work is safe on this computer. In Settings → Account, sign out, remove the server and add it again";

impl Route {
    fn starting(way: Option<Way>, looking: bool, wake: Arc<Wake>) -> Arc<Route> {
        Arc::new(Route { now: Mutex::new(Now { way, looking, ..Default::default() }), looked: Condvar::new(), wake })
    }

    pub fn now(&self) -> Now {
        self.now.lock().unwrap().clone()
    }

    /// Somebody signed in: requests wait for a look that knows it.
    pub fn look_again(&self) {
        let mut now = self.now.lock().unwrap();
        now.looking = true;
        now.look += 1;
        self.wake.ask(Asked::Now);
    }

    /// What a look begins with, and what was asked up to now: this look answers it, so it doesn't make another one.
    pub fn begin(&self) -> (Now, Asked) {
        let now = self.now.lock().unwrap();
        (now.clone(), self.wake.wait(Duration::ZERO))
    }

    /// Whether somebody signed in since a look began at `began`.
    pub fn is_outdated(&self, began: &Now) -> bool {
        self.now.lock().unwrap().look != began.look
    }

    /// What a look found that began at `began`. Returns whether that's news.
    pub fn found(&self, began: &Now, found: Found) -> bool {
        let mut now = self.now.lock().unwrap();
        if now.look != began.look {
            return false;
        }
        let before = now.clone();
        now.looking = false;
        now.turn += (now.way != found.way) as u64;
        (now.way, now.silent, now.trouble, now.at) = (found.way, found.silent, found.trouble, Stamp::default());
        self.looked.notify_all();
        (now.turn, now.silent, now.trouble, now.looking) != (before.turn, before.silent, before.trouble, before.looking)
    }

    /// The way for a request that starts now. A Web Address that isn't the server's root is only used on a
    /// fresh proof, so after the computer slept, the first request waits for a new one.
    fn way(&self, is_root: impl Fn(&Way) -> bool) -> Result<Way, String> {
        let needs_proof = |now: &Now| matches!(&now.way, Some(way @ Way::Web(_)) if !is_root(way));
        let mut now = self.now.lock().unwrap();
        let old = needs_proof(&now) && now.at.is_older_than(PROVED);
        if old && !now.looking {
            now.looking = true;
            now.look += 1;
            self.wake.ask(Asked::Now);
        }
        let now = self.looked.wait_timeout_while(now, if old { PROVING } else { FIRST_LOOK }, |now| now.looking).unwrap().0;
        match &now.way {
            Some(way) if !(now.looking && needs_proof(&now)) => Ok(way.clone()),
            _ => Err(now.problem().into()),
        }
    }

    /// The clock went on (while the computer slept) or back.
    #[cfg(test)]
    pub fn clock_moved(&self, on: bool) {
        let by = Duration::from_secs(120);
        let mut now = self.now.lock().unwrap();
        now.at.clock = if on { now.at.clock - by } else { now.at.clock + by };
    }
}

/// Lets a request that can't connect ask for another look.
#[derive(Default)]
pub struct Wake {
    asked: Mutex<Asked>,
    bell: Condvar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Asked {
    #[default]
    No,
    /// Soon: a request couldn't connect. Many of these don't mean many looks.
    Soon,
    /// Now: there's something new to try.
    Now,
    /// Now, and the server is asked about itself again too: a person asked.
    Person,
}

impl Wake {
    pub fn ask(&self, when: Asked) {
        let mut asked = self.asked.lock().unwrap();
        if when > *asked {
            *asked = when;
        }
        self.bell.notify_all();
    }

    /// Waits until somebody asks, or this long.
    pub fn wait(&self, most: Duration) -> Asked {
        let asked = self.asked.lock().unwrap();
        std::mem::take(&mut *self.bell.wait_timeout_while(asked, most, |asked| *asked == Asked::No).unwrap().0)
    }
}

/// A server, and how to reach it now.
#[derive(Clone)]
pub struct SyncServer {
    name: ServerName,
    route: Arc<Route>,
}

/// A request on its way to the server. If it can't connect, another way is looked for.
pub struct Request {
    inner: RequestBuilder,
    wake: Arc<Wake>,
    /// It goes to what the server's name stands for (`ServerName::is_root`).
    to_root: bool,
}

/// Marks an answer that didn't come from there.
#[derive(Clone)]
struct NotRoot;

/// Whether this answer means that the computer is signed out.
pub fn signs_out(answer: &Response) -> bool {
    answer.status().as_u16() == 401 && answer.extensions().get::<NotRoot>().is_none()
}

impl Request {
    fn with(self, change: impl FnOnce(RequestBuilder) -> RequestBuilder) -> Request {
        Request { inner: change(self.inner), ..self }
    }

    pub fn bearer_auth(self, token: &str) -> Request {
        self.with(|r| r.bearer_auth(token))
    }

    pub fn json(self, body: &impl Serialize) -> Request {
        self.with(|r| r.json(body))
    }

    pub fn query(self, query: &impl Serialize) -> Request {
        self.with(|r| r.query(query))
    }

    pub fn header(self, name: &str, value: String) -> Request {
        self.with(|r| r.header(name, value))
    }

    pub fn body(self, body: Body) -> Request {
        self.with(|r| r.body(body))
    }

    pub fn send(self) -> reqwest::Result<Response> {
        let mut answer = self.inner.send().inspect_err(|_| self.wake.ask(Asked::Soon))?;
        if !self.to_root {
            answer.extensions_mut().insert(NotRoot);
            if answer.status().as_u16() == 401 {
                // The wrong place for this sign-in.
                self.wake.ask(Asked::Now);
            }
        }
        Ok(answer)
    }
}

/// The same server is equal however it's reached, so another way to it never looks like another
/// server or another sign-in.
impl PartialEq for SyncServer {
    fn eq(&self, other: &SyncServer) -> bool {
        self.name == other.name
    }
}

impl SyncServer {
    /// A server that's always reached the same way.
    pub fn new(name: ServerName, way: Way) -> SyncServer {
        SyncServer { name, route: Route::starting(Some(way), false, Default::default()) }
    }

    /// The server in use. With `looking`, requests wait for the first look, so they don't start on
    /// the internet when the server is in the room.
    pub fn in_use(name: ServerName, way: Option<Way>, looking: bool, wake: Arc<Wake>) -> SyncServer {
        SyncServer { name, route: Route::starting(way, looking, wake) }
    }

    pub fn route(&self) -> &Arc<Route> {
        &self.route
    }

    /// The server at a Web Address, as typed.
    pub fn at_web(name: WebName) -> SyncServer {
        let way = Way::Web(name.0.clone());
        SyncServer::new(ServerName::Web(name), way)
    }

    /// The server a build gets its updates from. Its address is set when the app is built, not typed.
    pub fn for_updates(address: &str) -> SyncServer {
        SyncServer::at_web(WebName(address.trim_end_matches('/').to_string()))
    }

    /// A server with another name than its address.
    #[cfg(test)]
    pub fn reached_at(name: &str, address: String) -> SyncServer {
        SyncServer::new(ServerName::Web(WebName(name.into())), Way::Web(address))
    }

    pub fn name(&self) -> &ServerName {
        &self.name
    }

    /// Where requests go now, to show.
    pub fn address(&self) -> String {
        match self.route.now().way {
            Some(Way::Web(web)) => web,
            Some(Way::Local(at, _)) => localserver::shown(at),
            None => String::new(),
        }
    }

    /// A plain message for a connection problem on the way to this server.
    pub fn offline(&self, e: &reqwest::Error) -> String {
        let now = self.route.now();
        if e.is_connect() && matches!(now.way, Some(Way::Local(..))) { now.problem().into() } else { crate::sync_client::offline(e) }
    }

    /// Asks the server at this Web Address to prove that the address belongs to the server with this key. It
    /// signs the address and a number that's new each time, and it signs only for the address on its own Local
    /// Connections card. So a server that passes the question on to another one gets no proof for itself.
    pub fn proof(&self, key: ServerKey) -> Proof {
        const MOST: usize = 4096;
        let Some(Way::Web(web)) = self.route.now().way else { return Proof::No };
        let address = tidy(&web);
        let mut nonce = [0u8; 32];
        if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut nonce).is_err() {
            return Proof::NoAnswer;
        }
        let asked = [("nonce", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(nonce)), ("address", address.clone())];
        let answer = self.update_request(Method::GET, "/v1/proof", Duration::from_secs(10)).ok().and_then(|r| r.query(&asked).send().ok());
        let Some(answer) = answer else { return Proof::NoAnswer };
        match answer.status().as_u16() {
            200 => {}
            400 | 404 => return Proof::No,
            _ => return Proof::NoAnswer,
        }
        let mut text = Vec::new();
        match answer.take(MOST as u64 + 1).read_to_end(&mut text) {
            Ok(_) if text.len() <= MOST => localserver::proven_key(&text, &nonce, &address, key),
            _ => Proof::NoAnswer,
        }
    }

    /// Starts a request to this server, with this computer's free space. `path` starts with a slash.
    /// `per_read` limits each wait for data, so a stalled connection gives up instead of hanging
    /// (long downloads still work).
    pub fn request(&self, method: Method, path: &str, per_read: Duration) -> Result<Request, String> {
        self.start(builder(per_read).default_headers(free_space_headers(crate::thiscomputer::free_space())), method, path)
    }

    /// The same without the free space, for app updates.
    pub fn update_request(&self, method: Method, path: &str, per_read: Duration) -> Result<Request, String> {
        self.start(builder(per_read), method, path)
    }

    /// Every request starts here, and this is the only place that reads the address. A request keeps the
    /// address it started with. The next one reads it again: the upload after the check, the rest of a
    /// download, the next wait. So callers keep the server and a path, never a URL.
    fn start(&self, http: ClientBuilder, method: Method, path: &str) -> Result<Request, String> {
        // Some paths come from the server. Without the slash, one could name another host.
        if !path.starts_with('/') {
            return Err("The server gave an address that Church Show can't use.".into());
        }
        let way = self.route.way(|way| self.name.is_root(way)).inspect_err(|_| self.route.wake.ask(Asked::Soon))?;
        let to_root = self.name.is_root(&way);
        let (http, address) = match way {
            Way::Web(address) => (http, address),
            Way::Local(at, key) => (localserver::pinned(http, key), format!("https://{at}")),
        };
        let http = http.build().map_err(|e| format!("Church Show couldn't start a secure connection ({e})."))?;
        Ok(Request { inner: http.request(method, format!("{address}{path}")), wake: self.route.wake.clone(), to_root })
    }
}

/// The User-Agent names the app version, the operating system and the processor (see thiscomputer).
fn builder(per_read: Duration) -> ClientBuilder {
    reqwest::blocking::Client::builder()
        .user_agent(crate::thiscomputer::user_agent())
        .connect_timeout(Duration::from_secs(15))
        .timeout(per_read)
        // Long uploads and downloads: keep the connection open while waiting.
        .tcp_keepalive(Duration::from_secs(30))
        // Never follow a redirect: it could send a password or token somewhere else.
        .redirect(reqwest::redirect::Policy::none())
}

/// The header that tells the sync server how much space is free on this computer (bytes, on the disk
/// that holds Church Show's data). Left out when it isn't known.
const FREE_SPACE_HEADER: &str = "X-Free-Space";

fn free_space_headers(free: Option<u64>) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(bytes) = free {
        headers.insert(FREE_SPACE_HEADER, reqwest::header::HeaderValue::from(bytes));
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_header_only_when_known() {
        assert!(free_space_headers(None).is_empty());
        let h = free_space_headers(Some(148_000_000_000));
        assert_eq!(h.get("x-free-space").unwrap(), "148000000000");
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn server_addresses() {
        let check_server = |typed| WebName::typed(typed).map(|name| name.address().to_string());
        assert_eq!(check_server(" https://sync.example.org/ ").unwrap(), "https://sync.example.org");
        assert_eq!(check_server("http://127.0.0.1:18099").unwrap(), "http://127.0.0.1:18099");
        assert_eq!(check_server("http://localhost:8080").unwrap(), "http://localhost:8080");
        assert_eq!(check_server("sync.example.org").unwrap(), "https://sync.example.org");
        assert_eq!(check_server("sync.example.org:8443/").unwrap(), "https://sync.example.org:8443");
        for bad in ["http://sync.example.org", "http://localhost.evil.example", "http://127.0.0.1.nip.io", "ftp://x.org", "sync.example.org/path", "two words", "https://x.org/path", "https://u@x.org", ""] {
            assert!(check_server(bad).is_err(), "{bad}");
        }
    }

    /// The keys that 0.90.7 saved state under, written out in full.
    #[test]
    fn saved_state_from_0_90_7_keeps_its_keys() {
        let server = SyncServer::reached_at("https://sync.example.org", "https://192.0.2.10:47811".into());
        let name = server.name();
        assert_eq!(name.saved(), "https://sync.example.org");
        assert_eq!(ServerName::from_saved("https://sync.example.org").as_ref(), Some(name), "a computer signed in with 0.90.7");
        assert_eq!(name.sync_key("sp1"), "sync:https://sync.example.org:sp1");
        assert_eq!(name.sync_fail_key("sp1"), "sync-fail:https://sync.example.org:sp1");
        assert_eq!(name.shared_account("sp1"), "https://sync.example.org|sp1");
    }

    #[test]
    fn another_way_to_a_server_is_still_the_same_server() {
        let name = "https://sync.example.org";
        let local = SyncServer::reached_at(name, "https://192.0.2.10:47811".into());
        assert!(local == SyncServer::reached_at(name, name.into()));
        assert!(local != SyncServer::reached_at("https://other.example.org", "https://192.0.2.10:47811".into()));
    }

    #[test]
    fn a_path_cant_send_a_request_to_another_host() {
        let server = SyncServer::for_updates("https://sync.example.org/");
        let get = |path| server.update_request(Method::GET, path, Duration::from_secs(1)).map(|r| r.inner.build().unwrap().url().to_string());
        assert_eq!(get("/v1/updates").unwrap(), "https://sync.example.org/v1/updates");
        for bad in ["@evil.example/x", ".evil.example/x", ":8443/x", "https://evil.example/x", ""] {
            assert!(get(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_server_can_only_give_a_real_web_address() {
        assert_eq!(web_address("https://sync.example.org").as_deref(), Some("https://sync.example.org"));
        assert_eq!(web_address("https://sync.example.org:8443").as_deref(), Some("https://sync.example.org:8443"));
        for bad in ["https://Sync.Example.org", "https://sync.example.org:443", "https://sync.example.org/", "https://sync.example.org.", "https://sync..example.org", "https://sync.example.org:08443", "https://localhost", "https://[fd00::5]", "http://sync.example.org", "http://127.0.0.1:8080", "sync.example.org", "https://192.168.1.20", "https://10.0.0.5:47811", "https://sync.example.org/path", "https://u@sync.example.org", "", "local:x"] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }
}
