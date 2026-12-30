//! How this computer reaches the server it uses. `known` says which servers it has, and why it trusts each.
//!
//! A server can have a Web Address and addresses on the local network. The local one is used while the
//! server's key answers there, the Web Address otherwise. `keep_up` looks at the start, when the network
//! changes, when a request can't connect, and every 5 minutes.
//!
//! One of the two is what the entry stands for, its root (`ServerName::is_root`). The email and the password
//! go only there, and only the root says what the other one is. The other one is an extra: it's used while
//! this computer is signed in, after it proved the key and took the sign-in.

use crate::known::{Known, Places};
use crate::localserver::{self, Listening, Met, ServerId, ServerKey};
use crate::sync_client::{About, Client};
use crate::syncserver::{tidy, web_address, Asked, Found, LocalName, Now, Route, ServerName, SyncServer, Wake, Way};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a server on the local network has to answer.
const ANSWER: Duration = Duration::from_secs(2);
/// How often it looks and learns when nothing happens.
const EVERY: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 5 * 60 * 1000 });
/// How often this computer's network is looked at.
pub const TICK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// Between two looks that requests ask for: this, then twice as long each time, up to `SLOWEST`.
const SOON: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
const SLOWEST: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
/// A new network can take a moment to work, and a busy server can hang up on a look, so there's a second look
/// this long after the first.
const SETTLED: Duration = Duration::from_secs(10);
/// Before asking a server from before Local Connections again.
const TOO_OLD: Duration = Duration::from_secs(60 * 60);

/// How the server in use is reached.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Via {
    /// Not at all, for now.
    #[default]
    Nothing,
    Network,
    Internet,
}

/// The server in use, as Settings shows it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shown {
    /// The server's own name, or its address if it has none.
    pub title: String,
    pub address: String,
    pub via: Via,
    /// The server on the local network has another key than the one a person confirmed.
    pub changed: bool,
}

pub struct Connection {
    pub nearby: Arc<Listening>,
    /// Church Show is presenting. The first connection on the local network can make a Mac ask for
    /// permission, so that waits.
    presenting: Arc<AtomicBool>,
    known: Known,
    current: Mutex<Option<SyncServer>>,
    pub wake: Arc<Wake>,
}

/// What `keep_up` remembers between two rounds.
#[derive(Default)]
pub struct Round {
    route: Option<Arc<Route>>,
    looked: Option<Instant>,
    asked: bool,
    gap: Duration,
    again: Option<Instant>,
    networks: Vec<IpAddr>,
    /// The local network wasn't looked at, because Church Show was presenting.
    held: bool,
    learned: Option<Learned>,
}

/// When the server was last asked about itself, by which sign-in, and how long that lasts.
struct Learned {
    by: Client,
    /// The way to it changed, or it was silent.
    seen: (u64, bool),
    at: Instant,
    wait: Duration,
}

/// This computer's addresses: when they change, it's on another network.
fn networks() -> Vec<IpAddr> {
    let mut all: Vec<IpAddr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter(|i| i.is_oper_up() && !i.is_loopback()).map(|i| i.ip()).collect();
    all.sort();
    all
}

impl Shown {
    /// The server can't be used: only one with another key is there.
    pub fn stopped(&self) -> bool {
        self.changed && self.via == Via::Nothing
    }
}

/// The local side of a server: its key, the ID it's heard with, and where it may be.
struct Local {
    key: ServerKey,
    id: ServerId,
    places: Places,
}

/// What looking for a key on the local network gave.
#[derive(Default)]
struct Looked {
    found: Option<Way>,
    /// The server's ID was there with another key.
    changed: bool,
    /// Where another key answered.
    wrong: Vec<SocketAddr>,
}

impl Connection {
    pub fn new(file: PathBuf, nearby: Arc<Listening>, presenting: Arc<AtomicBool>) -> Connection {
        Connection { nearby, presenting, known: Known::read(file), current: Mutex::default(), wake: Arc::default() }
    }

