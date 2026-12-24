//! Phones allowed to control the show from the browser Remote. A phone enters the PIN, then the operator allows it
//! on the computer; it gets a long-lived cookie and stays allowed until it is removed in Settings → Remote.
//! Apps (Bitfocus Companion, Stream Deck, other Church Show computers) aren't browsers and stay PIN-only.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The cookie an allowed phone carries.
pub const COOKIE: &str = "cs_phone";
/// How long the cookie lasts: until the phone is removed (ten years).
pub const COOKIE_LIFE: u64 = 10 * 365 * 24 * 3600;
/// How long a question waits for the operator.
const WAIT: Duration = Duration::from_secs(120);
/// Questions open at once (each comes from a phone that knew the PIN).
const MAX_WAITING: usize = 3;
/// `last_used` is saved at most this often, not on every tap.
const TOUCH_EVERY: i64 = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phone {
    /// Short id for removing it.
    pub id: String,
    /// SHA-256 of the cookie (the cookie itself isn't stored).
    key: String,
    pub name: String,
    pub added: i64,
    pub last_used: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Waiting,
    /// Allowed: the cookie value, given once.
    Allowed(String),
    Denied,
    /// Unknown or ran out.
    Gone,
}

/// What became of a phone's request to control the show.
#[derive(Debug, PartialEq)]
pub enum Asked {
    /// A new question: ask the operator about `label` ("iPhone · 192.168.1.40").
    New { id: String, label: String },
    /// This phone is already waiting on this question.
    Again(String),
    /// Too many phones are waiting.
    Full,
    /// The operator said no to this phone a moment ago.
    TooSoon,
}

/// After Don't Allow, the same address can't ask again for this long (no question after question mid-service).
const COOLDOWN: Duration = Duration::from_secs(60);

struct Question {
    label: String,
    ip: IpAddr,
    since: Instant,
    state: Answer,
}

pub struct Phones {
    path: Option<PathBuf>,
    list: Vec<Phone>,
    waiting: HashMap<String, Question>,
    denied: HashMap<IpAddr, Instant>,
}

fn hash(token: &str) -> String {
    churchshow::library::hex(ring::digest::digest(&ring::digest::SHA256, token.as_bytes()).as_ref())
}

impl Phones {
    /// The list saved at `path` (none: kept in memory only, for tests).
    pub fn load(path: Option<PathBuf>) -> Phones {
        let list = path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Phones { path, list, waiting: HashMap::new(), denied: HashMap::new() }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let saved = serde_json::to_vec_pretty(&self.list).map_err(anyhow::Error::from).and_then(|bytes| churchshow::safewrite::write(path, &bytes).map_err(anyhow::Error::from));
        if let Err(e) = saved {
            eprintln!("remote: can't save the allowed phones: {e}");
        }
    }

    /// Questions and refusals that ran out go.
    fn expire(&mut self) {
        let at = Instant::now();
        self.waiting.retain(|_, q| at.duration_since(q.since) < WAIT);
        self.denied.retain(|_, when| at.duration_since(*when) < COOLDOWN);
    }

    pub fn list(&self) -> &[Phone] {
        &self.list
    }

    /// True if `token` (a cookie) belongs to an allowed phone; notes when it was last used.
    pub fn allowed(&mut self, token: &str) -> bool {
        // The stored value is a hash, so comparing it plainly gives nothing away.
        let key = hash(token);
        let Some(phone) = self.list.iter_mut().find(|p| p.key == key) else { return false };
        let t = churchshow::platform::unix_now();
        if t - phone.last_used >= TOUCH_EVERY {
            phone.last_used = t;
            self.save();
        }
        true
    }

    /// A phone (that entered the right PIN) asks to control the show.
    pub fn ask(&mut self, name: &str, ip: IpAddr) -> Asked {
        self.expire();
        if self.denied.contains_key(&ip) {
            return Asked::TooSoon;
        }
        if let Some((id, _)) = self.waiting.iter().find(|(_, q)| q.ip == ip && q.state == Answer::Waiting) {
            return Asked::Again(id.clone());
        }
        if self.waiting.values().filter(|q| q.state == Answer::Waiting).count() >= MAX_WAITING {
            return Asked::Full;
        }
        let id = crate::remote::random_hex(16);
        let label = format!("{name} · {ip}");
        self.waiting.insert(id.clone(), Question { label: label.clone(), ip, since: Instant::now(), state: Answer::Waiting });
        Asked::New { id, label }
    }

    /// The operator's answer. False if the question is no longer open (answered, or ran out).
    pub fn answer(&mut self, id: &str, allow: bool) -> bool {
        self.expire();
        let Some(q) = self.waiting.get_mut(id).filter(|q| q.state == Answer::Waiting) else { return false };
        if !allow {
            q.state = Answer::Denied;
            q.since = Instant::now();
            self.denied.insert(q.ip, Instant::now());
            return true;
        }
        let token = crate::remote::random_hex(32);
        let t = churchshow::platform::unix_now();
        q.state = Answer::Allowed(token.clone());
        // The phone has the full wait from now to pick up its answer (a dropped reply can be asked for again).
        q.since = Instant::now();
        let name = q.label.clone();
        self.list.push(Phone { id: crate::remote::random_hex(4), key: hash(&token), name, added: t, last_used: t });
        self.save();
        true
    }

