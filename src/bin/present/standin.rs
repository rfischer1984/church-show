//! For tests: a small sync server on this computer, reached at a Web Address (plain HTTP on
//! 127.0.0.1) and over a Local Connection with a key of its own. It keeps what it's sent, like the
//! real one, and notes every request.

use crate::localserver::{ServerId, ServerKey};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Called with each request ("local GET /v1/me") before it's answered.
type Hook = Box<dyn Fn(&str) + Send + Sync>;

#[derive(Default)]
struct Kept {
    seen: Vec<String>,
    /// The names of each request's headers.
    headers: Vec<Vec<String>>,
    /// Synced items: (item, seq).
    records: BTreeMap<String, (Value, i64)>,
    blobs: HashMap<String, Vec<u8>>,
    /// What GET /v1/server answers (None: an older server, which has no such route).
    about: Option<Value>,
    /// Passes questions for a proof on to the server at this Web Address.
    passes_on: Option<String>,
    /// Too busy to prove anything.
    busy: bool,
    /// The computer's sign-in has ended.
    ended: bool,
}

struct Inner {
    id: ServerId,
    /// The sign-in it gives out and takes. A copy made from a backup takes the same one.
    token: String,
    /// Its key: PKCS#8 and SubjectPublicKeyInfo.
    signs: (Vec<u8>, Vec<u8>),
    kept: Mutex<Kept>,
    hook: Mutex<Option<Hook>>,
    /// Lets the held requests go.
    release: AtomicBool,
}

struct Door {
    at: SocketAddr,
    open: Arc<AtomicBool>,
}

pub struct StandIn {
    pub id: ServerId,
    pub key: ServerKey,
    identity: Identity,
    inner: Arc<Inner>,
    web: Mutex<Door>,
    local: Mutex<Door>,
}

/// One DER value.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut out = vec![tag];
    match body.len() {
        n if n < 128 => out.push(n as u8),
        n if n < 256 => out.extend([0x81, n as u8]),
        n => out.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend(body);
    out
}

/// A key pair, and a self-signed certificate without names, like the server's.
#[derive(Clone)]
struct Identity {
    certificate: Vec<u8>,
    pkcs8: Vec<u8>,
    spki: Vec<u8>,
    key: ServerKey,
}

fn identity() -> Identity {
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING as ALG};
    let random = ring::rand::SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ALG, &random).unwrap().as_ref().to_vec();
    let pair = EcdsaKeyPair::from_pkcs8(&ALG, &pkcs8, &random).unwrap();
    let ec_p256 = der(0x30, &[&[0x06, 7, 0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1], &[0x06, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 3, 1, 7]]);
    let spki = der(0x30, &[&ec_p256, &der(0x03, &[&[0], pair.public_key().as_ref()])]);
    let signed_with = der(0x30, &[&[0x06, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2]]);
    let nobody = der(0x30, &[]);
    let dates = der(0x30, &[&der(0x18, &[b"20000101000000Z"]), &der(0x18, &[b"99991231235959Z"])]);
    let body = der(0x30, &[&der(0xa0, &[&der(0x02, &[&[2]])]), &der(0x02, &[&[1]]), &signed_with, &nobody, &dates, &nobody, &spki]);
    let signature = pair.sign(&random, &body).unwrap();
    let certificate = der(0x30, &[&body, &signed_with, &der(0x03, &[&[0], signature.as_ref()])]);
    let key: String = Sha256::digest(&spki).iter().map(|b| format!("{b:02x}")).collect();
    Identity { certificate, pkcs8, spki, key: ServerKey::try_from(key).unwrap() }
}

/// Holds this certificate and signs with this key, whether they belong together or not.
#[derive(Debug)]
struct Holds(Arc<rustls::sign::CertifiedKey>);

impl rustls::server::ResolvesServerCert for Holds {
    fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(self.0.clone())
    }
}

impl StandIn {
    pub fn new() -> StandIn {
        let id = churchshow::edit::new_uuid().replace('-', "");
        StandIn::with(ServerId::try_from(id).unwrap(), identity(), None)
    }

    /// The same server set up again from a backup on another computer: the same ID, another key.
    pub fn rebuilt(&self) -> StandIn {
        StandIn::with(self.id.clone(), identity(), Some(self.inner.token.clone()))
    }

    /// Another server altogether, that says it has this one's ID.
    pub fn with_id_of(real: &StandIn) -> StandIn {
        StandIn::with(real.id.clone(), identity(), None)
    }

    /// A server with this one's ID and key, and accounts of its own.
    pub fn with_key_of(real: &StandIn) -> StandIn {
        StandIn::with(real.id.clone(), real.identity.clone(), None)
    }