    /// Uses this server from now on (None: no server).
    pub fn use_server(&self, name: Option<&ServerName>) {
        let mut current = self.current.lock().unwrap();
        // Clients that are out keep its route, so the same server keeps the same one.
        if current.as_ref().map(SyncServer::name) != name {
            *current = name.map(|name| {
                let local = self.local(name);
                let way = match name {
                    ServerName::Web(web) => Some(Way::Web(web.address().into())),
                    ServerName::Local(_) => local.as_ref().and_then(|l| Some(Way::Local(*l.places.list().first()?, l.key))),
                };
                SyncServer::in_use(name.clone(), way, local.is_some(), self.wake.clone())
            });
        }
        self.wake.ask(Asked::Now);
    }

    /// The server in use.
    pub fn server(&self) -> Option<SyncServer> {
        self.current.lock().unwrap().clone()
    }

    /// The server in use, if this is the Web Address a person typed for it.
    pub fn at(&self, address: &str) -> Option<SyncServer> {
        self.server().filter(|s| matches!(s.name(), ServerName::Web(web) if tidy(web.address()) == tidy(address)))
    }

    pub fn shown(&self, name: &ServerName) -> Shown {
        let now = self.server().filter(|s| s.name() == name).map(|s| s.route().now()).unwrap_or_default();
        let (title, last) = match name {
            ServerName::Web(web) => (self.known.web(web).map(|e| e.title), web.address().to_string()),
            ServerName::Local(local) => {
                let entry = self.known.local(local);
                let last = entry.as_ref().and_then(|e| e.places.list().first()).map(|at| localserver::shown(*at));
                (entry.map(|e| e.title), last.unwrap_or_default())
            }
        };
        let (address, via) = match &now.way {
            Some(Way::Local(at, _)) => (localserver::shown(*at), if now.silent { Via::Nothing } else { Via::Network }),
            Some(Way::Web(web)) => (web.clone(), Via::Internet),
            None => (last, Via::Nothing),
        };
        let title = title.filter(|t| !t.is_empty()).map(|t| localserver::tidy_title(&t));
        let title = title.unwrap_or_else(|| if address.is_empty() { "Your sync server".into() } else { address.clone() });
        Shown { title, address, via, changed: now.changed }
    }

    // ------------------------------------------------------------------ what a person does

    /// A person said that this server's code matches.
    pub fn confirmed(&self, met: &Met) -> ServerName {
        let name = ServerName::Local(self.known.confirmed(met));
        self.known.worked(&name, met.at);
        name
    }

    /// Whether a person confirmed this server before.
    pub fn is_confirmed(&self, met: &Met) -> bool {
        self.known.local(&met.name()).is_some()
    }

    /// Takes an address a person typed for this server, if its key answered there.
    pub fn is_also_at(&self, name: &ServerName, met: &Met) -> bool {
        let same = self.local(name).is_some_and(|l| l.key == met.key);
        if same {
            self.known.worked(name, met.at);
            self.wake.ask(Asked::Now);
        }
        same
    }

    /// A person removed the server.
    pub fn forget(&self, name: &ServerName) {
        self.known.forget(name);
    }

    /// There's a new sign-in. What was proved with the one before doesn't count for it.
    pub fn new_sign_in(&self, name: &ServerName) {
        if let ServerName::Web(web) = name {
            self.known.change_web(web, |e| e.no_longer_near());
        }
    }

    // ------------------------------------------------------------------ choosing the way

    fn local(&self, name: &ServerName) -> Option<Local> {
        match name {
            ServerName::Web(web) => self.known.web(web)?.near().map(|n| Local { key: n.key(), id: n.id.clone(), places: n.places.clone() }),
            ServerName::Local(local) => Some(Local { key: local.key, id: local.id.clone(), places: self.known.local(local)?.places }),
        }
    }

    /// Whether there may be a connection on the local network now to a server that this computer has
    /// (`reached`) or hasn't used there before.
    fn may_go_local(&self, reached: bool) -> bool {
        reached || !self.presenting.load(Ordering::Relaxed)
    }

    /// The same for an address a person picked or typed.
    pub fn may_meet(&self, at: SocketAddr) -> bool {
        self.may_go_local(self.known.reached_at(at))
    }

