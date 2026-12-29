//! Sync servers on the church's own network: hearing their announcements, reading their key, and
//! the Server Code people compare.
//!
//! A server there has no certificate a computer could check by itself. It proves who it is with its
//! own key: `meet` reads it, a person compares the code made from it once, and after that every
//! connection must have that key (`pinned`). Nothing private is sent before the comparison.

use reqwest::blocking::ClientBuilder;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName as TlsName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The usual port for Local Connections.
pub const PORT: u16 = 47811;

/// A server announces itself every 5 seconds. One not heard for this long is gone.
const GONE_AFTER: Duration = Duration::from_secs(17);
/// Most servers listed at once, and most addresses kept for one server or heard from one computer.
const MAX_HEARD: usize = 32;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

/// A server's name as it can be shown: one line, without marks that hide or turn text around.
pub fn tidy_title(name: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let shown: String = name.chars().filter(|c| !hidden(*c)).take(100).collect();
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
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
    (builder.use_preconfigured_tls(tls).https_only(true).no_proxy().connect_timeout(Duration::from_secs(5)), check)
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
    let answer = builder.build().ok()?.get(format!("https://{at}/v1/hello")).send().ok().filter(|r| r.status().is_success())?;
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

/// A server on this network, from its announcement.
#[derive(Clone, Debug, PartialEq)]
pub struct Nearby {
    pub id: ServerId,
    pub title: String,
    pub addresses: Vec<SocketAddr>,
}

struct Heard {
    id: ServerId,
    title: String,
    at: SocketAddr,
    last: Instant,
}

/// The servers heard on this network. Announcements can come from anyone, so they only say where to
/// look: who a server really is, its key says.
#[derive(Default)]
pub struct Listening(Mutex<Vec<Heard>>);

impl Listening {
    /// Takes in a packet from the network. Returns whether it was a sync server's.
    pub fn packet(&self, bytes: &[u8], from: SocketAddr) -> bool {
        #[derive(Deserialize)]
        struct Announcement {
            app: String,
            id: ServerId,
            name: String,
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
        let mut heard = self.0.lock().unwrap();
        heard.retain(|h| h.last.elapsed() < GONE_AFTER && !(h.id == a.id && h.at.ip() == at.ip()));
        // One computer can't fill the list and keep the others out.
        let crowd = heard.iter().filter(|h| h.at.ip() == at.ip()).count() >= MAX_ADDRESSES;
        if !a.bye && !crowd && heard.len() < MAX_HEARD {
            heard.push(Heard { id: a.id, title: tidy_title(&a.name), at, last: Instant::now() });
        }
        true
    }

    /// The servers heard lately, by name. One heard from two addresses is listed once.
    pub fn servers(&self) -> Vec<Nearby> {
        let mut list: Vec<Nearby> = Vec::new();
        for h in self.0.lock().unwrap().iter().filter(|h| h.last.elapsed() < GONE_AFTER) {
            match list.iter_mut().find(|n| n.id == h.id) {
                Some(n) => n.addresses.push(h.at),
                None => list.push(Nearby { id: h.id.clone(), title: h.title.clone(), addresses: vec![h.at] }),
            }
        }
        for n in &mut list {
            n.addresses.sort();
        }
        list.sort_by(|a, b| (a.title.to_lowercase(), &a.id.0).cmp(&(b.title.to_lowercase(), &b.id.0)));
        list
    }

    /// Where this server was heard lately.
    pub fn addresses(&self, id: &ServerId) -> Vec<SocketAddr> {
        self.servers().into_iter().find(|n| n.id == *id).map(|n| n.addresses).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standin::StandIn;
    use crate::sync_client::{Client, Waited};
    use crate::syncserver::{ServerName, SyncServer, Way};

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

    fn announce(id: &str, name: &str, port: u16) -> String {
        serde_json::json!({ "app": "ChurchShowSync", "v": 1, "id": id, "name": name, "port": port }).to_string()
    }

    const ONE: &str = "00112233445566778899aabbccddeeff";
    const TWO: &str = "ffeeddccbbaa99887766554433221100";

    #[test]
    fn servers_on_the_network_are_listed_once_by_name() {
        let heard = Listening::default();
        assert!(heard.packet(announce(TWO, "Youth", 47811).as_bytes(), "10.0.0.6:5000".parse().unwrap()));
        assert!(heard.packet(announce(ONE, "Grace \u{202e}Church\n", 47811).as_bytes(), "10.0.0.5:5000".parse().unwrap()));
        assert!(heard.packet(announce(ONE, "Grace Church", 47811).as_bytes(), "192.168.1.5:5000".parse().unwrap()));
        let list = heard.servers();
        assert_eq!(list.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Grace Church", "Youth"]);
        assert_eq!(list[0].addresses, ["10.0.0.5:47811".parse().unwrap(), "192.168.1.5:47811".parse().unwrap()]);
        // A goodbye only counts for the address it came from.
        let bye = announce(ONE, "", 47811).replace("\"v\":1", "\"v\":1,\"bye\":true");
        assert!(heard.packet(bye.as_bytes(), "10.0.0.5:6000".parse().unwrap()));
        assert_eq!(heard.addresses(&ServerId::try_from(ONE.to_string()).unwrap()), ["192.168.1.5:47811".parse().unwrap()]);
    }

    #[test]
    fn announcements_are_not_trusted() {
        let heard = Listening::default();
        let near = "10.0.0.5:5000".parse().unwrap();
        let ok = announce(ONE, "Grace", 47811);
        assert!(!heard.packet(ok.replace("ChurchShowSync", "OpenPresenter").as_bytes(), near), "another app");
        assert!(!heard.packet(ok.as_bytes(), "203.0.113.9:5000".parse().unwrap()), "not on this network");
        assert!(!heard.packet(announce(ONE, "Grace", 0).as_bytes(), near));
        assert!(!heard.packet(announce("../../etc", "Grace", 1).as_bytes(), near));
        assert!(!heard.packet(announce(ONE, &"x".repeat(2000), 1).as_bytes(), near), "too long");
        assert!(!heard.packet(b"{", near));
        assert!(heard.servers().is_empty());
        for n in 0..200u32 {
            heard.packet(announce(&format!("{n:032x}"), &"x".repeat(500), 47811).as_bytes(), near);
        }
        assert!(heard.servers().len() <= MAX_ADDRESSES, "one computer can't fill the list");
        assert!(heard.servers().iter().all(|n| n.title.len() == 100));
        assert!(heard.packet(announce(TWO, "Youth", 47811).as_bytes(), "10.0.0.6:5000".parse().unwrap()));
        assert_eq!(heard.addresses(&ServerId::try_from(TWO.to_string()).unwrap()).len(), 1);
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
        let name = ServerName::local(&server.id);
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
        let to = SyncServer::new(ServerName::local(&real.id), Way::Local(fake.local(), real.key));
        assert!(Client::new(to, Some("secret".into())).me().is_err());
        assert!(fake.seen().is_empty());
    }
}
