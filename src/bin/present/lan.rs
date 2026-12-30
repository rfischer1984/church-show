//! Finding other Church Show computers on the local network.
//!
//! When sharing is on (Settings → Network), this computer announces itself with a
//! small UDP broadcast every few seconds and listens for others' announcements.
//! Nothing but the computer's name, an install id and the app version is sent.
//!
//! Sync servers announce themselves on the same port (`localserver`). Those are heard even when
//! sharing is off: listening sends nothing.
//!
//! Broadcasts don't cross into another network (a VLAN or subnet). Computers
//! there can be added by address (Settings → Network): the hello is sent straight
//! to them as well, asking for one back, so each shows up on the other's list.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 47810;
const EVERY: Duration = Duration::from_secs(3);
/// Treated as offline after this long without hearing from it.
const OFFLINE_AFTER: Duration = Duration::from_secs(12);
/// Most other computers listed at once.
const MAX_PEERS: usize = 64;

#[derive(Serialize, Deserialize)]
struct Hello {
    app: String,
    v: u32,
    id: String,
    name: String,
    version: String,
    /// Sent once when sharing is turned off or the app quits.
    #[serde(default)]
    bye: bool,
    /// Remote-control port, when this computer accepts the mobile app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote: Option<u16>,
    /// Sent straight to an address that was typed in: please say hello back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ask: bool,
}

struct Peer {
    name: String,
    version: String,
    addr: IpAddr,
    last: Instant,
    remote: Option<u16>,
}

pub struct Lan {
    pub id: String,
    pub name: Mutex<String>,
    enabled: AtomicBool,
    peers: Mutex<HashMap<String, Peer>>,
    /// Why discovery can't work (e.g. port in use), for the UI.
    problem: Mutex<Option<String>>,
    remote: Mutex<Option<u16>>,
    /// Computers added by address (IP or name, optionally ":port").
    manual: Mutex<Vec<String>>,
    /// The sync servers on this network.
    pub servers: Arc<crate::localserver::Listening>,
}

/// Where announcements arrive. Test copies (the `sandbox` build feature) can use another port on this computer
/// only, because the installed Church Show may be open.
fn listen_on() -> SocketAddr {
    let test = if cfg!(feature = "sandbox") { std::env::var("OPENPRESENTER_TEST_LAN_PORT").ok() } else { None };
    match test.and_then(|p| p.parse().ok()) {
        Some(port) => (Ipv4Addr::LOCALHOST, port).into(),
        None => (Ipv4Addr::UNSPECIFIED, PORT).into(),
    }
}

/// A stable id for this install (so a computer isn't listed twice after a restart).
fn install_id() -> String {
    let p = churchshow::platform::app_dir().join("install-id");
    if let Ok(s) = std::fs::read_to_string(&p) {
        let s = s.trim().to_string();
        if !s.is_empty() {
            return s;
        }
    }
    let id = churchshow::edit::new_uuid();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(&p, &id);
    id
}

/// The Mac's name as set in System Settings → General → Sharing.
pub fn computer_name() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "This computer".into())
}

impl Lan {
    pub fn start(enabled: bool, name: String) -> Arc<Lan> {
        let lan = Arc::new(Lan {
            id: install_id(),
            name: Mutex::new(name),
            enabled: AtomicBool::new(enabled),
            peers: Mutex::new(HashMap::new()),
            problem: Mutex::new(None),
            remote: Mutex::new(None),
            manual: Mutex::new(Vec::new()),
            servers: Default::default(),
        });
        match UdpSocket::bind(listen_on()) {
            Ok(sock) => {
                let _ = sock.set_broadcast(true);
                let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
                let recv = sock.try_clone().expect("clone udp socket");
                let l = lan.clone();
                std::thread::Builder::new().name("lan-listen".into()).spawn(move || l.listen(recv)).ok();
                let l = lan.clone();
                std::thread::Builder::new().name("lan-announce".into()).spawn(move || l.announce(sock)).ok();
            }
            Err(e) => {
                *lan.problem.lock().unwrap() = Some(format!(
                    "Other computers can't find this one: network port {PORT} is already in use ({e}). Another copy of Church Show is probably running; quit it, then reopen Church Show."
                ));
            }
        }
        lan
    }

    /// Advertise (Some(port)) or stop advertising the remote-control port.
    pub fn set_remote(&self, port: Option<u16>) {
        *self.remote.lock().unwrap() = port;
    }

    pub fn set_enabled(&self, on: bool, name: String) {
        *self.name.lock().unwrap() = name;
        let was = self.enabled.swap(on, Ordering::SeqCst);
        if was && !on {
            self.peers.lock().unwrap().clear();
            self.send_once(true);
        }
    }

    /// The computers added by address.
    pub fn set_manual(&self, addrs: Vec<String>) {
        *self.manual.lock().unwrap() = addrs;
    }

    /// An address typed in, as somewhere to send to (the usual port when none is given).
    fn resolve(addr: &str) -> Option<SocketAddr> {
        use std::net::ToSocketAddrs;
        let a = addr.trim();
        if a.is_empty() {
            return None;
        }
        let with_port = if a.parse::<SocketAddr>().is_ok() || (a.contains(':') && !a.contains("::") && a.matches(':').count() == 1) { a.to_string() } else if a.contains(':') { format!("[{a}]:{PORT}") } else { format!("{a}:{PORT}") };
        with_port.to_socket_addrs().ok()?.next()
    }

    fn hello(&self, bye: bool) -> Vec<u8> {
        self.hello_as(bye, false)
    }