    /// Looks for a server's key where it was, and where its ID is heard. `used`: the address in use goes first,
    /// so a server with two addresses doesn't make it switch.
    fn look_near(&self, local: &Local, used: Option<&Way>, welcome: impl Fn(&Way) -> bool) -> Looked {
        let mut looked = Looked::default();
        if !self.may_go_local(local.places.reached()) {
            return looked;
        }
        let mut places = local.places.list().to_vec();
        for at in self.nearby.addresses(&local.id) {
            if !places.contains(&at) {
                places.push(at);
            }
        }
        // Anyone can announce this server's ID, so there's a limit.
        places.truncate(2 * localserver::MAX_ADDRESSES);
        let (used, others): (Vec<_>, Vec<_>) = places.into_iter().partition(|at| used == Some(&Way::Local(*at, local.key)));
        for places in [used, others] {
            for met in localserver::meet_all(&places, ANSWER) {
                let way = Way::Local(met.at, local.key);
                if met.key != local.key {
                    looked.wrong.push(met.at);
                    looked.changed |= met.id == local.id;
                } else if welcome(&way) {
                    return Looked { found: Some(way), ..Default::default() };
                }
            }
        }
        looked
    }

    /// What the server in use stands for, as a way that doesn't change: where an email and a password go.
    pub fn at_root(&self) -> Result<SyncServer, String> {
        let server = self.server().ok_or("Add your sync server first.")?;
        let way = match server.name() {
            ServerName::Web(web) => Way::Web(web.address().into()),
            name @ ServerName::Local(_) => {
                let local = self.local(name).ok_or("Add your sync server first.")?;
                let away = "Your sync server doesn't answer on this network. An email and a password go to it only there.";
                self.look_near(&local, server.route().now().way.as_ref(), |_| true).found.ok_or(away)?
            }
        };
        Ok(SyncServer::new(server.name().clone(), way))
    }

    /// Finds the best way to the server now. Returns whether anything changed.
    fn look(&self, server: &SyncServer, now: &Now, client: Option<&Client>) -> bool {
        let name = server.name();
        // An extra has to take the sign-in too. A refusal there says that it's the wrong place.
        let takes = |way: &Way| client.is_some_and(|c| c.only(way.clone()).accepted() == Some(true));
        let local = self.local(name);
        let found = match name {
            ServerName::Web(web) => {
                let near = local.filter(|_| client.is_some()).and_then(|l| self.look_near(&l, now.way.as_ref(), takes).found);
                Found { way: near.or(Some(Way::Web(web.address().into()))), ..Default::default() }
            }
            ServerName::Local(root) => match local {
                None => Found::default(),
                Some(local) => {
                    let looked = self.look_near(&local, now.way.as_ref(), |_| true);
                    let way = looked.found.or_else(|| self.proven_web(root).filter(takes));
                    let last = || local.places.list().first().filter(|at| !looked.wrong.contains(at)).map(|at| Way::Local(*at, local.key));
                    // One slow answer doesn't mean the server is gone, so its last address is still tried.
                    Found { silent: way.is_none(), way: way.or_else(last), changed: looked.changed }
                }
            },
        };
        if let Some(Way::Local(at, _)) = found.way.as_ref().filter(|_| !found.silent) {
            self.known.worked(name, *at);
        }
        server.route().found(now, found)
    }

    /// The Web Address that a confirmed server gave, if it proves the key now. No proof, whatever the reason,
    /// means it's out of reach.
    fn proven_web(&self, name: &LocalName) -> Option<Way> {
        let way = Way::Web(self.known.local(name)?.web()?.to_string());
        SyncServer::new(ServerName::Local(name.clone()), way.clone()).proof(name.key).map(|_| way)
    }