    /// An impostor that copied this server's ID and certificate, but doesn't have its private key.
    pub fn with_certificate_of(real: &StandIn) -> StandIn {
        StandIn::with(real.id.clone(), Identity { pkcs8: identity().pkcs8, ..real.identity.clone() }, None)
    }

    fn with(id: ServerId, identity: Identity, token: Option<String>) -> StandIn {
        let token = token.unwrap_or_else(|| format!("token-{}", churchshow::edit::new_uuid()));
        let inner = Arc::new(Inner { id: id.clone(), token, signs: (identity.pkcs8.clone(), identity.spki.clone()), kept: Mutex::default(), hook: Mutex::default(), release: AtomicBool::new(false) });
        let nowhere = || Mutex::new(Door { at: "127.0.0.1:0".parse().unwrap(), open: Default::default() });
        let s = StandIn { id, key: identity.key, identity, inner, web: nowhere(), local: nowhere() };
        s.open_web();
        s.open_local();
        s.about(|_| {});
        s
    }

    fn open(&self, door: &Mutex<Door>, tls: Option<Arc<rustls::ServerConfig>>) {
        let mut door = door.lock().unwrap();
        let listener = (0..100).find_map(|_| TcpListener::bind(door.at).map_err(|_| std::thread::sleep(Duration::from_millis(20))).ok()).expect("the port");
        listener.set_nonblocking(true).unwrap();
        let open = Arc::new(AtomicBool::new(true));
        *door = Door { at: listener.local_addr().unwrap(), open: open.clone() };
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            while open.load(Ordering::SeqCst) {
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                };
                let (inner, tls) = (inner.clone(), tls.clone());
                std::thread::spawn(move || {
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
                    match tls {
                        None => inner.answer("web", stream),
                        Some(tls) => inner.answer("local", rustls::StreamOwned::new(rustls::ServerConnection::new(tls).unwrap(), stream)),
                    }
                });
            }
        });
    }

    fn close(door: &Mutex<Door>) {
        let at = {
            let door = door.lock().unwrap();
            door.open.store(false, Ordering::SeqCst);
            door.at
        };
        while std::net::TcpStream::connect(at).is_ok() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn open_web(&self) {
        self.open(&self.web, None);
    }

    pub fn close_web(&self) {
        StandIn::close(&self.web);
    }

    pub fn open_local(&self) {
        let provider = Arc::new(crate::localserver::provider());
        let key = provider.key_provider.load_private_key(PrivateKeyDer::Pkcs8(self.identity.pkcs8.clone().into())).unwrap();
        let certified = rustls::sign::CertifiedKey::new(vec![CertificateDer::from(self.identity.certificate.clone())], key);
        let tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Holds(Arc::new(certified))));
        self.open(&self.local, Some(Arc::new(tls)));
    }

    pub fn close_local(&self) {
        StandIn::close(&self.local);
    }

    /// Takes a Local Connection's address over from another server, which must be closed.
    pub fn move_local_to(&self, at: SocketAddr) {
        self.close_local();
        self.local.lock().unwrap().at = at;
        self.open_local();
    }

    /// Takes the Web Address of another server over, which must be closed.
    pub fn move_web_to(&self, other: &StandIn) {
        self.close_web();
        self.web.lock().unwrap().at = other.web.lock().unwrap().at;
        self.open_web();
    }

    pub fn web(&self) -> String {
        format!("http://{}", self.web.lock().unwrap().at)
    }

    pub fn local(&self) -> SocketAddr {
        self.local.lock().unwrap().at
    }

    /// Changes what GET /v1/server answers.
    pub fn about(&self, change: impl FnOnce(&mut Value)) {
        let mut about = json!({
            "server_id": self.id, "name": "Grace Church", "server_code": self.key.code(), "key": self.key,
            "local_addresses": [self.local().to_string()], "web_address": self.web(),
        });
        change(&mut about);
        self.inner.kept.lock().unwrap().about = Some(about);
    }

    /// Passes questions for a proof on to another server, to get one for its own address.
    pub fn passes_on_to(&self, other: &StandIn) {
        self.inner.kept.lock().unwrap().passes_on = Some(other.web());
    }

    /// Ends the computer's sign-in, as an admin or another computer can.
    pub fn end_sign_in(&self) {
        self.inner.kept.lock().unwrap().ended = true;
    }

    pub fn busy_proofs(&self, busy: bool) {
        self.inner.kept.lock().unwrap().busy = busy;
    }

    /// A server from before Local Connections.
    pub fn older(&self) {
        self.inner.kept.lock().unwrap().about = None;
    }

    pub fn on_request(&self, hook: impl Fn(&str) + Send + Sync + 'static) {
        *self.inner.hook.lock().unwrap() = Some(Box::new(hook));
    }

    /// Every request so far, like "local GET /v1/hello".
    pub fn seen(&self) -> Vec<String> {
        self.inner.kept.lock().unwrap().seen.clone()
    }

    pub fn count(&self, what: &str) -> usize {
        self.seen().iter().filter(|s| s.contains(what)).count()
    }

    /// The requests with this header.
    pub fn seen_with(&self, header: &str) -> Vec<String> {
        let kept = self.inner.kept.lock().unwrap();
        kept.seen.iter().zip(&kept.headers).filter(|(_, h)| h.iter().any(|h| h == header)).map(|(s, _)| s.clone()).collect()
    }

    /// The names of the last request's headers, sorted.
    pub fn headers(&self) -> Vec<String> {
        self.inner.kept.lock().unwrap().headers.last().cloned().unwrap_or_default()
    }

    /// Puts an item on the server, as another computer would.
    pub fn put(&self, kind: &str, id: &str, name: &str, body: Value, files: &[(&str, &[u8])]) {
        let mut kept = self.inner.kept.lock().unwrap();
        for (sha, bytes) in files {
            kept.blobs.insert(sha.to_string(), bytes.to_vec());
        }
        let op = json!({ "op_id": "x", "id": id, "kind": kind, "name": name, "body": body, "base_rev": 0 });
        kept.push(&op);
    }

    /// The names of the items on the server, by kind.
    pub fn items(&self, kind: &str) -> Vec<String> {
        let kept = self.inner.kept.lock().unwrap();
        kept.records.values().filter(|(r, _)| r["kind"] == kind && r["deleted"] == false).map(|(r, _)| r["name"].as_str().unwrap_or_default().to_string()).collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.inner.release.store(true, Ordering::SeqCst);
        self.web.lock().unwrap().open.store(false, Ordering::SeqCst);
        self.local.lock().unwrap().open.store(false, Ordering::SeqCst);
    }
}

