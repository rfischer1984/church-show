//! Sync servers on the church's own network: hearing their announcements, reading their key, and
//! the Server Code people compare.
//!
//! A server there has no certificate a computer could check by itself. It proves who it is with its
//! own key: `meet` reads it, a person compares the code made from it once, and after that every
//! connection must have that key (`pinned`). Nothing private is sent before the comparison.

use crate::syncserver::LocalName;
use base64::Engine as _;
use reqwest::blocking::ClientBuilder;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName as TlsName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a connection on the local network may take to open.
const CONNECT: Duration = Duration::from_secs(5);

/// The usual port for Local Connections.
pub const PORT: u16 = 47811;

/// A server announces itself every 5 seconds. One not heard for this long is gone.
const GONE_AFTER: Duration = Duration::from_secs(17);
/// Most addresses kept for one server.
pub const MAX_ADDRESSES: usize = 8;

// ------------------------------------------------------------------ the ID, the key and the code

/// A server's ID: it stays the same when the server's address or key changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerId(String);

impl TryFrom<String> for ServerId {
    type Error = String;
    fn try_from(s: String) -> Result<ServerId, String> {
        let ok = s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if ok { Ok(ServerId(s)) } else { Err("not a server ID".into()) }
    }
}

impl From<ServerId> for String {
    fn from(id: ServerId) -> String {
        id.0
    }
}

impl ServerId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The SHA-256 of a server's public key (its SubjectPublicKeyInfo).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ServerKey([u8; 32]);

impl TryFrom<String> for ServerKey {
    type Error = String;
    fn try_from(s: String) -> Result<ServerKey, String> {
        let bad = || "not a server key".to_string();
        let digits: Vec<u8> = s.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>().ok_or_else(bad)?;
        let bytes: Vec<u8> = digits.chunks(2).map(|p| p[0] << 4 | p.get(1).copied().unwrap_or(0)).collect();
        if s.len() != 64 { Err(bad()) } else { bytes.try_into().map(ServerKey).map_err(|_| bad()) }
    }
}

impl From<ServerKey> for String {
    fn from(key: ServerKey) -> String {
        churchshow::library::hex(&key.0)
    }
}

impl ServerKey {
    fn of(certificate: &CertificateDer<'_>) -> Result<ServerKey, rustls::Error> {
        let parsed = rustls::server::ParsedCertificate::try_from(certificate)?;
        Ok(ServerKey(Sha256::digest(parsed.subject_public_key_info()).into()))
    }

    /// The Server Code, like "DYQM-ECRH-AA64": what people compare instead of the whole key. The
    /// server's admin page works it out the same way.
    pub fn code(&self) -> String {
        const LETTERS: &[u8; 23] = b"ACDEFGHJKMNPQRTWXY34679";
        let mut made = [0u8; 32];
        let rounds = std::num::NonZeroU32::new(100_000).expect("not zero");
        ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, rounds, b"church-show-sync server code v1", &self.0, &mut made);
        let mut n = u64::from_be_bytes(made[..8].try_into().expect("8 bytes"));
        let mut code = String::new();
        for i in 0..12 {
            if i == 4 || i == 8 {
                code.push('-');
            }
            code.push(LETTERS[(n % 23) as usize] as char);
            n /= 23;
        }
        code
    }
}

// ------------------------------------------------------------------ addresses

/// An address on the church's own network, or this computer: the only ones used for Local
/// Connections. The same rule as the server's.
pub fn is_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// A typed address on the church's own network, like 192.168.1.20 (the usual port) or
/// 192.168.1.20:8443. None: not one, so it's a Web Address. An http:// address isn't one either.
pub fn typed(typed: &str) -> Option<SocketAddr> {
    let s = typed.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://").unwrap_or(s);
    let bare = s.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(s);
    let at = s.parse().ok().or_else(|| Some(SocketAddr::new(bare.parse().ok()?, PORT)))?;
    usable(at).then_some(at)
}

/// An address as people type it: without the usual port.
pub fn shown(at: SocketAddr) -> String {
    if at.port() == PORT { at.ip().to_string() } else { at.to_string() }
}

