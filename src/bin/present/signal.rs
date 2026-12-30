//! Hearing about changes as they happen. One thread keeps a request open at the sync server
//! (`Client::wait`), which answers when something may be new. Then the same checks run that
//! also run every 30 seconds and every day, so a missed signal only means waiting for those.

use crate::sync_client::{Client, Signal, Waited};
use crate::syncserver::ServerName;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// What a signal sets off.
pub struct Hooks {
    /// This computer's sign-in (None: signed out, or signing out).
    pub client: Box<dyn Fn() -> Option<Client> + Send>,
    pub library: Box<dyn Fn() + Send>,
    pub teams: Box<dyn Fn() + Send>,
    /// Given the server that has a new version.
    pub release: Box<dyn Fn(&ServerName) + Send>,
}

/// The waiting times (tests use short ones).
#[derive(Clone)]
struct Pace {
    /// How long the server may hold a request.
    hold: Duration,
    /// How often the sign-in is looked at, so a change of account doesn't wait for a held request.
    look: Duration,
    /// Between two checks of the same kind.
    apart: Duration,
    /// Between an answer with news and the next request.
    after_news: Duration,
    /// After a problem: this, then twice as long each time, up to `slowest`.
    retry: Duration,
    slowest: Duration,
    /// After a server from before signals.
    too_old: Duration,
    /// Computers check for a new version at a random moment within this time.
    spread: Duration,
}

const PACE: Pace = Pace {
    hold: Duration::from_secs(50),
    look: Duration::from_millis(500),
    apart: Duration::from_secs(3),
    after_news: Duration::from_millis(500),
    retry: Duration::from_secs(2),
    slowest: Duration::from_secs(60),
    too_old: Duration::from_secs(3600),
    spread: Duration::from_secs(60),
};

/// Listens for as long as Church Show runs.
pub fn start(hooks: Hooks) {
    run(hooks, PACE);
}