    /// What the phone sees while it waits. The answer can be read again until the wait runs out, so a reply
    /// lost to a Wi-Fi blip isn't a phone allowed without its cookie (only the phone knows its wait id).
    pub fn poll(&mut self, id: &str) -> Answer {
        self.expire();
        self.waiting.get(id).map_or(Answer::Gone, |q| q.state.clone())
    }

    pub fn remove(&mut self, id: &str) {
        self.list.retain(|p| p.id != id);
        self.save();
    }

    pub fn remove_all(&mut self) {
        self.list.clear();
        self.save();
    }
}

static PHONES: Mutex<Option<Phones>> = Mutex::new(None);

/// The allowed phones of this computer (saved next to the settings).
pub fn with<R>(f: impl FnOnce(&mut Phones) -> R) -> R {
    let mut guard = PHONES.lock().unwrap_or_else(|e| e.into_inner());
    let phones = guard.get_or_insert_with(|| Phones::load(Some(crate::settings::path().with_file_name("remote-phones.json"))));
    f(phones)
}

/// A browser's name for the phone, as the Remote page sends it: short and printable.
pub fn clean_name(name: Option<&str>) -> String {
    let name: String = name.unwrap_or_default().chars().filter(|c| !c.is_control()).take(40).collect();
    let name = name.trim();
    if name.is_empty() { "A phone".into() } else { name.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 168, 1, n])
    }

    #[test]
    fn an_allowed_phone_gets_a_cookie_that_works_until_removed() {
        let mut p = Phones::load(None);
        let Asked::New { id, label } = p.ask("iPhone", ip(40)) else { panic!("not asked") };
        assert_eq!(label, "iPhone · 192.168.1.40");
        assert_eq!(p.poll(&id), Answer::Waiting);
        assert!(p.answer(&id, true));
        let Answer::Allowed(token) = p.poll(&id) else { panic!("not allowed") };
        // Asked again (the first reply was lost): the same cookie.
        assert_eq!(p.poll(&id), Answer::Allowed(token.clone()));
        assert!(p.allowed(&token));
        assert!(!p.allowed("someone-else"));
        assert_eq!(p.list().len(), 1);
        assert_eq!(p.list()[0].name, "iPhone · 192.168.1.40");
        let phone = p.list()[0].id.clone();
        p.remove(&phone);
        assert!(!p.allowed(&token));
    }

    #[test]
    fn a_phone_that_isnt_allowed_is_told_so() {
        let mut p = Phones::load(None);
        let Asked::New { id, .. } = p.ask("Android phone", ip(41)) else { panic!() };
        assert!(p.answer(&id, false));
        assert_eq!(p.poll(&id), Answer::Denied);
        assert!(p.list().is_empty());
        // Answered questions can't be answered again.
        assert!(!p.answer(&id, true));
        // It can't ask again straight away (no question after question mid-service); other phones can.
        assert_eq!(p.ask("Android phone", ip(41)), Asked::TooSoon);
        assert!(matches!(p.ask("iPhone", ip(42)), Asked::New { .. }));
    }

    #[test]
    fn a_waiting_phone_asks_once_and_only_a_few_wait_at_once() {
        let mut p = Phones::load(None);
        let Asked::New { id: first, .. } = p.ask("iPhone", ip(1)) else { panic!() };
        assert_eq!(p.ask("iPhone", ip(1)), Asked::Again(first));
        assert!(matches!(p.ask("iPhone", ip(2)), Asked::New { .. }));
        assert!(matches!(p.ask("iPhone", ip(3)), Asked::New { .. }));
        assert_eq!(p.ask("iPhone", ip(4)), Asked::Full);
    }

    #[test]
    fn allowed_phones_are_saved_without_their_cookie() {
        let dir = std::env::temp_dir().join(format!("cs-phones-{}", crate::remote::random_hex(4)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("remote-phones.json");
        let mut p = Phones::load(Some(path.clone()));
        let Asked::New { id, .. } = p.ask("iPad", ip(9)) else { panic!() };
        p.answer(&id, true);
        let Answer::Allowed(token) = p.poll(&id) else { panic!() };
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains(&token));
        let mut again = Phones::load(Some(path.clone()));
        assert!(again.allowed(&token));
        again.remove_all();
        assert!(!Phones::load(Some(path)).allowed(&token));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_are_short_and_printable() {
        assert_eq!(clean_name(Some("iPhone\r\nX")), "iPhoneX");
        assert_eq!(clean_name(None), "A phone");
        assert_eq!(clean_name(Some(&"a".repeat(80))).len(), 40);
    }
}