impl Kept {
    fn push(&mut self, op: &Value) -> Value {
        let id = op["id"].as_str().unwrap().to_string();
        let rev = self.records.get(&id).map_or(0, |(r, _)| r["rev"].as_i64().unwrap());
        if op["base_rev"].as_i64().unwrap_or(0) != rev {
            return json!({ "op_id": op["op_id"], "status": "conflict", "current": self.records.get(&id).map(|r| &r.0) });
        }
        let missing: Vec<&Value> = op["refs"].as_array().into_iter().flatten().filter(|sha| !self.blobs.contains_key(sha.as_str().unwrap())).collect();
        if !missing.is_empty() {
            return json!({ "op_id": op["op_id"], "status": "missing_blobs", "hashes": missing });
        }
        let seq = self.records.values().map(|r| r.1).max().unwrap_or(0) + 1;
        let record = json!({
            "id": id, "space": "mine", "kind": op["kind"], "rev": rev + 1, "seq": seq, "deleted": op["deleted"] == true,
            "name": op["name"].as_str().unwrap_or_default(), "body": op["body"], "blob": null, "modified_device": "other",
        });
        self.records.insert(id, (record, seq));
        json!({ "op_id": op["op_id"], "status": "ok", "rev": rev + 1, "seq": seq })
    }
}