    fn hello_as(&self, bye: bool, ask: bool) -> Vec<u8> {
        serde_json::to_vec(&Hello {
            // The network ID predates the rename to Church Show; kept so older copies still match.
            app: "OpenPresenter".into(),
            v: 1,
            id: self.id.clone(),
            name: self.name.lock().unwrap().clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            bye,
            remote: *self.remote.lock().unwrap(),
            ask,
        })
        .unwrap_or_default()
    }

    fn send_once(&self, bye: bool) {
        if let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
            let _ = s.set_broadcast(true);
            let _ = s.send_to(&self.hello(bye), (Ipv4Addr::BROADCAST, PORT));
        }
    }

    /// Say goodbye (called on quit).
    pub fn stop(&self) {
        if self.enabled.load(Ordering::SeqCst) {
            self.send_once(true);
        }
    }

    fn announce(&self, sock: UdpSocket) {
        loop {
            if self.enabled.load(Ordering::SeqCst) {
                let _ = sock.send_to(&self.hello(false), (Ipv4Addr::BROADCAST, PORT));
                // Computers added by address (another VLAN or subnet): straight to them.
                let manual = self.manual.lock().unwrap().clone();
                for a in manual {
                    if let Some(to) = Self::resolve(&a) {
                        let _ = sock.send_to(&self.hello_as(false, true), to);
                    }
                }
            }
            std::thread::sleep(EVERY);
        }
    }

    fn listen(&self, sock: UdpSocket) {
        let mut buf = [0u8; 2048];
        loop {
            let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
            if self.servers.packet(&buf[..n], from) || !self.enabled.load(Ordering::SeqCst) {
                continue;
            }
            let Ok(h) = serde_json::from_slice::<Hello>(&buf[..n]) else { continue };
            if h.app != "OpenPresenter" || h.id == self.id || h.name.len() > 200 {
                continue;
            }
            // Asked straight (from another network): say hello straight back.
            if h.ask && !h.bye {
                let _ = sock.send_to(&self.hello(false), from);
            }
            let mut peers = self.peers.lock().unwrap();
            // Forget computers that went quiet, and never keep more than a busy church's worth.
            peers.retain(|_, p| p.last.elapsed() < OFFLINE_AFTER * 4);
            if Self::taken(&peers, &h.id, from.ip()) {
                continue;
            }
            if h.bye {
                peers.remove(&h.id);
            } else if peers.len() >= MAX_PEERS && !peers.contains_key(&h.id) {
                continue;
            } else {
                peers.insert(h.id, Peer { name: h.name, version: h.version, addr: from.ip(), last: Instant::now(), remote: h.remote });
            }
        }
    }

    /// A computer keeps the address it was first heard from until it goes quiet. Another computer that claims its
    /// id can't take its place in the list, or say goodbye for it.
    fn taken(peers: &HashMap<String, Peer>, id: &str, from: IpAddr) -> bool {
        peers.get(id).is_some_and(|p| p.addr != from && p.last.elapsed() < OFFLINE_AFTER)
    }

    /// Where to reach a peer's remote service.
    pub fn peer_remote(&self, id: &str) -> Option<(IpAddr, u16)> {
        let peers = self.peers.lock().unwrap();
        let p = peers.get(id).filter(|p| p.last.elapsed() < OFFLINE_AFTER)?;
        Some((p.addr, p.remote?))
    }

    /// For the workspace: this computer, sharing state, and who's online.
    pub fn status(&self) -> serde_json::Value {
        self.status_with(true)
    }


    fn status_with(&self, manual: bool) -> serde_json::Value {
        let enabled = self.enabled.load(Ordering::SeqCst);
        let mut peers: Vec<_> = self
            .peers
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p)| p.last.elapsed() < OFFLINE_AFTER)
            .map(|(id, p)| {
                serde_json::json!({
                    "id": id, "name": p.name, "address": p.addr.to_string(), "version": p.version, "remote": p.remote,
                    "seen": p.last.elapsed().as_secs(),
                })
            })
            .collect();
        peers.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        // Addresses typed in, and whether a computer there has answered.
        let manual: Vec<_> = if !manual { Vec::new() } else { self
            .manual
            .lock()
            .unwrap()
            .iter()
            .map(|a| {
                let ip = Self::resolve(a).map(|s| s.ip());
                let found = ip.is_some_and(|ip| peers.iter().any(|p| p["address"].as_str() == Some(ip.to_string().as_str())));
                serde_json::json!({ "address": a, "found": found, "resolved": ip.is_some() })
            })
            .collect() };
        serde_json::json!({
            "manual": manual,
            "enabled": enabled,
            "name": *self.name.lock().unwrap(),
            "problem": *self.problem.lock().unwrap(),
            "peers": peers,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_computer_cannot_take_over_one_that_is_online() {
        let (real, fake) = (IpAddr::from([10, 0, 0, 5]), IpAddr::from([10, 0, 0, 66]));
        let heard = |ago: Duration| Peer { name: "Booth".into(), version: "1".into(), addr: real, last: Instant::now().checked_sub(ago).unwrap(), remote: Some(1025) };
        let mut peers = HashMap::from([("booth".to_string(), heard(Duration::ZERO))]);
        assert!(Lan::taken(&peers, "booth", fake));
        assert!(!Lan::taken(&peers, "booth", real));
        assert!(!Lan::taken(&peers, "lobby", fake), "a computer not heard before");
        // Its address changed (a new Wi-Fi lease): found again once the old one has gone quiet.
        peers.insert("booth".into(), heard(OFFLINE_AFTER));
        assert!(!Lan::taken(&peers, "booth", fake));
    }
}
