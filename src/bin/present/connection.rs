//! The sync servers this computer knows, and how it reaches the one it uses.
//!
//! What it knows is in servers.json in the settings folder, apart from settings.json: a version
//! before 0.91.0 leaves out what it doesn't know when it saves its settings, and a lost key would
//! have to be compared again.
//!
//! A server can have a Web Address and addresses on the local network. The local one is used while it
//! answers with the right key, the Web Address otherwise. `keep_up` looks at the start, when the
//! network changes, when a request can't connect, and every 5 minutes.

use crate::localserver::{self, Listening, Met, ServerId, ServerKey};
use crate::sync_client::{About, Client};
use crate::syncserver::{web_address, Asked, Route, ServerName, SyncServer, Wake, Way};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a server on the local network has to answer.
const ANSWER: Duration = Duration::from_secs(2);
/// How often it looks and learns when nothing happens.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// How often this computer's network is looked at.
pub const TICK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
/// Between two looks that requests ask for: this, then twice as long each time, up to `SLOWEST`.
const SOON: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 5000 });
const SLOWEST: Duration = Duration::from_secs(60);
/// A new network can take a moment to work, so there's a second look this long after the first.
const SETTLED: Duration = Duration::from_secs(10);
/// Before asking a server from before Local Connections again.
const TOO_OLD: Duration = Duration::from_secs(60 * 60);

/// A server this computer has used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Known {
    id: ServerId,
    /// What its saved state is stored under, whichever way it was signed in to.
    name: ServerName,
    /// What its admins call it.
    #[serde(default)]
    title: String,
    /// The key a person compared, or that came over a trusted connection.
    #[serde(default)]
    key: Option<ServerKey>,
    /// Where it is on the local network, the last one that worked first.
    #[serde(default)]
    local: Vec<SocketAddr>,
    /// The Web Address a person typed, for a server that isn't named after one.
    #[serde(default)]
    typed_web: Option<String>,
    /// The Web Address the server gives.
    #[serde(default)]
    web: Option<String>,
}

impl Known {
    fn new(id: ServerId, name: ServerName) -> Known {
        Known { id, name, title: String::new(), key: None, local: Vec::new(), typed_web: None, web: None }
    }

    /// Its Web Addresses. The one a person typed has worked, so it comes before the one the server gives.
    fn webs(&self) -> Vec<String> {
        let mut webs: Vec<String> = Vec::new();
        for web in [self.name.tidy_web(), self.typed_web.clone(), self.web.clone()].into_iter().flatten() {
            if !webs.contains(&web) {
                webs.push(web);
            }
        }
        webs
    }

    fn put_first(&mut self, at: SocketAddr) {
        self.local.retain(|a| *a != at);
        self.local.insert(0, at);
        self.local.truncate(localserver::MAX_ADDRESSES);
    }
}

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
    /// On the local network it has another key than the one this computer knows.
    pub changed: bool,
}

pub struct Connection {
    file: PathBuf,
    pub nearby: Arc<Listening>,
    known: Mutex<Vec<Known>>,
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
    /// When the server was last asked about itself, by which sign-in, and when to ask again.
    learned: Option<(Client, Instant, Duration)>,
}

/// This computer's addresses: when they change, it's on another network.
fn networks() -> Vec<IpAddr> {
    let mut all: Vec<IpAddr> = if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter(|i| i.is_oper_up() && !i.is_loopback()).map(|i| i.ip()).collect();
    all.sort();
    all
}

impl Connection {
    pub fn new(file: PathBuf, nearby: Arc<Listening>) -> Connection {
        let known = std::fs::read(&file).ok().and_then(|b| match serde_json::from_slice(&b) {
            Ok(known) => Some(known),
            Err(e) => {
                let kept = churchshow::safewrite::keep_damaged(&file);
                eprintln!("warning: the known servers couldn't be read ({e}); a copy is kept at {kept:?}");
                None
            }
        });
        Connection { file, nearby, known: Mutex::new(known.unwrap_or_default()), current: Mutex::default(), wake: Arc::default() }
    }

