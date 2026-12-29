//! The sync servers this computer knows, and how it reaches the one it uses.
//!
//! What it knows is in servers.json in the settings folder, apart from settings.json: a version
//! before 0.91.0 leaves out what it doesn't know when it saves its settings, and a lost key would
//! have to be compared again.
//!
//! A server can have a Web Address and addresses on the local network. The local one is used while it
//! answers with the right key, the Web Address otherwise. `keep_up` looks at the start, when the
//! network changes, when a request can't connect, and every 5 minutes.
//!
//! What a server says about itself is only a hint of where to look. Its saved state belongs to a name and
//! a key, and these rules keep it there:
//! - The key is one that a person compared, or that signed for the Web Address a person typed.
//! - A person's sign-in goes to the address they typed.
//! - Any other address is used only while it proves that key, and takes this computer's sign-in.
//! - Two servers are never made one because they give the same ID.

use crate::localserver::{self, Listening, Met, ServerId, ServerKey};
use crate::sync_client::{About, Client};
use crate::syncserver::{tidy, web_address, Asked, Found, Now, Proof, Route, ServerName, SyncServer, Wake, Way};
use serde::{Deserialize, Serialize};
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
const SLOWEST: Duration = Duration::from_secs(60);
/// A new network can take a moment to work, and a busy server can hang up on a look, so there's a second look
/// this long after the first.
const SETTLED: Duration = Duration::from_secs(10);
/// Before asking a server from before Local Connections again.
const TOO_OLD: Duration = Duration::from_secs(60 * 60);

/// A server this computer has used. The last one used is first in the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    /// What its saved state is stored under, whichever way it was signed in to.
    name: Option<ServerName>,
    key: Option<ServerKey>,
    /// A person compared the key. Then only a person can replace it.
    compared: bool,
    /// What it says its ID is: only for finding where it may be.
    id: Option<ServerId>,
    /// What it says it's called: only to show.
    title: String,
    /// Where it may be on the local network, the last one that worked first.
    local: Vec<SocketAddr>,
    /// This computer has used it on the local network.
    reached: bool,
    /// The Web Address a person typed, for a server that isn't named after one.
    typed_web: Option<String>,
    /// A person chose it on the local network the last time, not by its Web Address.
    chosen_locally: bool,
    /// The Web Address it says it has. It's used only while it proves the key.
    given_web: Option<String>,
}

impl Known {
    fn is(&self, name: &ServerName) -> bool {
        self.name.as_ref() == Some(name)
    }

    /// The Web Address a person typed, as they typed it.
    fn typed(&self) -> Option<String> {
        self.name.as_ref().and_then(ServerName::web).map(String::from).or(self.typed_web.clone())
    }