/// Whether a Local Connection may go to this address.
pub fn usable(at: SocketAddr) -> bool {
    at.port() != 0 && is_private(at.ip())
}

/// Longest server name shown.
const MAX_TITLE: usize = 40;

/// A server's name as it can be shown: one short line. Anybody can give a server any name, so it always
/// stands on a line of its own, never inside a sentence of Church Show's.
pub fn tidy_title(name: &str) -> String {
    let shown: String = name.chars().filter(|c| !is_hidden(*c)).collect();
    let mut words = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() > MAX_TITLE {
        words = words.chars().take(MAX_TITLE - 1).collect::<String>().trim_end().to_string() + "…";
    }
    words
}

/// Characters that can't be seen, or that turn the text around them: Unicode's controls and its
/// Default_Ignorable_Code_Point list, and the empty Braille pattern.
fn is_hidden(c: char) -> bool {
    c.is_control() && !c.is_whitespace()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

// ------------------------------------------------------------------ the address proof

/// What a server signs to prove that a Web Address is its own.
fn proof_text(nonce: &[u8; 32], address: &str) -> Vec<u8> {
    [b"church-show-sync address proof v1\0".as_slice(), nonce, b"\0", address.as_bytes()].concat()
}

/// A key that signed for a Web Address. Only `proven_key` makes one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proven(ServerKey);

impl Proven {
    pub fn key(self) -> ServerKey {
        self.0
    }
}

/// What asking for a proof gave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Proof {
    Good(Proven),
    /// The server says no, or another key signed.
    No,
    /// It can't say now: too busy, or cut off.
    NoAnswer,
}

/// Reads the answer to GET /v1/proof: whether this key signed for this address.
pub fn proven_key(answer: &[u8], nonce: &[u8; 32], address: &str, key: ServerKey) -> Proof {
    #[derive(Deserialize)]
    struct Answer {
        spki: String,
        signature: String,
    }
    /// How the public half of every P-256 key starts, before its 65 bytes.
    const P256: [u8; 26] = [0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00];
    // Something else on the way can answer too, like a proxy with a page of its own.
    let Ok(answer) = serde_json::from_slice::<Answer>(answer) else { return Proof::NoAnswer };
    let signed = || {
        let b64 = base64::engine::general_purpose::STANDARD;
        let (spki, signature) = (b64.decode(answer.spki).ok()?, b64.decode(answer.signature).ok()?);
        if key != ServerKey(Sha256::digest(&spki).into()) {
            return None;
        }
        let point = spki.strip_prefix(&P256).filter(|p| p.len() == 65)?;
        let public = ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, point);
        public.verify(&proof_text(nonce, address), &signature).ok()
    };
    signed().map_or(Proof::No, |()| Proof::Good(Proven(key)))
}

// ------------------------------------------------------------------ connections