    fn change(&self, change: impl FnOnce(&mut Vec<Known>)) {
        let mut known = self.known.lock().unwrap();
        let before = known.clone();
        change(&mut known);
        if *known == before {
            return;
        }
        let saved = serde_json::to_vec_pretty(&*known).map_err(anyhow::Error::from).and_then(|b| Ok(churchshow::safewrite::write(&self.file, &b)?));
        if let Err(e) = saved {
            eprintln!("warning: the known servers weren't saved: {e}");
        }
    }

    fn find(&self, which: impl Fn(&Known) -> bool) -> Option<Known> {
        self.known.lock().unwrap().iter().find(|k| which(k)).cloned()
    }

    /// Uses this server from now on (None: no server).
    pub fn use_server(&self, name: Option<&ServerName>) {
        let mut current = self.current.lock().unwrap();
        // Clients that are out keep its route, so the same server keeps the same one.
        if current.as_ref().map(SyncServer::name) != name {
            *current = name.map(|name| {
                let known = self.find(|k| k.name == *name);
                let web = known.as_ref().map_or_else(|| name.web().map(String::from), |k| name.web().map(String::from).or(k.webs().into_iter().next()));
                let looking = known.is_some_and(|k| k.key.is_some());
                SyncServer::in_use(name.clone(), web.map(Way::Web), looking, self.wake.clone())
            });
        }
        self.wake.ask(Asked::Now);
    }

    /// The server in use.
    pub fn server(&self) -> Option<SyncServer> {
        self.current.lock().unwrap().clone()
    }

    /// The server in use, if this is one of its Web Addresses.
    pub fn at(&self, web: &str) -> Option<SyncServer> {
        let server = self.server()?;
        let web = ServerName::typed(web).ok()?.tidy_web()?;
        let ours = server.name().tidy_web() == Some(web.clone()) || self.find(|k| k.name == *server.name()).is_some_and(|k| k.webs().contains(&web));
        ours.then_some(server)
    }

    pub fn shown(&self, name: &ServerName) -> Shown {
        let known = self.find(|k| k.name == *name);
        let now = self.server().filter(|s| s.name() == name).map(|s| s.route().now()).unwrap_or_default();
        let last = || known.as_ref().and_then(|k| k.local.first()).map(|at| localserver::shown(*at)).unwrap_or_default();
        let (address, via) = match &now.way {
            Some(Way::Local(at, _)) => (localserver::shown(*at), Via::Network),
            Some(Way::Web(web)) => (web.clone(), Via::Internet),
            None => (name.web().map_or_else(last, String::from), Via::Nothing),
        };
        let title = known.as_ref().map(|k| k.title.clone()).filter(|t| !t.is_empty());
        let title = title.unwrap_or_else(|| if address.is_empty() { "Your sync server".into() } else { address.clone() });
        Shown { title, address, via, changed: now.changed }
    }

    // ------------------------------------------------------------------ knowing servers

    /// The name of the server at this typed Web Address: the one it already has here, or the address.
    pub fn name_at(&self, typed: ServerName) -> ServerName {
        let web = typed.tidy_web();
        self.find(|k| k.webs().iter().any(|w| Some(w) == web.as_ref())).map_or(typed, |k| k.name)
    }

    /// Somebody signed in to a server under this name. If this computer knows it by another name, that
    /// one is used again.
    pub fn signed_in_to(&self, name: &ServerName, about: &About) -> ServerName {
        let Ok(id) = ServerId::try_from(about.server_id.clone()) else { return name.clone() };
        let mut used = name.clone();
        self.change(|known| {
            if let Some(k) = known.iter_mut().find(|k| k.id == id && k.name != *name) {
                k.typed_web = name.tidy_web().or(k.typed_web.take());
                used = k.name.clone();
            }
        });
        self.learn(&used, about);
        used
    }