    fn put_first(&mut self, at: SocketAddr) {
        self.local.retain(|a| *a != at);
        self.local.insert(0, at);
        self.local.truncate(localserver::MAX_ADDRESSES);
        self.reached = true;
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
    /// A server on the local network gives this one's ID, but has another key.
    pub changed: bool,
}

pub struct Connection {
    file: PathBuf,
    pub nearby: Arc<Listening>,
    /// Church Show is presenting. The first connection on the local network can make a Mac ask for
    /// permission, so that waits.
    presenting: Arc<AtomicBool>,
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
    /// The local network wasn't looked at, because Church Show was presenting.
    held: bool,
    learned: Option<Learned>,
}

/// When the server was last asked about itself, by which sign-in and on which way, and how long that lasts.
struct Learned {
    by: Client,
    turn: u64,
    /// It didn't answer then.
    silent: bool,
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
    /// The server can't be used until a person compares its new Server Code.
    pub fn stopped(&self) -> bool {
        self.changed && self.via == Via::Nothing
    }
}

impl Connection {
    pub fn new(file: PathBuf, nearby: Arc<Listening>, presenting: Arc<AtomicBool>) -> Connection {
        let known = std::fs::read(&file).ok().and_then(|b| match serde_json::from_slice(&b) {
            Ok(known) => Some(known),
            Err(e) => {
                let kept = churchshow::safewrite::keep_damaged(&file);
                eprintln!("warning: the known servers couldn't be read ({e}); a copy is kept at {kept:?}");
                None
            }
        });
        Connection { file, nearby, presenting, known: Mutex::new(known.unwrap_or_default()), current: Mutex::default(), wake: Arc::default() }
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

    fn known(&self, name: &ServerName) -> Option<Known> {
        self.find(|k| k.is(name))
    }

    /// Changes what's known about this server, and puts it first.
    fn update(&self, name: &ServerName, change: impl FnOnce(&mut Known)) {
        self.change(|known| {
            let at = known.iter().position(|k| k.is(name));
            let mut k = at.map(|at| known.remove(at)).unwrap_or_else(|| Known { name: Some(name.clone()), ..Default::default() });
            change(&mut k);
            known.insert(0, k);
        });
    }

    /// Uses this server from now on (None: no server).
    pub fn use_server(&self, name: Option<&ServerName>) {
        let mut current = self.current.lock().unwrap();
        // Clients that are out keep its route, so the same server keeps the same one.
        if current.as_ref().map(SyncServer::name) != name {
            *current = name.map(|name| {
                let known = self.known(name).unwrap_or_else(|| Known { name: Some(name.clone()), ..Default::default() });
                let local = known.key.zip(known.local.first()).map(|(key, at)| Way::Local(*at, key));
                let way = known.typed().map(Way::Web).filter(|_| !known.chosen_locally).or(local);
                SyncServer::in_use(name.clone(), way, known.key.is_some(), self.wake.clone())
            });
        }
        self.wake.ask(Asked::Now);
    }

    /// The server in use.
    pub fn server(&self) -> Option<SyncServer> {
        self.current.lock().unwrap().clone()
    }

    /// Where an email and a password go: to the Web Address a person typed, if that's how they chose the
    /// server, wherever else it can be reached.
    pub fn sign_in_at(&self) -> Option<SyncServer> {
        let server = self.server()?;
        let known = self.known(server.name());
        match server.name().web().map(String::from).or(known.as_ref().and_then(Known::typed)) {
            Some(web) if !known.is_some_and(|k| k.chosen_locally) => Some(SyncServer::new(server.name().clone(), Way::Web(web))),
            _ => Some(server),
        }
    }

    /// The server in use, if a person typed this Web Address for it.
    pub fn at(&self, web: &str) -> Option<SyncServer> {
        let server = self.server()?;
        let typed = self.known(server.name()).and_then(|k| k.typed()).or(server.name().web().map(String::from))?;
        (tidy(&typed) == tidy(web)).then_some(server)
    }

    pub fn shown(&self, name: &ServerName) -> Shown {
        let known = self.known(name).unwrap_or_default();
        let now = self.server().filter(|s| s.name() == name).map(|s| s.route().now()).unwrap_or_default();
        let (address, via) = match &now.way {
            Some(Way::Local(at, _)) => (localserver::shown(*at), if now.silent { Via::Nothing } else { Via::Network }),
            Some(Way::Web(web)) => (web.clone(), Via::Internet),
            None => (known.typed().or(name.web().map(String::from)).or(known.local.first().map(|at| localserver::shown(*at))).unwrap_or_default(), Via::Nothing),
        };
        let title = match (known.title.is_empty(), address.is_empty()) {
            (false, _) => localserver::tidy_title(&known.title),
            (true, false) => address.clone(),
            (true, true) => "Your sync server".into(),
        };
        Shown { title, address, via, changed: now.changed }
    }

    // ------------------------------------------------------------------ knowing servers

    /// A person typed this Web Address. If the server there proves a key this computer knows, it's that
    /// server, with its saved state. If not, it's the server with this address, whatever it says it is.
    pub fn typed_web(&self, typed: ServerName) -> ServerName {
        let web = typed.tidy_web();
        let named = self.find(|k| k.name.as_ref().is_some_and(|n| n.tidy_web() == web)).and_then(|k| k.name);
        let proven = match SyncServer::at_web(typed.clone()).proof(|key| self.with_key(key).is_some()) {
            Proof::Of(key) => self.find(|k| k.key == Some(key)).and_then(|k| k.name),
            _ => None,
        };
        let name = proven.or(named).unwrap_or(typed);
        self.update(&name, |k| {
            k.chosen_locally = false;
            if name.web().is_none() {
                k.typed_web = web;
            }
        });
        name
    }

    /// Takes in what the server in use said about itself, on this way.
    fn learn(&self, name: &ServerName, about: &About, way: &Way) {
        let given = about.key.clone().and_then(|key| ServerKey::try_from(key).ok());
        let before = self.known(name).unwrap_or_default();
        // The key it's reached with, or the one this computer has, or one that it proves now.
        let sure = match (way, given) {
            (Way::Local(_, key), _) => before.key.filter(|k| k == key),
            (Way::Web(_), Some(given)) if before.key == Some(given) => Some(given),
            (Way::Web(_), Some(given)) if !before.compared => {
                (SyncServer::new(name.clone(), way.clone()).proof(|key| *key == given) == Proof::Of(given)).then_some(given)
            }
            _ => None,
        };
        self.update(name, |k| {
            if before.key != k.key {
                return; // A person compared another one meanwhile.
            }
            k.title = localserver::tidy_title(&about.name);
            // None: the server has none any more.
            k.given_web = about.web_address.as_deref().and_then(given_web);
            if sure.is_some() || k.key.is_none() {
                k.id = ServerId::try_from(about.server_id.clone()).ok();
            }
            if sure.is_none() {
                return;
            }
            if k.key != sure {
                (k.key, k.reached) = (sure, false);
                k.local.clear();
            }
            // The one that worked last stays, also when the server doesn't list it: in Docker it can't know.
            k.local.truncate(k.reached as usize);
            for at in about.local_addresses.iter().filter_map(|a| a.parse().ok()).filter(|a| localserver::usable(*a)).take(localserver::MAX_ADDRESSES) {
                if !k.local.contains(&at) {
                    k.local.push(at);
                }
            }
        });
        let after = self.known(name).unwrap_or_default();
        let places = |k: &Known| (k.key, k.given_web.clone(), k.local.iter().copied().collect::<std::collections::BTreeSet<_>>());
        if places(&before) != places(&after) {
            self.wake.ask(Asked::Now);
        }
    }

    // ------------------------------------------------------------------ choosing the way

    /// Whether there may be a connection on the local network now to a server that this computer has
    /// (`reached`) or hasn't used there before.
    fn may_go_local(&self, reached: bool) -> bool {
        reached || !self.presenting.load(Ordering::Relaxed)
    }

    /// The same for an address a person picked or typed.
    pub fn may_meet(&self, at: SocketAddr) -> bool {
        self.may_go_local(self.find(|k| k.reached && k.local.contains(&at)).is_some())
    }

    /// Where the server in use may be on this network: where it was, and where its ID is heard.
    pub fn places(&self) -> Vec<SocketAddr> {
        let Some(known) = self.server().and_then(|s| self.known(s.name())) else { return Vec::new() };
        let mut places = known.local;
        for at in known.id.map(|id| self.nearby.addresses(&id)).unwrap_or_default() {
            if !places.contains(&at) {
                places.push(at);
            }
        }
        // Anyone can announce this server's ID, so there's a limit.
        places.truncate(2 * localserver::MAX_ADDRESSES);
        places
    }

    /// Finds the best way to the server now. Returns whether anything changed.
    fn look(&self, server: &SyncServer, now: &Now, client: Option<&Client>) -> bool {
        let name = server.name();
        let known = self.known(name).unwrap_or_else(|| Known { name: Some(name.clone()), ..Default::default() });
        let typed = known.typed();
        // Whether this computer's sign-in may be used there. The way a person chose is always right: a refusal
        // there means signed out. Anywhere else a refusal means it isn't the right place.
        let welcome = |way: &Way, chosen: bool| {
            chosen || client.is_none_or(|c| c.only(way.clone()).accepted().unwrap_or(now.way.as_ref() == Some(way) && !now.silent))
        };

        let chosen_on_web = typed.is_some() && !known.chosen_locally;
        let (mut found, mut changed, mut wrong) = (None, false, Vec::new());
        // Signed out, a server chosen by its Web Address is only used there.
        if let Some(key) = known.key.filter(|_| client.is_some() || !chosen_on_web)
            && self.may_go_local(known.reached)
        {
            // The one in use goes first, so a server with two addresses doesn't make it switch.
            let (used, others): (Vec<_>, Vec<_>) = self.places().into_iter().partition(|at| now.way == Some(Way::Local(*at, key)));
            'looking: for places in [used, others] {
                for met in localserver::meet_all(&places, ANSWER) {
                    let way = Way::Local(met.at, key);
                    if met.key == key && welcome(&way, !chosen_on_web) {
                        found = Some(way);
                        break 'looking;
                    }
                    if met.key != key {
                        wrong.push(met.at);
                        changed |= known.id.as_ref() == Some(&met.id);
                    }
                }
            }
        }
        let mut silent = false;
        let way = found.clone().or_else(|| self.best_web(&known, typed, now.way.clone(), welcome)).or_else(|| {
            // One slow answer doesn't mean the server is gone: the last way stays, unless another server is there.
            let last = match (&now.way, known.key.zip(known.local.first())) {
                (Some(Way::Local(at, key)), _) if known.key == Some(*key) => Some((*key, *at)),
                (_, last) => last.map(|(key, at)| (key, *at)),
            };
            silent = true;
            last.filter(|(_, at)| !wrong.contains(at)).map(|(key, at)| Way::Local(at, key))
        });
        // A person may have compared a new key meanwhile: then this look doesn't count.
        if self.known(name).unwrap_or_default().key != known.key {
            self.wake.ask(Asked::Now);
            return false;
        }
        if let Some(Way::Local(at, _)) = found {
            self.update(name, |k| k.put_first(at));
        }
        server.route().found(now, Found { way, silent, changed: changed && found.is_none() })
    }