impl Inner {
    fn answer(&self, door: &str, stream: impl Read + Write) {
        let mut stream = BufReader::new(stream);
        let mut line = String::new();
        if stream.read_line(&mut line).is_err() || line.is_empty() {
            return;
        }
        let mut words = line.split(' ');
        let (method, url) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).is_err() || line.trim().is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            headers.insert(name.to_ascii_lowercase(), value.trim().to_string());
        }
        let what = format!("{door} {method} {url}");
        {
            let mut kept = self.kept.lock().unwrap();
            kept.seen.push(what.clone());
            kept.headers.push(headers.keys().cloned().collect());
        }
        if let Some(hook) = self.hook.lock().unwrap().as_ref() {
            hook(&what);
        }
        let mut sent = vec![0; headers.get("content-length").map_or(0, |n| n.parse().unwrap())];
        if stream.read_exact(&mut sent).is_err() {
            return;
        }
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        let (code, body) = self.route(door, &method, path, query, &headers, sent);
        let head = format!("HTTP/1.1 {code} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
        let out = stream.get_mut();
        let _ = out.write_all(head.as_bytes());
        if method != "HEAD" {
            let _ = out.write_all(&body);
        }
        let _ = out.flush();
    }

    /// Signs for the Web Address it says it has, and for no other.
    fn prove(&self, query: &str) -> Option<Value> {
        use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
        use base64::Engine as _;
        let passes_on = self.kept.lock().unwrap().passes_on.clone();
        if let Some(other) = passes_on {
            return reqwest::blocking::get(format!("{other}/v1/proof?{query}")).ok()?.json().ok().filter(|v: &Value| v["spki"].is_string());
        }
        let asked = reqwest::Url::parse(&format!("http://x/?{query}")).unwrap();
        let get = |name: &str| asked.query_pairs().find(|(n, _)| n == name).map(|(_, v)| v.into_owned());
        let (nonce, address) = (URL_SAFE_NO_PAD.decode(get("nonce")?).ok()?, get("address")?);
        if self.kept.lock().unwrap().about.as_ref()?["web_address"] != address.as_str() || nonce.len() != 32 {
            return None;
        }
        let random = ring::rand::SystemRandom::new();
        let pair = ring::signature::EcdsaKeyPair::from_pkcs8(&ring::signature::ECDSA_P256_SHA256_ASN1_SIGNING, &self.signs.0, &random).unwrap();
        let text = [b"church-show-sync address proof v1\0".as_slice(), &nonce, b"\0", address.as_bytes()].concat();
        Some(json!({ "spki": STANDARD.encode(&self.signs.1), "signature": STANDARD.encode(pair.sign(&random, &text).unwrap()) }))
    }

    fn route(&self, door: &str, method: &str, path: &str, query: &str, headers: &BTreeMap<String, String>, sent: Vec<u8>) -> (u16, Vec<u8>) {
        let ok = |v: Value| (200, v.to_string().into_bytes());
        let no = |code| (code, br#"{"error":"no"}"#.to_vec());
        match (method, path) {
            ("GET", "/health") => return ok(json!({ "ok": true, "version": "0.26.0a" })),
            ("GET", "/v1/hello") if door == "local" => return ok(json!({ "server_id": self.id, "name": "Grace Church", "version": "0.26.0a" })),
            ("POST", "/v1/login") => return ok(json!({ "token": self.token })),
            ("GET", "/v1/proof") if self.kept.lock().unwrap().busy => return no(503),
            ("GET", "/v1/proof") => return self.prove(query).map_or(no(404), ok),
            _ => {}
        }
        // The token of another server is no use here.
        if self.kept.lock().unwrap().ended || headers.get("authorization").is_some_and(|t| t.starts_with("Bearer token-") && *t != format!("Bearer {}", self.token)) {
            return no(401);
        }
        if path == "/v1/wait" {
            let first = !query.contains("since=");
            for _ in 0..1000 {
                if first || self.release.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            return ok(json!({ "marker": "1", "library": first, "teams": false, "releases": false }));
        }
        let mut kept = self.kept.lock().unwrap();
        if let Some(sha) = path.strip_prefix("/v1/blobs/") {
            return match method {
                "PUT" => {
                    kept.blobs.insert(sha.into(), sent);
                    (201, Vec::new())
                }
                _ => kept.blobs.get(sha).map_or(no(404), |b| (200, b.clone())),
            };
        }
        match (method, path) {
            ("GET", "/v1/server") => kept.about.clone().map_or(no(404), ok),
            ("GET", "/v1/me") => ok(json!({ "user": { "id": "u", "email": "me@example.org", "name": "Me", "admin": false, "disabled": false }, "device_id": "d", "devices": [], "storage": { "used": 0, "limit": null } })),
            ("GET", "/v1/spaces") => ok(json!({ "epoch": "e1", "spaces": [{ "id": "mine", "name": "Mine", "kind": "personal", "role": "owner" }] })),
            ("GET", "/v1/changes") => {
                let since: i64 = query.split('&').find_map(|p| p.strip_prefix("since=")).unwrap().parse().unwrap();
                let mut news: Vec<&(Value, i64)> = kept.records.values().filter(|r| r.1 > since).collect();
                news.sort_by_key(|r| r.1);
                // One at a time, so a sync takes many requests.
                let upto = news.first().map_or(since, |r| r.1);
                ok(json!({ "epoch": "e1", "changes": news.iter().take(1).map(|r| &r.0).collect::<Vec<_>>(), "upto": upto, "more": news.len() > 1 }))
            }
            ("POST", "/v1/push") => {
                let sent: Value = serde_json::from_slice(&sent).unwrap();
                let results: Vec<Value> = sent["ops"].as_array().unwrap().iter().map(|op| kept.push(op)).collect();
                ok(json!({ "results": results }))
            }
            _ => no(404),
        }
    }
}