    /// Takes in what a signed-in server says about itself. Its key counts if this computer has none:
    /// the connection was trusted. It never replaces one a person compared.
    fn learn(&self, name: &ServerName, about: &About) {
        let Ok(id) = ServerId::try_from(about.server_id.clone()) else { return };
        if name.web().is_none() && *name != ServerName::local(&id) {
            return; // Another server, at an address this one had.
        }
        let before = self.find(|k| k.name == *name);
        self.change(|known| {
            // The Web Address now belongs to another server: what was known about the earlier one goes.
            known.retain(|k| k.name != *name || k.id == id);
            let at = known.iter().position(|k| k.id == id).unwrap_or_else(|| {
                known.push(Known::new(id, name.clone()));
                known.len() - 1
            });
            let k = &mut known[at];
            k.name = name.clone();
            k.title = localserver::tidy_title(&about.name);
            k.key = k.key.or(about.key.clone().and_then(|key| ServerKey::try_from(key).ok()));
            let given: Vec<SocketAddr> = about.local_addresses.iter().filter_map(|a| a.parse().ok()).filter(|a| localserver::usable(*a)).take(localserver::MAX_ADDRESSES).collect();
            // The one that worked last stays, also when the server doesn't list it: in Docker it can't know.
            k.local.truncate(1);
            for at in given {
                if !k.local.contains(&at) {
                    k.local.push(at);
                }
            }
            if let Some(web) = about.web_address.as_deref().and_then(web_address) {
                k.web = Some(web);
            }
        });
        let after = self.find(|k| k.name == *name);
        let places = |k: &Option<Known>| k.as_ref().map(|k| (k.key, k.webs(), k.local.iter().copied().collect::<std::collections::BTreeSet<_>>()));
        if places(&before) != places(&after) {
            self.wake.ask(Asked::Now);
        }
    }

    // ------------------------------------------------------------------ choosing the way

    /// Where the server in use may be on this network: where it was, and where it's heard.
    pub fn places(&self) -> Vec<SocketAddr> {
        let Some(known) = self.server().and_then(|s| self.find(|k| k.name == *s.name())) else { return Vec::new() };
        let mut places = known.local;
        for at in self.nearby.addresses(&known.id) {
            if !places.contains(&at) {
                places.push(at);
            }
        }
        // Anyone can announce this server's ID, so there's a limit.
        places.truncate(2 * localserver::MAX_ADDRESSES);
        places
    }