    /// The Web Address to use. The one a person typed needs no proof, and it's used without asking when it's
    /// the only one. The one the server gave has to prove the server's key each time.
    fn best_web(&self, known: &Known, typed: Option<String>, now: Option<Way>, welcome: impl Fn(&Way, bool) -> bool) -> Option<Way> {
        let given = known.given_web.clone().filter(|given| known.key.is_some() && typed.as_deref().map(tidy).as_ref() != Some(given));
        let typed = typed.map(Way::Web);
        if let Some(typed) = &typed {
            let answers = || self.at_way(known, typed).is_some_and(|s| Client::new(s, None).hello().is_ok());
            let chosen = !known.chosen_locally;
            if (chosen && (given.is_none() || answers())) || (!chosen && welcome(typed, false)) {
                return Some(typed.clone());
            }
        }
        let given = given.map(Way::Web).filter(|given| match self.at_way(known, given).map(|s| s.proof(|key| known.key == Some(*key))) {
            Some(Proof::Of(_)) => welcome(given, false),
            // It proved itself before, and can't be asked now.
            Some(Proof::NoAnswer) => now.as_ref() == Some(given),
            _ => false,
        });
        given.or(typed.filter(|_| !known.chosen_locally))
    }

    fn at_way(&self, known: &Known, way: &Way) -> Option<SyncServer> {
        Some(SyncServer::new(known.name.clone()?, way.clone()))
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

        // Without a key there's nothing to choose.
        let known = self.known(server.name()).filter(|k| k.key.is_some());
        let here = if known.is_some() { networks() } else { round.networks.clone() };
        let moved = here != round.networks;
        let since = round.looked.map(|t| t.elapsed());
        let local = matches!(now.way, Some(Way::Local(..))) && !now.silent;
        let heard = !local && known.as_ref().and_then(|k| k.id.as_ref()).is_some_and(|id| !self.nearby.addresses(id).is_empty());
        let allowed = known.as_ref().is_none_or(|k| self.may_go_local(k.reached));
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

        if let Some(client) = client.filter(|_| !server.route().now().looking)
            && let Now { way: Some(way), turn, silent, .. } = server.route().now()
            && round.learned.as_ref().is_none_or(|l| l.by != client || l.turn != turn || l.silent != silent || l.at.elapsed() >= l.wait)
        {
            // On the way that was looked at, so what it says is known to come from there.
            let wait = match client.only(way.clone()).about() {
                Ok(Some(about)) => {
                    self.learn(server.name(), &about, &way);
                    news = true;
                    EVERY
                }
                Ok(None) => TOO_OLD,
                Err(_) => SLOWEST,
            };
            round.learned = Some(Learned { by: client, turn, silent, at: Instant::now(), wait });
        }
        news
    }