    /// Asks the server about its other ways: always at its root, and only what comes from there counts. Gives
    /// how long that lasts.
    fn learn(&self, server: &SyncServer, client: &Client) -> Option<Duration> {
        let given = |about: &About| -> Vec<SocketAddr> { about.local_addresses.iter().filter_map(|a| a.parse().ok()).collect() };
        let now = server.route().now().way;
        let (changed, wait) = match server.name() {
            ServerName::Web(web) => {
                let root = Way::Web(web.address().into());
                let proven = |about: &About| {
                    let key = about.key.clone()?.try_into().ok()?;
                    Some((SyncServer::at_web(web.clone()).proof(key)?, ServerId::try_from(about.server_id.clone()).ok()?))
                };
                let (wait, title, near) = match client.only(root.clone()).about() {
                    Ok(Some(about)) => {
                        let near = proven(&about);
                        (if near.is_some() || about.key.is_none() { EVERY } else { SLOWEST }, localserver::tidy_title(&about.name), near.map(|n| (n, given(&about))))
                    }
                    Ok(None) => (TOO_OLD, String::new(), None),
                    // Without the internet, the local way that was proved stays.
                    Err(_) => return Some(if now == Some(root) { SLOWEST } else { EVERY }),
                };
                let before = self.known.web(web);
                if before.is_some() || !title.is_empty() || near.is_some() {
                    self.known.change_web(web, |e| {
                        e.title = title;
                        match near {
                            Some(((proven, id), given)) => e.proved(proven, id, &given),
                            None => e.no_longer_near(),
                        }
                    });
                }
                (before != self.known.web(web), wait)
            }
            ServerName::Local(local) => {
                let way = now.filter(|way| server.name().is_root(way))?;
                let Ok(Some(about)) = client.only(way).about() else { return Some(SLOWEST) };
                let before = self.known.local(local);
                self.known.change_local(local, |e| e.says(localserver::tidy_title(&about.name), &given(&about), about.web_address.as_deref().and_then(given_web)));
                (before != self.known.local(local), EVERY)
            }
        };
        if changed {
            self.wake.ask(Asked::Now);
        }
        Some(wait)
    }

    /// One round of the thread that keeps the way up to date. Returns whether anything changed.
    /// `client` gives the sign-in.
    pub fn keep_up(&self, round: &mut Round, asked: Asked, client: impl Fn() -> Option<Client>) -> bool {
        let Some(server) = self.server() else {
            *round = Round::default();
            return false;
        };
        if !round.route.as_ref().is_some_and(|r| Arc::ptr_eq(r, server.route())) {
            *round = Round { route: Some(server.route().clone()), gap: SOON, networks: networks(), ..Default::default() };
        }
        round.asked |= asked == Asked::Soon;
        // The route first: a sign-in that comes after this makes the look not count (`Route::look_again`).
        let now = server.route().now();
        let client = client().filter(|c| c.name() == server.name());
        let mut news = false;

        // Without a local side there's nothing to choose.
        let near = self.local(server.name());
        let here = if near.is_some() { networks() } else { round.networks.clone() };
        let moved = here != round.networks;
        let since = round.looked.map(|t| t.elapsed());
        let local = matches!(now.way, Some(Way::Local(..))) && !now.silent;
        let heard = !local && near.as_ref().is_some_and(|n| !self.nearby.addresses(&n.id).is_empty());
        let allowed = near.as_ref().is_none_or(|n| self.may_go_local(n.places.reached()));
        let due = match since {
            None => true,
            Some(since) => {
                asked == Asked::Now
                    || now.looking
                    || moved
                    || since >= EVERY
                    || (round.held && allowed)
                    || round.again.is_some_and(|t| Instant::now() >= t)
                    || ((round.asked || heard) && since >= round.gap)
            }
        };
        if due {
            news |= self.look(&server, &now, client.as_ref());
            let after = server.route().now();
            let lost = local && (after.silent || after.way != now.way);
            let local = matches!(after.way, Some(Way::Local(..))) && !after.silent;
            round.gap = if local || moved || since.is_none() { SOON } else { (round.gap * 2).min(SLOWEST) };
            round.again = (moved || lost).then(|| Instant::now() + SETTLED);
            round.networks = here;
            round.asked = false;
            round.held = !allowed;
            round.looked = Some(Instant::now());
        }

        let now = server.route().now();
        let seen = (now.turn, now.silent);
        if let Some(client) = client.filter(|_| !now.looking)
            && round.learned.as_ref().is_none_or(|l| l.by != client || l.seen != seen || l.at.elapsed() >= l.wait)
            && let Some(wait) = self.learn(&server, &client)
        {
            round.learned = Some(Learned { by: client, seen, at: Instant::now(), wait });
            news = true;
        }
        news
    }
}

/// The Web Address a server gives. Tests have theirs on this computer.
fn given_web(given: &str) -> Option<String> {
    web_address(given).or_else(|| (cfg!(test) && given.starts_with("http://127.0.0.1:")).then(|| given.into()))
}