fn run(hooks: Hooks, pace: Pace) {
    let listen = move || {
        let mut checks = Checks::default();
        loop {
            match (hooks.client)() {
                Some(client) => Listening { hooks: &hooks, pace: &pace, turn: client.turn(), moved: false, client: &client, checks: &mut checks }.listen(),
                None => std::thread::sleep(pace.look),
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("signals".into()).spawn(listen) {
        eprintln!("warning: changes from other computers arrive at the 30-second check only: {e}");
    }
}

/// The sign-in changed, so what was asked with the earlier one doesn't count.
struct Changed;

/// Listening with one sign-in.
struct Listening<'a> {
    hooks: &'a Hooks,
    pace: &'a Pace,
    client: &'a Client,
    checks: &'a mut Checks,
    /// The way to the server when it was last looked at (`Client::turn`), and whether it's new since the last request.
    turn: u64,
    moved: bool,
}

impl Listening<'_> {
    /// Returns when the sign-in changes.
    fn listen(&mut self) {
        *self.checks = Checks { library: self.checks.library.later(), teams: self.checks.teams.later(), release: None };
        let mut marker = None;
        let mut retry = self.pace.retry;
        loop {
            let asked = Instant::now();
            let Ok(answer) = self.ask(marker.clone()) else { return };
            let pause = match answer {
                Waited::Answered(signal) => {
                    retry = self.pace.retry;
                    self.checks.want(&signal, marker.is_none(), self.pace.spread);
                    let pause = if signal.any() {
                        self.pace.after_news
                    } else if asked.elapsed() + self.pace.look >= self.pace.hold {
                        Duration::ZERO
                    } else {
                        // The server is stopping, or this computer asked twice.
                        self.pace.retry
                    };
                    marker = Some(signal.marker);
                    Some(pause)
                }
                Waited::SignedOut => {
                    // The ordinary sync finds out too, and says so.
                    (self.hooks.library)();
                    None
                }
                Waited::TooOld => Some(self.pace.too_old),
                Waited::Moved => {
                    retry = self.pace.retry;
                    Some(Duration::ZERO)
                }
                Waited::Failed => {
                    let pause = retry;
                    retry = (retry * 2).min(self.pace.slowest);
                    Some(pause)
                }
            };
            if self.pause(pause).is_err() {
                return;
            }
        }
    }

    /// Sends one request and gives its answer. The request has a thread of its own, so signing
    /// out, changing accounts or a new way to the server leaves it behind.
    fn ask(&mut self, since: Option<String>) -> Result<Waited, Changed> {
        self.moved = false;
        let (send, answer) = mpsc::channel();
        let (client, hold) = (self.client.clone(), self.pace.hold);
        let request = move || {
            let _ = send.send(client.wait(since.as_deref(), hold));
        };
        // If the thread can't start, `send` is dropped, which reads as Failed below.
        let _ = std::thread::Builder::new().name("signal request".into()).spawn(request);
        loop {
            let got = answer.recv_timeout(self.turn(self.pace.look)?);
            match got {
                // Left behind too: it's held on the way that was used before.
                Err(_) if self.moved => return Ok(Waited::Moved),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(Waited::Failed),
                Ok(got) => {
                    self.same_sign_in()?;
                    return Ok(got);
                }
            }
        }
    }

    /// Waits this long before the next request (None: until the sign-in changes).
    fn pause(&mut self, time: Option<Duration>) -> Result<(), Changed> {
        let until = time.map(|t| Instant::now() + t);
        loop {
            let left = until.map_or(self.pace.look, |t| t.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(self.turn(left)?);
            if self.moved {
                return Ok(());
            }
        }
    }

    /// Runs the checks that are due, and says how long to wait before the next turn (at most `most`).
    fn turn(&mut self, most: Duration) -> Result<Duration, Changed> {
        self.same_sign_in()?;
        let turn = self.client.turn();
        if turn != self.turn {
            // What failed on the earlier way is tried again at once.
            (self.turn, self.moved) = (turn, true);
            (self.checks.library.wanted, self.checks.teams.wanted) = (true, true);
        }
        let now = Instant::now();
        self.checks.run_due(self.hooks, self.pace.apart, self.client.name(), now);
        let next = self.checks.next(self.pace.apart).map_or(most, |t| t.saturating_duration_since(now));
        Ok(next.min(most).min(self.pace.look))
    }

    fn same_sign_in(&self) -> Result<(), Changed> {
        if (self.hooks.client)().as_ref() == Some(self.client) { Ok(()) } else { Err(Changed) }
    }
}

/// One kind of check: whether it's wanted, and when it last ran.
#[derive(Default, Clone, Copy)]
struct Check {
    wanted: bool,
    last: Option<Instant>,
}

impl Check {
    /// Not wanted any more, but the next one still keeps its distance from the last.
    fn later(self) -> Check {
        Check { wanted: false, ..self }
    }

    /// When it runs, if it's wanted (None in `last`: straight away).
    fn next(&self, apart: Duration, now: Instant) -> Option<Instant> {
        self.wanted.then(|| self.last.map_or(now, |t| t + apart))
    }

    fn run_if_due(&mut self, apart: Duration, now: Instant, check: &dyn Fn()) {
        if self.next(apart, now).is_some_and(|t| now >= t) {
            *self = Check { wanted: false, last: Some(now) };
            check();
        }
    }
}

/// The checks that signals asked for. Many signals in a row become one check every `apart`,
/// and the last one is always followed by a check.
#[derive(Default)]
struct Checks {
    library: Check,
    teams: Check,
    /// When to check for a new version.
    release: Option<Instant>,
}

impl Checks {
    fn want(&mut self, signal: &Signal, first: bool, spread: Duration) {
        self.library.wanted |= signal.library;
        self.teams.wanted |= signal.teams;
        // The first answer always says there may be a new version. The check at launch covers it.
        if signal.releases && !first && self.release.is_none() {
            self.release = Some(Instant::now() + spread.mul_f64(random()));
        }
    }

    fn next(&self, apart: Duration) -> Option<Instant> {
        let now = Instant::now();
        [self.library.next(apart, now), self.teams.next(apart, now), self.release].into_iter().flatten().min()
    }

    fn run_due(&mut self, hooks: &Hooks, apart: Duration, server: &ServerName, now: Instant) {
        self.library.run_if_due(apart, now, &*hooks.library);
        self.teams.run_if_due(apart, now, &*hooks.teams);
        if self.release.is_some_and(|t| now >= t) {
            self.release = None;
            (hooks.release)(server);
        }
    }
}

/// From 0 up to 1.
fn random() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    (std::collections::hash_map::RandomState::new().build_hasher().finish() >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syncserver::SyncServer;
    use std::sync::{Arc, Mutex};

    const MS: Duration = Duration::from_millis(1);

    fn pace() -> Pace {
        Pace { hold: Duration::from_secs(1), look: 10 * MS, apart: 300 * MS, after_news: 5 * MS, retry: 100 * MS, slowest: 400 * MS, too_old: 3000 * MS, spread: 50 * MS }
    }

    /// What a stand-in server says to one request.
    #[derive(Clone)]
    enum Say {
        /// Marker, library, teams, releases.
        News(&'static str, bool, bool, bool),
        /// The same, after a wait.
        After(u64, &'static str, bool),
        Code(u16),
        /// Never answers.
        Hold,
    }

    /// (when, query, sign-in) of each request, and (when, what) of each check.
    #[derive(Default)]
    struct Seen {
        requests: Mutex<Vec<(Instant, String, String)>>,
        checks: Mutex<Vec<(Instant, String)>>,
    }

    impl Seen {
        fn count(&self, what: &str) -> usize {
            self.checks.lock().unwrap().iter().filter(|(_, w)| w == what).count()
        }
        fn asked(&self) -> Vec<(Instant, String, String)> {
            self.requests.lock().unwrap().clone()
        }
    }

    struct Rig {
        seen: Arc<Seen>,
        client: Arc<Mutex<Option<Client>>>,
        server: SyncServer,
    }

    /// Listens to a stand-in server that gives these answers in turn, then holds every request.
    fn rig(says: Vec<Say>) -> Rig {
        rig_at(says, pace())
    }

    fn rig_at(says: Vec<Say>, pace: Pace) -> Rig {
        let http = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = http.server_addr().to_ip().unwrap();
        assert!(addr.port() >= 10000, "{addr}");
        let seen = Arc::new(Seen::default());
        let log = seen.clone();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            let mut says = says.into_iter();
            for request in http.incoming_requests() {
                let auth = request.headers().iter().find(|h| h.field.equiv("authorization")).map(|h| h.value.to_string()).unwrap_or_default();
                log.requests.lock().unwrap().push((Instant::now(), request.url().to_string(), auth));
                let (code, body) = match says.next().unwrap_or(Say::Hold) {
                    Say::News(m, l, t, r) => (200, format!(r#"{{"marker":"{m}","library":{l},"teams":{t},"releases":{r}}}"#)),
                    Say::After(ms, m, l) => {
                        std::thread::sleep(ms as u32 * MS);
                        (200, format!(r#"{{"marker":"{m}","library":{l},"teams":false,"releases":false}}"#))
                    }
                    Say::Code(c) => (c, r#"{"error":"no"}"#.into()),
                    Say::Hold => {
                        held.push(request);
                        continue;
                    }
                };
                let _ = request.respond(tiny_http::Response::from_string(body).with_status_code(code));
            }
        });
        let server = SyncServer::for_updates(&format!("http://{addr}"));
        let client = Arc::new(Mutex::new(Some(Client::to(server.clone(), Some("one")))));
        let note = |what: &'static str| {
            let seen = seen.clone();
            move || seen.checks.lock().unwrap().push((Instant::now(), what.into()))
        };
        let (c, s) = (client.clone(), seen.clone());
        let hooks = Hooks {
            client: Box::new(move || c.lock().unwrap().clone()),
            library: Box::new(note("library")),
            teams: Box::new(note("teams")),
            release: Box::new(move |server| s.checks.lock().unwrap().push((Instant::now(), format!("release {}", server.saved())))),
        };
        run(hooks, pace);
        Rig { seen, client, server }
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            // Long, so a slow computer has time. It only ends a test that is stuck.
            assert!(start.elapsed() < Duration::from_secs(60), "{what}");
            std::thread::sleep(5 * MS);
        }
    }

    #[test]
    fn news_runs_the_matching_check_and_the_marker_goes_back() {
        let r = rig(vec![Say::News("m 1&x", true, true, true), Say::News("m2", false, true, false)]);
        until("three requests", || r.seen.asked().len() == 3);
        until("the second team check", || r.seen.count("teams") == 2);
        let asked = r.seen.asked();
        assert_eq!(asked[0].1, "/v1/wait?seconds=1", "no marker the first time");
        assert_eq!(asked[0].2, "Bearer one");
        assert_eq!(asked[1].1, "/v1/wait?seconds=1&since=m+1%26x");
        assert_eq!(asked[2].1, "/v1/wait?seconds=1&since=m2");
        assert_eq!(r.seen.count("library"), 1);
        assert_eq!(r.seen.count(&format!("release {}", r.server.name().saved())), 0, "the check at launch covers the first answer");
    }

    #[test]
    fn a_release_after_the_first_answer_is_checked_once() {
        let r = rig(vec![Say::News("1", true, true, true), Say::News("2", false, false, true), Say::News("3", false, false, true)]);
        let what = format!("release {}", r.server.name().saved());
        until("a check", || r.seen.count(&what) > 0);
        std::thread::sleep(150 * MS);
        assert!(r.seen.count(&what) <= 2, "two signals never mean more than two checks");
    }

    #[test]
    fn many_signals_become_few_checks_and_the_last_one_counts() {
        let mut says = vec![Say::News("0", true, true, true)];
        says.extend(vec![Say::After(20, "n", true); 20]);
        let r = rig(says);
        until("all the answers", || r.seen.asked().len() == 22);
        // The last answer came 20 ms after its request.
        let last = r.seen.asked()[20].0 + 20 * MS;
        until("a check after the last signal", || r.seen.checks.lock().unwrap().iter().any(|(t, w)| w == "library" && *t >= last));
        let checks = r.seen.checks.lock().unwrap().iter().filter(|(_, w)| w == "library").map(|(t, _)| *t).collect::<Vec<_>>();
        assert!(checks.windows(2).all(|w| w[1] - w[0] >= pace().apart), "never closer than the limit");
        // How many fit depends on how fast the computer is, so only the gap between them is certain.
        assert!(checks.len() >= 2, "one at the start and one after the last signal");
    }

    #[test]
    fn a_quiet_answer_after_the_full_wait_asks_again_at_once_but_an_early_one_waits() {
        let pace = Pace { retry: 800 * MS, ..pace() };
        let r = rig_at(vec![Say::After(1000, "1", false), Say::News("2", false, false, false)], pace.clone());
        until("three requests", || r.seen.asked().len() == 3);
        let t: Vec<Instant> = r.seen.asked().iter().map(|a| a.0).collect();
        assert!(t[1] - t[0] < 1700 * MS, "asked again at once: {:?}", t[1] - t[0]);
        assert!(t[2] - t[1] >= pace.retry, "{:?}", t[2] - t[1]);
        assert_eq!(r.seen.count("library"), 0);
    }

    #[test]
    fn problems_are_tried_again_more_and_more_slowly() {
        let r = rig(vec![Say::Code(503), Say::Code(500), Say::Code(502), Say::Code(503), Say::News("1", true, false, false), Say::Code(503)]);
        until("seven requests", || r.seen.asked().len() == 7);
        let t: Vec<Instant> = r.seen.asked().iter().map(|a| a.0).collect();
        for (i, least) in [100, 200, 400, 400].into_iter().enumerate() {
            assert!(t[i + 1] - t[i] >= least * MS, "wait {i}: {:?}", t[i + 1] - t[i]);
        }
        assert!(t[6] - t[5] < 300 * MS, "an answer starts the waits over: {:?}", t[6] - t[5]);
        assert_eq!(r.seen.count("library"), 1);
    }

    #[test]
    fn a_refused_sign_in_stops_until_someone_signs_in_again() {
        let r = rig(vec![Say::Code(401), Say::News("1", true, true, true)]);
        until("the ordinary sync is asked to look", || r.seen.count("library") == 1);
        std::thread::sleep(600 * MS);
        assert_eq!(r.seen.asked().len(), 1);
        *r.client.lock().unwrap() = Some(Client::to(r.server.clone(), Some("two")));
        until("listening again", || r.seen.asked().len() >= 2);
        assert_eq!(r.seen.asked()[1].2, "Bearer two");
    }

    #[test]
    fn an_older_server_is_left_alone() {
        let r = rig(vec![Say::Code(404)]);
        until("one request", || r.seen.asked().len() == 1);
        std::thread::sleep(700 * MS);
        assert_eq!(r.seen.asked().len(), 1);
        assert!(r.seen.checks.lock().unwrap().is_empty());
    }

    #[test]
    fn changing_accounts_doesnt_wait_for_a_held_request() {
        let r = rig(vec![Say::News("1", true, false, false), Say::After(500, "late", true), Say::Hold]);
        until("the second request", || r.seen.asked().len() == 2);
        let changed = Instant::now();
        *r.client.lock().unwrap() = None;
        std::thread::sleep(50 * MS);
        *r.client.lock().unwrap() = Some(Client::to(r.server.clone(), Some("two")));
        // The stand-in answers one request at a time, so this one is seen once the late answer is out.
        until("the new sign-in's request", || r.seen.asked().len() == 3);
        assert!(changed.elapsed() < Duration::from_secs(1));
        let asked = r.seen.asked();
        assert_eq!((asked[2].1.as_str(), asked[2].2.as_str()), ("/v1/wait?seconds=1", "Bearer two"), "no marker from the earlier sign-in");
        std::thread::sleep(400 * MS);
        assert_eq!(r.seen.count("library"), 1, "the late answer is ignored");
    }

    #[test]
    fn no_connection_is_not_an_answer() {
        let gone = tiny_http::Server::http("127.0.0.1:0").unwrap().server_addr().to_ip().unwrap();
        assert_eq!(Client::to(SyncServer::for_updates(&format!("http://{gone}")), Some("t")).wait(None, Duration::from_secs(1)), Waited::Failed);
    }

    /// The server is reached another way: the held request is left behind, with no news missed or told twice.
    #[test]
    fn a_new_way_to_the_server_cuts_a_held_request_short() {
        use crate::syncserver::{Found, LocalName, ServerName, Way};
        let server = crate::standin::StandIn::new();
        let local = Way::Local(server.local(), server.key);
        let used = SyncServer::in_use(ServerName::Local(LocalName { id: server.id.clone(), key: server.key }), Some(local.clone()), false, Arc::default());
        let route = used.route().clone();
        let client = Client::to(used, Some("one"));
        let library = Arc::new(Mutex::new(0));
        let count = library.clone();
        run(Hooks { client: Box::new(move || Some(client.clone())), library: Box::new(move || *count.lock().unwrap() += 1), teams: Box::new(|| {}), release: Box::new(|_| {}) }, pace());
        for (n, (way, asked)) in [(local.clone(), "local"), (Way::Web(server.web()), "web"), (local, "local")].into_iter().enumerate() {
            let moved = Instant::now();
            route.found(&route.now(), Found { way: Some(way), ..Default::default() });
            let held = format!("{asked} GET /v1/wait?seconds=1&since=1");
            until("a held request", || server.seen().last() == Some(&held) && server.count("since=1") == n + 1);
            assert!(moved.elapsed() < Duration::from_secs(1), "{:?}", moved.elapsed());
            until("a check, for what was missed on the way", || *library.lock().unwrap() == n + 1);
        }
        assert_eq!(server.seen().iter().filter(|s| !s.contains("since=")).count(), 1, "the marker is kept");
    }
}
