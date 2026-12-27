//! Talking to the suite's sync server (accounts, and later library sync): one HTTP client,
//! the server address rules, and typed requests and answers (see suite-sync API.md).
//! No UI state lives here.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

/// This app's name on the server.
pub const APP_ID: &str = "churchshow";

/// The HTTP client every request uses. `per_read` limits each wait for data, so a stalled
/// connection gives up instead of hanging (long downloads still work).
/// Requests to the user's own sync server use `Client::http`, which adds this computer's free space.
pub fn http(per_read: Duration) -> Result<reqwest::blocking::Client, String> {
    builder(per_read).build().map_err(no_client)
}

/// The User-Agent names the app version, the operating system and the processor (see thiscomputer).
fn builder(per_read: Duration) -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
        .user_agent(crate::thiscomputer::user_agent())
        .connect_timeout(Duration::from_secs(15))
        .timeout(per_read)
        // Long uploads and downloads: keep the connection open while waiting.
        .tcp_keepalive(Duration::from_secs(30))
        // Never follow a redirect: it could send a password or token somewhere else.
        .redirect(reqwest::redirect::Policy::none())
}

fn no_client(e: reqwest::Error) -> String {
    format!("Church Show couldn't start a secure connection ({e}).")
}

/// The header that tells the sync server how much space is free on this computer (bytes, on the disk
/// that holds Church Show's data). Left out when it isn't known.
pub const FREE_SPACE_HEADER: &str = "X-Free-Space";

fn free_space_headers(free: Option<u64>) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(bytes) = free {
        headers.insert(FREE_SPACE_HEADER, reqwest::header::HeaderValue::from(bytes));
    }
    headers
}

/// A plain message for a connection problem.
pub fn offline(e: &reqwest::Error) -> String {
    if e.is_timeout() && !e.is_connect() {
        "The transfer took too long and stopped (the connection may be slow). Church Show tries again soon.".into()
    } else if e.is_body() {
        "The transfer stopped partway (the connection dropped or is too slow). Church Show tries again soon.".into()
    } else if e.is_connect() || e.is_timeout() {
        "Church Show couldn't reach the server. Check the internet connection and try again.".into()
    } else {
        format!("The server couldn't be reached ({e}). Try again later.")
    }
}

/// What an answer that didn't come from the sync server itself means (Cloudflare and the
/// proxy in front of it answer with their own pages, not the server's JSON).
pub fn not_ours(code: u16) -> String {
    match code {
        413 => "The file is too big to send through Cloudflare, the proxy in front of the server (it allows 100 MB).".into(),
        429 => "The server is busy right now (error 429). Church Show tries again soon.".into(),
        502..=504 => format!("The sync server isn't answering right now (error {code}). Try again in a few minutes."),
        520..=527 | 530 => format!("Cloudflare couldn't get an answer from the sync server (error {code}). Check the server is running, then try again."),
        _ => format!("The server answered {code}. Try again later."),
    }
}

/// A server address as typed, checked and tidied: https, or plain http only for this
/// computer (testing). https:// is added when it's left out. Returns the address without a trailing slash.
pub fn check_server(typed: &str) -> Result<String, String> {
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
    Ok(s.to_string())
}