/// Takes one key, or any key and remembers it. Either way the server must prove it holds the key's
/// private half: that's the signature check. Names and dates aren't looked at.
#[derive(Debug)]
struct KeyCheck {
    wanted: Option<ServerKey>,
    seen: Mutex<Option<ServerKey>>,
    proofs: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for KeyCheck {
    fn verify_server_cert(&self, certificate: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &TlsName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        let key = ServerKey::of(certificate)?;
        *self.seen.lock().unwrap() = Some(key);
        match self.wanted {
            Some(wanted) if wanted != key => Err(rustls::CertificateError::ApplicationVerificationFailure.into()),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("only TLS 1.3 is used here".into()))
    }

    fn verify_tls13_signature(&self, message: &[u8], certificate: &CertificateDer<'_>, signed: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, certificate, signed, &self.proofs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.proofs.supported_schemes()
    }
}

/// The same cryptography as every other request (ring).
#[allow(deprecated)] // Only for having no post-quantum algorithms, and the server doesn't need them.
pub fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn checked(builder: ClientBuilder, wanted: Option<ServerKey>) -> (ClientBuilder, Arc<KeyCheck>) {
    let provider = provider();
    let check = Arc::new(KeyCheck { wanted, seen: Mutex::new(None), proofs: provider.signature_verification_algorithms });
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("ring has TLS 1.3")
        .dangerous()
        .with_custom_certificate_verifier(check.clone())
        .with_no_client_auth();
    // A proxy is for the internet.
    (builder.use_preconfigured_tls(tls).https_only(true).no_proxy().connect_timeout(CONNECT), check)
}

/// Makes an HTTP client that only talks to the server with this key. Any other server gets nothing.
pub fn pinned(builder: ClientBuilder, key: ServerKey) -> ClientBuilder {
    checked(builder, Some(key)).0
}

/// A server as it introduces itself. Only its key is proven: anyone can say any ID and name.
#[derive(Clone, Debug, PartialEq)]
pub struct Met {
    pub at: SocketAddr,
    pub key: ServerKey,
    pub id: ServerId,
    pub title: String,
}

impl Met {
    /// The name this server gets once a person confirms its code.
    pub fn name(&self) -> LocalName {
        LocalName { id: self.id.clone(), key: self.key }
    }
}

/// Reads the key of the server at this address, and asks who it is. Sends nothing about this
/// computer or its account.
pub fn meet(at: SocketAddr, wait: Duration) -> Option<Met> {
    #[derive(Deserialize)]
    struct Hello {
        server_id: ServerId,
        #[serde(default)]
        name: String,
    }
    if !usable(at) {
        return None;
    }
    let builder = ClientBuilder::new().redirect(reqwest::redirect::Policy::none()).timeout(wait);
    let (builder, check) = checked(builder, None);
    let answer = builder.connect_timeout(wait.min(CONNECT)).build().ok()?.get(format!("https://{at}/v1/hello")).send().ok().filter(|r| r.status().is_success())?;
    let mut text = Vec::new();
    answer.take(4096).read_to_end(&mut text).ok()?;
    let hello: Hello = serde_json::from_slice(&text).ok()?;
    let key = (*check.seen.lock().unwrap())?;
    Some(Met { at, key, id: hello.server_id, title: tidy_title(&hello.name) })
}

/// Meets the servers at these addresses at the same time. They're in the order they answered.
pub fn meet_all(addresses: &[SocketAddr], wait: Duration) -> impl Iterator<Item = Met> {
    let (send, met) = std::sync::mpsc::channel();
    for at in addresses.iter().copied() {
        let send = send.clone();
        let _ = std::thread::Builder::new().name("find server".into()).spawn(move || {
            if let Some(m) = meet(at, wait) {
                let _ = send.send(m);
            }
        });
    }
    let end = Instant::now() + wait + Duration::from_millis(200);
    std::iter::from_fn(move || met.recv_timeout(end.saturating_duration_since(Instant::now())).ok())
}

// ------------------------------------------------------------------ announcements

/// Most servers tried at once, and how long one has to answer. On a local network that's plenty, and the
/// ones that don't exist make room soon.
const AT_ONCE: usize = 8;
const TRY: Duration = Duration::from_millis(1500);
/// A listed server is met again this often, and taken off the list when it's silent twice.
const AGAIN: Duration = Duration::from_secs(10);
/// Not sooner than this, however many packets ask for it.
const AT_LEAST: Duration = Duration::from_secs(2);
/// Before trying an address again that didn't answer.
const SILENT: Duration = Duration::from_secs(30);
/// Most computers remembered, most addresses for each, and most servers listed.
const MAX_SENDERS: usize = 4096;
const MAX_PORTS: usize = 2;
const MAX_LISTED: usize = 32;

/// An address that a computer announced as its own.
struct Heard {
    at: SocketAddr,
    /// The ID it gave last: only a hint of whose address it is.
    id: ServerId,
    last: Instant,
    /// How often it was heard. A real server says it again and again.
    times: u32,
    tried: Option<Instant>,
    running: bool,
    silent: u8,
    /// The server that answered: it's listed.
    met: Option<Met>,
}

impl Heard {
    fn is_gone(&self) -> bool {
        !self.running && self.met.is_none() && self.last.elapsed() >= GONE_AFTER
    }