    // ------------------------------------------------------------------ meeting servers

    /// The server with this key, if this computer knows it. The key is proven, so its code needs no
    /// comparing again.
    pub fn with_key(&self, key: &ServerKey) -> Option<ServerName> {
        self.find(|k| k.key == Some(*key)).and_then(|k| k.name)
    }

    pub fn has_key(&self, name: &ServerName, key: &ServerKey) -> bool {
        self.known(name).is_some_and(|k| k.key == Some(*key))
    }

    pub fn has_a_key(&self, name: &ServerName) -> bool {
        self.known(name).is_some_and(|k| k.key.is_some())
    }

    /// Whether a server here gives the same ID but has another key.
    pub fn is_twin(&self, met: &Met) -> bool {
        self.find(|k| k.id.as_ref() == Some(&met.id) && k.key.is_some_and(|key| key != met.key)).is_some()
    }

    /// The server in use says it has this ID.
    pub fn uses_id(&self, id: &ServerId) -> bool {
        self.server().and_then(|s| self.known(s.name())).is_some_and(|k| k.id.as_ref() == Some(id))
    }

    /// Uses a server on the local network whose key is known here, or whose code a person just compared.
    /// Gives its name: the one it has, or a new one that no other server here has.
    pub fn choose(&self, met: &Met) -> ServerName {
        if let Some(name) = self.with_key(&met.key) {
            self.update(&name, |k| {
                k.chosen_locally = true;
                k.put_first(met.at);
            });
            return name;
        }
        let names = [ServerName::local(&met.id), ServerName::local_with_key(&met.id, &met.key, 16), ServerName::local_with_key(&met.id, &met.key, 64)];
        let name = names.into_iter().find(|n| self.known(n).is_none()).expect("a server's whole key is known once");
        self.compared(&name, met);
        self.update(&name, |k| k.chosen_locally = true);
        name
    }

    /// A person compared the code: this key now belongs to the server with this name.
    pub fn compared(&self, name: &ServerName, met: &Met) {
        self.update(name, |k| {
            (k.key, k.compared) = (Some(met.key), true);
            k.id = Some(met.id.clone());
            k.title = met.title.clone();
            k.put_first(met.at);
        });
        self.wake.ask(Asked::Now);
    }

    /// The server in use, which has this key, is at this address too.
    pub fn also_at(&self, name: &ServerName, at: SocketAddr) {
        self.update(name, |k| k.put_first(at));
        self.wake.ask(Asked::Now);
    }
}

/// The Web Address a server gives. Tests have theirs on this computer.
fn given_web(given: &str) -> Option<String> {
    web_address(given).or_else(|| (cfg!(test) && given.starts_with("http://127.0.0.1:")).then(|| given.into()))
}