// ------------------------------------------------------------------ answers

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct User {
    pub id: String,
    pub email: String,
    pub name: String,
    pub admin: bool,
    pub disabled: bool,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub app: String,
    pub name: String,
    pub last_seen: i64,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Storage {
    pub used: u64,
    pub limit: Option<u64>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Me {
    pub user: User,
    pub device_id: String,
    pub devices: Vec<Device>,
    pub storage: Storage,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct AdminAccount {
    #[serde(flatten)]
    pub user: User,
    pub devices: u64,
    pub storage_used: u64,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Space {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub role: String,
    /// Who the space belongs to (servers before sharing don't say).
    #[serde(default)]
    pub owner: Option<Owner>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Owner {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Spaces {
    pub epoch: String,
    pub spaces: Vec<Space>,
}

/// A synced item as the server has it.
#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Record {
    pub id: String,
    pub space: String,
    pub kind: String,
    pub rev: i64,
    pub seq: i64,
    pub deleted: bool,
    pub name: String,
    pub body: Option<Value>,
    pub blob: Option<String>,
    #[serde(default)]
    pub refs: Vec<String>,
    pub modified_device: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Changes {
    pub epoch: String,
    pub changes: Vec<Record>,
    pub upto: i64,
    pub more: bool,
}

/// What the server did with one pushed change.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    Ok { rev: i64, seq: i64 },
    Conflict { current: Option<Record> },
    MissingBlobs { hashes: Vec<String> },
    Denied { reason: String },
    Invalid { reason: String },
}

#[derive(Deserialize, Clone, Debug)]
pub struct OpResult {
    pub op_id: String,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Deserialize)]
struct PushAnswer {
    results: Vec<OpResult>,
}

#[derive(Deserialize)]
struct LoginAnswer {
    token: String,
}

#[derive(Deserialize)]
struct MadeUp {
    password: Option<String>,
}

#[derive(Deserialize)]
struct Created {
    user: User,
    password: Option<String>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: String,
}

/// Why a request didn't work.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// This computer's sign-in isn't accepted any more (signed out elsewhere, account off).
    SignedOut(String),
    Other(String),
}

impl Refused {
    pub fn message(self) -> String {
        match self {
            Refused::SignedOut(m) | Refused::Other(m) => m,
        }
    }
}

impl From<String> for Refused {
    fn from(m: String) -> Self {
        Refused::Other(m)
    }
}

/// What a change to someone's account is (admins).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AccountChange {
    TurnOff,
    TurnOn,
    MakeAdmin,
    RemoveAdmin,
}

impl AccountChange {
    fn body(self) -> Value {
        match self {
            AccountChange::TurnOff => json!({ "disabled": true }),
            AccountChange::TurnOn => json!({ "disabled": false }),
            AccountChange::MakeAdmin => json!({ "admin": true }),
            AccountChange::RemoveAdmin => json!({ "admin": false }),
        }
    }
}

/// What may be new on the server, and the marker to send next time (see `Client::wait`).
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Signal {
    pub marker: String,
    #[serde(default)]
    pub library: bool,
    #[serde(default)]
    pub teams: bool,
    #[serde(default)]
    pub releases: bool,
}

impl Signal {
    pub fn any(&self) -> bool {
        self.library || self.teams || self.releases
    }
}

/// How a request for signals ended.
#[derive(Debug, PartialEq)]
pub enum Waited {
    Answered(Signal),
    SignedOut,
    /// A server from before signals.
    TooOld,
    /// No connection, or the server can't answer now.
    Failed,
}

// ------------------------------------------------------------------ requests

/// Requests to one server, with or without this computer's sign-in. Equal when both are the same.
#[derive(Clone, PartialEq)]
pub struct Client {
    pub server: String,
    pub(super) token: Option<String>,
}

impl Client {
    pub fn new(server: String, token: Option<String>) -> Client {
        Client { server, token }
    }

    /// The HTTP client for requests to this sync server (only to it): `http` plus this computer's free space.
    pub(crate) fn http(&self, per_read: Duration) -> Result<reqwest::blocking::Client, String> {
        builder(per_read).default_headers(free_space_headers(crate::thiscomputer::free_space())).build().map_err(no_client)
    }

    pub(super) fn request<T: DeserializeOwned>(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<T, Refused> {
        let mut req = self.http(Duration::from_secs(60))?.request(method, format!("{}{path}", self.server));
        if let Some(t) = &self.token {
            req = req.bearer_auth(t);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req.send().map_err(|e| offline(&e))?;
        let code = res.status().as_u16();
        if res.status().is_success() {
            let text = res.text().map_err(|e| offline(&e))?;
            // Some answers have no body (204); they read as JSON null.
            return serde_json::from_str(if text.is_empty() { "null" } else { &text }).map_err(|_| Refused::Other("The server's answer wasn't understood. Church Show may need an update.".into()));
        }
        let msg = res.json::<ErrorBody>().map(|e| e.error).unwrap_or_else(|_| not_ours(code));
        Err(if code == 401 && self.token.is_some() { Refused::SignedOut(msg) } else { Refused::Other(msg) })
    }

    /// Checks that a Church Show sync server answers at this address.
    pub fn hello(&self) -> Result<(), Refused> {
        let res = self.http(Duration::from_secs(20))?.get(format!("{}/health", self.server)).send().map_err(|e| match e.is_connect() {
            true => format!("Church Show couldn't reach {}. Check the address and the internet connection.", self.server),
            false => offline(&e),
        })?;
        let code = res.status().as_u16();
        // Only the sync server answers {"ok":true,"version":"…"}; another website may well answer 200.
        let ours = res.json::<Value>().is_ok_and(|v| v["ok"] == true && v["version"].is_string());
        match code {
            200 if ours => Ok(()),
            500.. => Err(not_ours(code).into()),
            _ => Err(format!("There's no Church Show sync server at {}. Check the address with the person who runs the server.", self.server).into()),
        }
    }

    /// Signs in; the answer is this computer's token.
    pub fn login(&self, email: &str, password: &str, device: &str) -> Result<String, Refused> {
        let body = json!({ "email": email.trim(), "password": password, "app": APP_ID, "device": device });
        Client::new(self.server.clone(), None).request::<LoginAnswer>(reqwest::Method::POST, "/v1/login", Some(body)).map(|a| a.token)
    }

    pub fn logout(&self) -> Result<(), Refused> {
        self.request::<Value>(reqwest::Method::POST, "/v1/logout", None).map(|_| ())
    }

    pub fn me(&self) -> Result<Me, Refused> {
        self.request(reqwest::Method::GET, "/v1/me", None)
    }

    /// A wrong current password is an ordinary refusal (the server answers 403), never a
    /// sign-out.
    pub fn change_password(&self, old: &str, new: &str) -> Result<(), Refused> {
        self.request::<Value>(reqwest::Method::POST, "/v1/password", Some(json!({ "old": old, "new": new }))).map(|_| ())
    }

    pub fn remove_device(&self, id: &str) -> Result<(), Refused> {
        self.request::<Value>(reqwest::Method::DELETE, &format!("/v1/devices/{id}"), None).map(|_| ())
    }

    pub fn accounts(&self) -> Result<Vec<AdminAccount>, Refused> {
        self.request(reqwest::Method::GET, "/v1/admin/accounts", None)
    }

    /// Adds an account; the second value is a password the server made up, to pass on.
    pub fn add_account(&self, name: &str, email: &str, password: Option<&str>, admin: bool) -> Result<(User, Option<String>), Refused> {
        let c: Created = self.request(reqwest::Method::POST, "/v1/admin/accounts", Some(json!({ "email": email, "name": name, "password": password, "admin": admin })))?;
        Ok((c.user, c.password))
    }

    /// A new made-up password for someone (their devices are signed out).
    pub fn reset_password(&self, id: &str) -> Result<Option<String>, Refused> {
        self.request::<MadeUp>(reqwest::Method::POST, &format!("/v1/admin/accounts/{id}/password"), Some(json!({}))).map(|m| m.password)
    }

    pub fn change_account(&self, id: &str, change: AccountChange) -> Result<(), Refused> {
        self.request::<Value>(reqwest::Method::PATCH, &format!("/v1/admin/accounts/{id}"), Some(change.body())).map(|_| ())
    }

    /// Uploads a file (by its SHA-256) unless this account already did, calling `progress`
    /// with bytes sent.
    pub fn upload(&self, path: &std::path::Path, sha256: &str, size: u64, progress: std::sync::Arc<dyn Fn(u64) + Send + Sync>) -> Result<(), Refused> {
        let url = format!("{}/v1/blobs/{sha256}", self.server);
        let token = self.token.clone().unwrap_or_default();
        let have = self.http(Duration::from_secs(30))?.head(&url).bearer_auth(&token).send().map_err(|e| offline(&e))?;
        if have.status().is_success() {
            return Ok(());
        }
        struct Counting<R> {
            inner: R,
            sent: u64,
            progress: std::sync::Arc<dyn Fn(u64) + Send + Sync>,
        }
        impl<R: std::io::Read> std::io::Read for Counting<R> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.inner.read(buf)?;
                self.sent += n as u64;
                (self.progress)(self.sent);
                Ok(n)
            }
        }
        let f = std::fs::File::open(path).map_err(|e| Refused::Other(format!("Church Show couldn't read {} ({e}).", path.display())))?;
        let reader = Counting { inner: f, sent: 0, progress };
        // As long as the file needs at 2 Mbps, plus a minute.
        let res = self.http(Duration::from_secs(60 + size / 250_000))?
            .put(&url)
            .bearer_auth(&token)
            .body(reqwest::blocking::Body::sized(reader, size))
            .send()
            .map_err(|e| offline(&e))?;
        if res.status().is_success() {
            return Ok(());
        }
        let code = res.status().as_u16();
        let msg = match res.json::<ErrorBody>() {
            Ok(e) => e.error,
            Err(_) => not_ours(code),
        };
        Err(if code == 401 { Refused::SignedOut(msg) } else { Refused::Other(msg) })
    }

    /// Downloads a file by its SHA-256 into `dest`, checking the bytes match.
    /// Downloads a file, telling `progress` (bytes so far, total or 0) as it goes.
    /// Stops (and deletes what came) past `max` bytes.
    pub fn download(&self, sha256: &str, dest: &std::path::Path, max: u64, progress: &dyn Fn(u64, u64)) -> Result<(), Refused> {
        use sha2::{Digest, Sha256};
        use std::io::{Read, Write};
        let url = format!("{}/v1/blobs/{sha256}", self.server);
        let mut res = self.http(Duration::from_secs(30 * 60))?.get(&url).bearer_auth(self.token.clone().unwrap_or_default()).send().map_err(|e| offline(&e))?;
        let code = res.status().as_u16();
        if !res.status().is_success() {
            let msg = res.json::<ErrorBody>().map(|e| e.error).unwrap_or_else(|_| not_ours(code));
            return Err(if code == 401 { Refused::SignedOut(msg) } else { Refused::Other(msg) });
        }
        let write_err = |e: std::io::Error| Refused::Other(format!("Church Show couldn't save a synced file ({e})."));
        let total = res.content_length().unwrap_or(0);
        let too_big = || Refused::Other("A synced file was bigger than Church Show accepts, so it wasn't downloaded.".into());
        if total > max {
            return Err(too_big());
        }
        let mut got_bytes = 0u64;
        let mut out = std::fs::File::create(dest).map_err(write_err)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = res.read(&mut buf).map_err(|e| Refused::Other(format!("The download stopped ({e}). Church Show tries again soon.")))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(write_err)?;
            got_bytes += n as u64;
            if got_bytes > max {
                drop(out);
                let _ = std::fs::remove_file(dest);
                return Err(too_big());
            }
            progress(got_bytes, total);
        }
        out.sync_all().map_err(write_err)?;
        let got = churchshow::library::hex(&h.finalize());
        if got != sha256 {
            let _ = std::fs::remove_file(dest);
            return Err(Refused::Other("A synced file arrived damaged. Church Show tries again soon.".into()));
        }
        Ok(())
    }

    /// Asks whether anything is new since `since` (None: the first time). The server holds the request for up
    /// to `hold` until there is. Blocks that long, and gives up after 25 seconds more.
    pub fn wait(&self, since: Option<&str>, hold: Duration) -> Waited {
        let Ok(mut url) = reqwest::Url::parse(&format!("{}/v1/wait", self.server)) else { return Waited::Failed };
        url.query_pairs_mut().append_pair("seconds", &hold.as_secs().max(1).to_string());
        if let Some(marker) = since {
            url.query_pairs_mut().append_pair("since", marker);
        }
        let Ok(http) = self.http(hold + Duration::from_secs(25)) else { return Waited::Failed };
        let Ok(res) = http.get(url).bearer_auth(self.token.as_deref().unwrap_or_default()).send() else { return Waited::Failed };
        match res.status().as_u16() {
            200 => res.json().map_or(Waited::Failed, Waited::Answered),
            401 => Waited::SignedOut,
            404 => Waited::TooOld,
            _ => Waited::Failed,
        }
    }

    pub fn spaces(&self) -> Result<Spaces, Refused> {
        self.request(reqwest::Method::GET, "/v1/spaces", None)
    }

    pub fn changes(&self, space: &str, since: i64) -> Result<Changes, Refused> {
        self.request(reqwest::Method::GET, &format!("/v1/changes?space={space}&since={since}&limit=500"), None)
    }

    /// Sends changes (see API.md: op_id, id, space, kind, base_rev, name, body | blob | deleted).
    pub fn push(&self, ops: Vec<Value>) -> Result<Vec<OpResult>, Refused> {
        self.request::<PushAnswer>(reqwest::Method::POST, "/v1/push", Some(json!({ "ops": ops }))).map(|a| a.results)
    }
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

    /// A real request to a listener on this computer: the sync server gets the User-Agent and X-Free-Space,
    /// a request through plain `http` (app updates) gets the User-Agent only.
    #[test]
    fn sync_requests_carry_this_computers_details() {
        crate::thiscomputer::warm();
        let wait = std::time::Instant::now();
        while crate::thiscomputer::free_space().is_none() && wait.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let free = crate::thiscomputer::free_space().expect("this Mac's free space");
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        assert!(addr.port() >= 10000, "{addr}");
        let seen = std::thread::spawn(move || {
            let mut all = Vec::new();
            for _ in 0..2 {
                let request = server.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
                let headers: Vec<(String, String)> = request.headers().iter().map(|h| (h.field.as_str().as_str().to_ascii_lowercase(), h.value.as_str().to_string())).collect();
                println!("{} {}", request.method(), request.url());
                for (k, v) in &headers {
                    println!("  {k}: {v}");
                }
                all.push(headers);
                request.respond(tiny_http::Response::from_string("{}").with_status_code(200)).unwrap();
            }
            all
        });
        let client = Client::new(format!("http://{addr}"), Some("probe-token".into()));
        let _: Value = client.request(reqwest::Method::GET, "/v1/me", None).unwrap();
        http(Duration::from_secs(5)).unwrap().get(format!("http://{addr}/v1/updates/churchshow")).send().unwrap();
        let all = seen.join().unwrap();
        let get = |h: &Vec<(String, String)>, k: &str| h.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let ua = crate::thiscomputer::user_agent();
        assert_eq!(get(&all[0], "user-agent").as_deref(), Some(ua));
        assert_eq!(get(&all[0], "x-free-space"), Some(free.to_string()));
        assert_eq!(get(&all[1], "user-agent").as_deref(), Some(ua));
        assert_eq!(get(&all[1], "x-free-space"), None);
    }

    /// Only an address where the sync server itself answers is taken.
    #[test]
    fn hello_knows_the_sync_server() {
        for (code, body, ok) in [(200, r#"{"ok":true,"version":"0.22.1a"}"#, true), (200, "<html>A website</html>", false), (404, "{}", false), (503, r#"{"ok":true,"version":"1"}"#, false)] {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let addr = server.server_addr().to_ip().unwrap();
            let seen = std::thread::spawn(move || {
                let request = server.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
                let url = request.url().to_string();
                request.respond(tiny_http::Response::from_string(body).with_status_code(code)).unwrap();
                url
            });
            assert_eq!(Client::new(format!("http://{addr}"), None).hello().is_ok(), ok, "{code} {body}");
            assert_eq!(seen.join().unwrap(), "/health");
        }
    }

    #[test]
    fn server_addresses() {
        assert_eq!(check_server(" https://sync.example.org/ ").unwrap(), "https://sync.example.org");
        assert_eq!(check_server("http://127.0.0.1:18099").unwrap(), "http://127.0.0.1:18099");
        assert_eq!(check_server("http://localhost:8080").unwrap(), "http://localhost:8080");
        assert_eq!(check_server("sync.example.org").unwrap(), "https://sync.example.org");
        assert_eq!(check_server("sync.example.org:8443/").unwrap(), "https://sync.example.org:8443");
        for bad in ["http://sync.example.org", "http://localhost.evil.example", "http://127.0.0.1.nip.io", "ftp://x.org", "sync.example.org/path", "two words", "https://x.org/path", "https://u@x.org", ""] {
            assert!(check_server(bad).is_err(), "{bad}");
        }
    }
}