    /// Finds the best way to the server now. Returns whether anything changed.
    fn look(&self, server: &SyncServer) -> bool {
        let Some(known) = self.find(|k| k.name == *server.name()) else {
            return server.route().found(server.route().now().way, false);
        };
        let now = server.route().now().way;
        let (mut found, mut changed) = (None, false);
        if let Some(key) = known.key {
            // The one in use goes first, so a server with two addresses doesn't make it switch.
            let (used, others): (Vec<_>, Vec<_>) = self.places().into_iter().partition(|at| now == Some(Way::Local(*at, key)));
            'looking: for places in [used, others] {
                for met in localserver::meet_all(&places, ANSWER) {
                    if met.id == known.id && met.key == key {
                        found = Some(met.at);
                        break 'looking;
                    }
                    changed |= met.id == known.id;
                }
            }
        }
        let way = match found {
            Some(at) => known.key.map(|key| Way::Local(at, key)),
            None => self.best_web(server.name(), &known, now),
        };
        // A person may have compared a new key meanwhile: then this look doesn't count.
        if self.find(|k| k.name == *server.name()).map(|k| k.key) != Some(known.key) {
            self.wake.ask(Asked::Now);
            return false;
        }
        if let Some(at) = found {
            self.change(|known| {
                if let Some(k) = known.iter_mut().find(|k| k.name == *server.name()) {
                    k.put_first(at);
                }
            });
        }
        server.route().found(way, changed && found.is_none())
    }

    /// The Web Address to use. With only one there's nothing to ask.
    fn best_web(&self, name: &ServerName, known: &Known, now: Option<Way>) -> Option<Way> {
        // As typed, like always, for a server that's named after it.
        let mut webs = known.webs();
        if let (Some(first), Some(typed)) = (webs.first_mut(), name.web()) {
            *first = typed.to_string();
        }
        let ways: Vec<Way> = webs.into_iter().map(Way::Web).collect();
        if ways.len() < 2 {
            return ways.into_iter().next();
        }
        let answers = |way: &&Way| Client::new(SyncServer::new(name.clone(), (*way).clone()), None).hello().is_ok();
        ways.iter().find(answers).cloned().or(now.filter(|now| ways.contains(now))).or(ways.first().cloned())
    }

    /// One round of the thread that keeps the way up to date. Returns whether anything changed.
    pub fn keep_up(&self, round: &mut Round, asked: Asked, client: Option<Client>) -> bool {
        let Some(server) = self.server() else {
            *round = Round::default();
            return false;
        };
        if !round.route.as_ref().is_some_and(|r| Arc::ptr_eq(r, server.route())) {
            *round = Round { route: Some(server.route().clone()), gap: SOON, networks: networks(), ..Default::default() };
        }
        round.asked |= asked == Asked::Soon;
        let mut news = false;

        let known = self.find(|k| k.name == *server.name());
        // Without a key or a second Web Address there's nothing to choose.
        let choice = known.as_ref().is_some_and(|k| k.key.is_some() || k.webs().len() > 1);
        let here = if choice { networks() } else { round.networks.clone() };
        let moved = here != round.networks;
        let since = round.looked.map(|t| t.elapsed());
        let local = matches!(server.route().now().way, Some(Way::Local(..)));
        let heard = !local && known.is_some_and(|k| k.key.is_some() && !self.nearby.addresses(&k.id).is_empty());
        let due = match since {
            None => true,
            Some(since) => asked == Asked::Now || moved || since >= EVERY || round.again.is_some_and(|t| Instant::now() >= t) || ((round.asked || heard) && since >= round.gap),
        };
        if due {
            news |= self.look(&server);
            let local = matches!(server.route().now().way, Some(Way::Local(..)));
            round.gap = if local || moved || since.is_none() { SOON } else { (round.gap * 2).min(SLOWEST) };
            round.again = moved.then(|| Instant::now() + SETTLED);
            round.networks = here;
            round.asked = false;
            round.looked = Some(Instant::now());
        }

        if let Some(client) = client.filter(|c| c.name() == server.name())
            && round.learned.as_ref().is_none_or(|(by, at, wait)| *by != client || at.elapsed() >= *wait)
        {
            let wait = match client.about() {
                Ok(Some(about)) => {
                    self.learn(server.name(), &about);
                    news = true;
                    EVERY
                }
                Ok(None) => TOO_OLD,
                Err(_) => SLOWEST,
            };
            round.learned = Some((client, Instant::now(), wait));
        }
        news
    }

    // ------------------------------------------------------------------ meeting servers

    /// Whether this is a server this computer knows, with the key it knows.
    pub fn recognizes(&self, met: &Met) -> bool {
        self.find(|k| k.id == met.id && k.key == Some(met.key)).is_some()
    }

    /// Whether this server says it's one this computer knows, but has another key.
    pub fn changed(&self, met: &Met) -> bool {
        self.find(|k| k.id == met.id && k.key.is_some_and(|key| key != met.key)).is_some()
    }

    /// Keeps a server's key, after a person said that its code matches. Gives the name to use for it:
    /// the one it already had here, or a new one.
    pub fn trust(&self, met: &Met) -> ServerName {
        let mut name = ServerName::local(&met.id);
        self.change(|known| {
            let at = known.iter().position(|k| k.id == met.id).unwrap_or_else(|| {
                known.push(Known::new(met.id.clone(), name.clone()));
                known.len() - 1
            });
            let k = &mut known[at];
            k.key = Some(met.key);
            k.title = met.title.clone();
            k.put_first(met.at);
            name = k.name.clone();
        });
        name
    }
}