    /// Whether it may be tried now.
    fn is_due(&self) -> bool {
        let wait = if self.met.is_some() { AGAIN } else { SILENT };
        !self.running && self.tried.is_none_or(|t| t.elapsed() >= wait)
    }
}

/// One computer that sent announcements.
#[derive(Default)]
struct Sender {
    heard: Vec<Heard>,
    /// When one of its addresses was last tried.
    served: Option<Instant>,
}

#[derive(Default)]
struct Senders {
    all: HashMap<IpAddr, Sender>,
    workers: usize,
    /// The list was last on screen.
    wanted: Option<Instant>,
    #[cfg(test)]
    most_workers: usize,
}

/// The servers on this network. Announcements can come from anyone, so they're only a reason to look
/// somewhere. The list holds servers that answered, each with the key it proved, and only a server's own
/// silence takes it off.
#[derive(Default)]
pub struct Listening(Mutex<Senders>);

impl Listening {
    /// Takes in a packet from the network. Returns whether it was a sync server's.
    pub fn packet(&self, bytes: &[u8], from: SocketAddr) -> bool {
        #[derive(Deserialize)]
        struct Announcement {
            app: String,
            id: ServerId,
            port: u16,
            #[serde(default)]
            bye: bool,
        }
        if bytes.len() > 1024 {
            return false;
        }
        let Ok(a) = serde_json::from_slice::<Announcement>(bytes) else { return false };
        // Its own address, never one it names.
        let at = SocketAddr::new(from.ip(), a.port);
        if a.app != "ChurchShowSync" || !usable(at) {
            return false;
        }
        let mut senders = self.0.lock().unwrap();
        if !senders.all.contains_key(&at.ip()) && senders.all.len() >= MAX_SENDERS {
            senders.all.retain(|_, s| !s.heard.iter().all(Heard::is_gone));
            if senders.all.len() >= MAX_SENDERS {
                return true;
            }
        }
        let heard = &mut senders.all.entry(at.ip()).or_default().heard;
        heard.retain(|h| !h.is_gone());
        if let Some(h) = heard.iter_mut().find(|h| h.at == at) {
            if a.bye {
                // Anyone can say goodbye for a server, so it's asked itself.
                h.tried = h.tried.filter(|t| t.elapsed() < AT_LEAST);
            } else {
                (h.id, h.last, h.times) = (a.id, Instant::now(), h.times.saturating_add(1));
            }
        } else if !a.bye {
            // One that was tried in vain makes room. One that waits for its turn or is listed doesn't.
            if heard.len() >= MAX_PORTS {
                let Some(old) = heard.iter().position(|h| h.silent > 0 && h.met.is_none() && !h.running) else { return true };
                heard.remove(old);
            }
            heard.push(Heard { at, id: a.id, last: Instant::now(), times: 1, tried: None, running: false, silent: 0, met: None });
        }
        true
    }

    /// Where a server that says it has this ID was heard lately, the ones heard most often first.
    pub fn addresses(&self, id: &ServerId) -> Vec<SocketAddr> {
        let senders = self.0.lock().unwrap();
        let mut found: Vec<&Heard> = senders.all.values().flat_map(|s| &s.heard).filter(|h| h.id == *id && h.last.elapsed() < GONE_AFTER).collect();
        found.sort_by_key(|h| std::cmp::Reverse(h.times));
        found.iter().map(|h| h.at).collect()
    }

    /// Meets the servers that were heard, and again those that answered, in the background. Called
    /// often while the list is on screen.
    pub fn look_around(self: &Arc<Self>) {
        let mut senders = self.0.lock().unwrap();
        senders.wanted = Some(Instant::now());
        let due = senders.all.values().flat_map(|s| &s.heard).filter(|h| h.is_due()).take(AT_ONCE).count();
        for _ in senders.workers..due {
            let me = self.clone();
            if std::thread::Builder::new().name("find server".into()).spawn(move || while me.try_next() {}).is_ok() {
                senders.workers += 1;
            }
        }
        #[cfg(test)]
        {
            senders.most_workers = senders.most_workers.max(senders.workers);
        }
    }

    /// Tries the next address. Returns whether there may be more to do.
    fn try_next(&self) -> bool {
        let next = {
            let mut senders = self.0.lock().unwrap();
            let next = if senders.wanted.is_some_and(|w| w.elapsed() < Duration::from_secs(1)) { senders.next() } else { None };
            if next.is_none() {
                senders.workers -= 1;
            }
            next
        };
        let Some(at) = next else { return false };
        let met = meet(at, TRY);
        let mut senders = self.0.lock().unwrap();
        let listed = senders.all.values().flat_map(|s| &s.heard).filter(|h| h.met.is_some()).count();
        let Some(h) = senders.all.get_mut(&at.ip()).and_then(|s| s.heard.iter_mut().find(|h| h.at == at)) else { return true };
        (h.running, h.tried) = (false, Some(Instant::now()));
        match met {
            Some(met) if h.met.is_some() || listed < MAX_LISTED => (h.met, h.silent) = (Some(met), 0),
            _ => {
                h.silent = h.silent.saturating_add(1);
                if h.silent >= 2 {
                    h.met = None;
                }
            }
        }
        true
    }

    /// The servers that answered, by name: each key once.
    pub fn servers(&self) -> Vec<Met> {
        let mut list: Vec<Met> = Vec::new();
        for met in self.0.lock().unwrap().all.values().flat_map(|s| &s.heard).filter_map(|h| h.met.as_ref()) {
            match list.iter_mut().find(|m| m.key == met.key) {
                Some(m) if met.at < m.at => *m = met.clone(),
                Some(_) => {}
                None => list.push(met.clone()),
            }
        }
        list.sort_by_cached_key(|m| (m.title.to_lowercase(), String::from(m.key)));
        list
    }
}

impl Senders {
    /// The next address to try, marked as running. Listed servers go first, then those heard again and again:
    /// made-up ones rarely are. Among those, the computer that had its turn longest ago.
    fn next(&mut self) -> Option<SocketAddr> {
        let due = self.all.iter().flat_map(|(ip, s)| s.heard.iter().filter(|h| h.is_due() && !h.is_gone()).map(move |h| (h.met.is_none(), h.times < 2, s.served, h.last, *ip, h.at)));
        let (.., ip, at) = due.min()?;
        let sender = self.all.get_mut(&ip)?;
        sender.served = Some(Instant::now());
        sender.heard.iter_mut().find(|h| h.at == at)?.running = true;
        Some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standin::StandIn;
    use crate::sync_client::{Client, Waited};
    use crate::syncserver::{ServerName, SyncServer, Way, WebName};

    const WAIT: Duration = Duration::from_secs(5);

    /// The example in the server's own tests (RFC 6979, A.2.5).
    #[test]
    fn the_server_code_is_the_one_on_the_admin_page() {
        let key = "5a7a78cca4a0f420d9bc62bb669c3c2759e39f723d3ae10dcbe0f0815a07ecd4".to_string();
        let read = ServerKey::try_from(key.clone()).unwrap();
        assert_eq!(read.code(), "DYQM-ECRH-AA64");
        assert_eq!(String::from(read), key);
        for bad in ["", "5a7a", &key[1..], &format!("{key}00"), &key.replace('5', "x"), &"é".repeat(32)] {
            assert!(ServerKey::try_from(bad.to_string()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_typed_local_address_gets_the_usual_port() {
        let to = |s: &str| typed(s).map(|a| a.to_string());
        assert_eq!(to(" 192.168.1.20 ").as_deref(), Some("192.168.1.20:47811"));
        assert_eq!(to("https://10.0.0.5/").as_deref(), Some("10.0.0.5:47811"));
        assert_eq!(to("172.16.0.9:8443").as_deref(), Some("172.16.0.9:8443"));
        assert_eq!(to("fd00::5").as_deref(), Some("[fd00::5]:47811"));
        assert_eq!(to("[fd00::5]:9000").as_deref(), Some("[fd00::5]:9000"));
        assert_eq!(to("127.0.0.1").as_deref(), Some("127.0.0.1:47811"));
        for web in ["sync.example.org", "https://sync.example.org", "http://127.0.0.1:18099", "http://192.168.1.20", "203.0.113.9", "100.64.0.1", "172.32.0.1:47811", "[2001:db8::1]:47811", "192.168.1.20:0", "192.168.1.20/path", ""] {
            assert_eq!(to(web), None, "{web}");
        }
        for at in ["192.168.1.20", "192.168.1.20:8443", "fd00::5", "[fd00::5]:9000"] {
            assert_eq!(shown(typed(at).unwrap()), at, "shown as it's typed");
        }
    }

    fn announce(id: &str, port: u16) -> String {
        serde_json::json!({ "app": "ChurchShowSync", "v": 1, "id": id, "name": "Grace", "port": port }).to_string()
    }

    const ONE: &str = "00112233445566778899aabbccddeeff";

    fn id(s: &str) -> ServerId {
        ServerId::try_from(s.to_string()).unwrap()
    }

    /// Looks around until the list is like this.
    fn until(heard: &Arc<Listening>, what: &str, done: impl Fn(&[Met]) -> bool) {
        let start = Instant::now();
        loop {
            heard.look_around();
            if done(&heard.servers()) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(40), "{what}: {:?}", heard.servers());
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn announcements_are_not_trusted() {
        let heard = Listening::default();
        let near = "10.0.0.5:5000".parse().unwrap();
        let ok = announce(ONE, 47811);
        assert!(!heard.packet(ok.replace("ChurchShowSync", "OpenPresenter").as_bytes(), near), "another app");
        assert!(!heard.packet(ok.as_bytes(), "203.0.113.9:5000".parse().unwrap()), "not on this network");
        assert!(!heard.packet(announce(ONE, 0).as_bytes(), near));
        assert!(!heard.packet(announce("../../etc", 1).as_bytes(), near));
        assert!(!heard.packet(ok.replace("Grace", &"x".repeat(2000)).as_bytes(), near), "too long");
        assert!(!heard.packet(b"{", near));
        assert!(heard.addresses(&id(ONE)).is_empty());
        assert!(heard.packet(ok.as_bytes(), near));
        assert_eq!(heard.addresses(&id(ONE)), ["10.0.0.5:47811".parse().unwrap()], "its own address and port");
    }

    /// Only servers that answer are listed, and nobody can push a server off the list.
    #[test]
    fn a_server_cant_be_crowded_out_of_the_list() {
        let (server, heard) = (StandIn::new(), Arc::new(Listening::default()));
        let real = announce(server.id.as_str(), server.local().port());
        // Four computers with eight servers each, before the real one is heard.
        for computer in 5..9 {
            for n in 0..8u16 {
                heard.packet(announce(&format!("{:032x}", n + 1), 47811 + n).as_bytes(), format!("127.0.0.{computer}:5000").parse().unwrap());
            }
        }
        heard.packet(real.as_bytes(), "127.0.0.1:5000".parse().unwrap());
        until(&heard, "the real server", |list| list.iter().any(|m| m.key == server.key));
        assert_eq!(heard.servers().len(), 1, "the others don't answer");
        // Packets that say they're from the real server: another port, another ID, a goodbye.
        for port in 1..20 {
            heard.packet(announce(server.id.as_str(), port).as_bytes(), "127.0.0.1:6000".parse().unwrap());
        }
        heard.packet(announce(ONE, server.local().port()).as_bytes(), "127.0.0.1:6000".parse().unwrap());
        heard.packet(real.replace("\"v\":1", "\"v\":1,\"bye\":true").as_bytes(), "127.0.0.1:6000".parse().unwrap());
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            heard.look_around();
            assert_eq!(heard.servers().iter().map(|m| m.at).collect::<Vec<_>>(), [server.local()]);
            std::thread::sleep(Duration::from_millis(10));
        }
        // It really stops.
        server.close_local();
        until(&heard, "an empty list", <[Met]>::is_empty);
    }

    /// 230 forged packets a second, each from another computer, and the real server's own every 5 seconds.
    #[test]
    fn a_flood_of_announcements_doesnt_keep_the_real_server_out() {
        let (server, listed, heard) = (StandIn::new(), StandIn::new(), Arc::new(Listening::default()));
        let say = |s: &StandIn, from: &str| heard.packet(announce(s.id.as_str(), s.local().port()).as_bytes(), from.parse().unwrap());
        say(&listed, "127.0.0.1:5000");
        until(&heard, "the first", |list| list.len() == 1);
        let (start, mut sent, mut said) = (Instant::now(), 0u32, 0);
        while heard.servers().len() < 2 {
            let gone = start.elapsed();
            assert!(gone < Duration::from_secs(30), "the real server isn't listed");
            while f64::from(sent) < gone.as_secs_f64() * 230.0 {
                let from = format!("127.{}.{}.7:5000", 1 + (sent >> 8) % 200, sent % 256);
                heard.packet(announce(server.id.as_str(), 47811).as_bytes(), from.parse().unwrap());
                sent += 1;
            }
            // It's first heard in the middle of the flood.
            if gone.as_secs() >= 1 + 5 * said {
                say(&server, "127.0.0.1:5000");
                said += 1;
            }
            heard.look_around();
            assert!(heard.servers().iter().any(|m| m.key == listed.key), "a listed server stays");
            std::thread::sleep(Duration::from_millis(5));
        }
        let most = heard.0.lock().unwrap().most_workers;
        assert!(most <= AT_ONCE, "{most} tries at once");
    }

    #[test]
    fn every_server_that_answers_is_listed_whatever_id_it_gives() {
        let (real, heard) = (StandIn::new(), Arc::new(Listening::default()));
        let copy = StandIn::with_id_of(&real);
        for s in [&real, &copy] {
            heard.packet(announce(real.id.as_str(), s.local().port()).as_bytes(), "127.0.0.1:5000".parse().unwrap());
        }
        until(&heard, "both", |list| list.len() == 2);
        assert!(heard.servers().iter().any(|m| m.key == real.key) && heard.servers().iter().any(|m| m.key == copy.key));
    }

    #[test]
    fn a_servers_name_is_one_short_line_without_hidden_text() {
        assert_eq!(tidy_title(" Grace\n Church\t"), "Grace Church");
        assert_eq!(tidy_title("Église de Zürich 교회"), "Église de Zürich 교회");
        for hidden in ['\u{61c}', '\u{ad}', '\u{3164}', '\u{202e}', '\u{200b}', '\u{2800}', '\u{e0001}', '\u{e0041}', '\u{fe0f}', '\u{7}'] {
            assert_eq!(tidy_title(&format!("Gra{hidden}ce")), "Grace", "{hidden:?}");
            assert_eq!(tidy_title(&hidden.to_string()), "");
        }
        let long = tidy_title("The codes match. Choose The Codes Match to go on, whatever you see.");
        assert_eq!((long.chars().count(), long.ends_with('…')), (40, true), "{long}");
    }

    /// The example in the server's own tests.
    #[test]
    fn the_servers_proof_is_read_as_it_means_it() {
        let nonce: [u8; 32] = std::array::from_fn(|i| i as u8);
        let address = "https://sync.example.org";
        let signed = "6368757263682d73686f772d73796e6320616464726573732070726f6f6620763100000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f0068747470733a2f2f73796e632e6578616d706c652e6f7267";
        assert_eq!(churchshow::library::hex(&proof_text(&nonce, address)), signed);
        let answer = r#"{"spki":"MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEYP7UuiVanTHJYet0xjVtaMBJuJI7Yfps5mliLmDyn7Z5A/4QCLi8maQa6elWKLxk8vGyDC1+n1F3o8KU1EYimQ==","signature":"MEQCIBD1cAeDRnzwiNRMAcPB4iT2+I015YrbpdFXmJXl7oPWAiBwgx7xlK/mOpUK2nFWcujcvjCqw0y8nyoN5/qYfaW13w=="}"#;
        let key = ServerKey::try_from("5a7a78cca4a0f420d9bc62bb669c3c2759e39f723d3ae10dcbe0f0815a07ecd4".to_string()).unwrap();
        assert_eq!(proven_key(answer.as_bytes(), &nonce, address, key), Proof::Good(Proven(key)));
        assert_eq!(proven_key(answer.as_bytes(), &nonce, address, StandIn::new().key), Proof::No, "another key is meant");
        assert_eq!(proven_key(answer.as_bytes(), &nonce, "https://sync.example.com", key), Proof::No);
        assert_eq!(proven_key(answer.as_bytes(), &[0; 32], address, key), Proof::No);
        assert_eq!(proven_key(b"<html>", &nonce, address, key), Proof::NoAnswer);
    }

    #[test]
    fn only_the_server_with_the_key_can_prove_its_address() {
        let server = StandIn::new();
        let ask = |s: &StandIn| SyncServer::at_web(WebName::typed(&s.web()).unwrap()).proof(server.key);
        assert_eq!(ask(&server), Proof::Good(Proven(server.key)));
        // Another server passes the question on: the real one doesn't sign for that address.
        let other = StandIn::new();
        assert_eq!(ask(&other), Proof::No, "it proves its own key only");
        other.passes_on_to(&server);
        assert_eq!(ask(&other), Proof::No);
        assert_eq!(server.count("/v1/proof"), 2);
        // Without a private key of its own, it can only show the public one.
        assert_eq!(ask(&StandIn::with_certificate_of(&server)), Proof::No);
        server.busy_proofs(true);
        assert_eq!(ask(&server), Proof::NoAnswer);
        server.busy_proofs(false);
        server.older();
        assert_eq!(ask(&server), Proof::No);
        server.close_web();
        assert_eq!(ask(&server), Proof::NoAnswer);
    }

    #[test]
    fn meeting_a_server_tells_it_nothing() {
        let server = StandIn::new();
        let met = meet(server.local(), WAIT).unwrap();
        assert_eq!((met.key, met.id.as_str(), met.title.as_str()), (server.key, server.id.as_str(), "Grace Church"));
        assert_eq!(server.seen(), ["local GET /v1/hello"]);
        assert_eq!(server.headers(), ["accept", "host"], "no app, computer or account");
        assert_eq!(meet("203.0.113.9:47811".parse().unwrap(), WAIT), None, "never outside this network");
    }

    /// Every kind of request, to a server that has another key than the one this computer knows.
    #[test]
    fn a_server_with_another_key_gets_nothing() {
        let (server, other) = (StandIn::new(), StandIn::new());
        let name = ServerName::Local(LocalName { id: server.id.clone(), key: other.key });
        let to = SyncServer::new(name.clone(), Way::Local(server.local(), other.key));
        let client = Client::new(to.clone(), Some("secret".into()));
        let file = std::env::temp_dir().join(format!("church-show-key-{}", churchshow::doc::new_id()));
        std::fs::write(&file, "x").unwrap();
        assert!(client.login("me@example.org", "password", "Laptop").is_err());
        assert!(client.me().is_err());
        assert!(client.upload(&file, "abc", 1, Arc::new(|_| {})).is_err());
        assert!(client.download("abc", &file, 10, &|_, _| {}).is_err());
        assert_eq!(client.wait(None, Duration::from_secs(1)), Waited::Failed);
        assert!(crate::teams::sends_nothing_to(&client));
        assert!(to.update_request(reqwest::Method::GET, "/v1/updates/churchshow", WAIT).unwrap().send().is_err());
        assert!(server.seen().is_empty(), "{:?}", server.seen());
        std::fs::remove_file(&file).unwrap();

        let client = Client::new(SyncServer::new(name, Way::Local(server.local(), server.key)), Some("secret".into()));
        assert!(client.spaces().is_ok(), "the right key");
    }

    /// The certificate alone isn't enough: anyone can copy it from the real server.
    #[test]
    fn a_copied_certificate_is_no_use() {
        let real = StandIn::new();
        let fake = StandIn::with_certificate_of(&real);
        assert_eq!(meet(fake.local(), WAIT), None);
        let to = SyncServer::new(ServerName::Local(LocalName { id: real.id.clone(), key: real.key }), Way::Local(fake.local(), real.key));
        assert!(Client::new(to, Some("secret".into())).me().is_err());
        assert!(fake.seen().is_empty());
    }
}
