//! The servers this computer knows: servers.json in the settings folder. It's apart from settings.json
//! because a version before 0.91.0 leaves out what it doesn't know when it saves its settings.
//!
//! There are two kinds of entry, and each has one root of trust that never changes. It's in the name:
//! - A web entry is a Web Address that a person typed. Its extra is a key with local addresses. The only way
//!   to get one is a proof for that address (`Proven`).
//! - A local entry is a key that a person confirmed by its Server Code. Its extra is a Web Address, and
//!   `connection` asks for a proof each time before using it.
//!
//! Entries are never joined, renamed or matched to each other. The same server added both ways is two.

use crate::localserver::{usable, Met, Proven, ServerId, ServerKey, MAX_ADDRESSES};
use crate::syncserver::{LocalName, ServerName, WebName};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Mutex;

/// Where a server may be on the local network. An address proves nothing: the server there must have the key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Places {
    /// The last one that worked first.
    list: Vec<SocketAddr>,
    /// This computer has used the server on the local network.
    reached: bool,
}

impl Places {
    pub fn list(&self) -> &[SocketAddr] {
        &self.list
    }

    pub fn reached(&self) -> bool {
        self.reached
    }

    /// The server's key answered here.
    fn worked(&mut self, at: SocketAddr) {
        self.list.retain(|a| *a != at);
        self.list.insert(0, at);
        self.list.truncate(MAX_ADDRESSES);
        self.reached = true;
    }

    /// The addresses the server gives. The one that worked last stays, also when the server doesn't list it:
    /// in Docker it can't know.
    fn given(&mut self, given: &[SocketAddr]) {
        self.list.truncate(self.reached as usize);
        for at in given.iter().filter(|at| usable(**at)).take(MAX_ADDRESSES) {
            if !self.list.contains(at) {
                self.list.push(*at);
            }
        }
    }
}

/// The local side of a server that's known by its Web Address.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Near {
    key: ServerKey,
    /// Only for finding where the server is heard.
    pub id: ServerId,
    pub places: Places,
}

impl Near {
    pub fn key(&self) -> ServerKey {
        self.key
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebEntry {
    name: WebName,
    /// What its admins call it: only to show.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    near: Option<Near>,
}

impl WebEntry {
    pub fn near(&self) -> Option<&Near> {
        self.near.as_ref()
    }

    /// The server at the typed address proved this key for it.
    pub fn proved(&mut self, proven: Proven, id: ServerId, given: &[SocketAddr]) {
        let mut places = self.near.take().filter(|n| n.key == proven.key()).map(|n| n.places).unwrap_or_default();
        places.given(given);
        self.near = Some(Near { key: proven.key(), id, places });
    }

    /// The server at the typed address proved nothing, or there's a new sign-in: there's no local way.
    pub fn no_longer_near(&mut self) {
        self.near = None;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocalEntry {
    /// The name has the key.
    name: LocalName,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub places: Places,
    /// The Web Address the server says it has.
    #[serde(default)]
    web: Option<String>,
}

impl LocalEntry {
    pub fn web(&self) -> Option<&str> {
        self.web.as_deref()
    }

    /// What the server with the confirmed key says about itself. Without a Web Address, an earlier one is
    /// forgotten.
    pub fn says(&mut self, title: String, given: &[SocketAddr], web: Option<String>) {
        (self.title, self.web) = (title, web);
        self.places.given(given);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Entries {
    web: Vec<WebEntry>,
    local: Vec<LocalEntry>,
}

pub struct Known {
    file: PathBuf,
    entries: Mutex<Entries>,
}

impl Known {
    pub fn read(file: PathBuf) -> Known {
        let entries = std::fs::read(&file).ok().and_then(|b| match serde_json::from_slice(&b) {
            Ok(entries) => Some(entries),
            Err(e) => {
                let kept = churchshow::safewrite::keep_damaged(&file);
                eprintln!("warning: the known servers couldn't be read ({e}); a copy is kept at {kept:?}");
                None
            }
        });
        Known { file, entries: Mutex::new(entries.unwrap_or_default()) }
    }

    fn change(&self, change: impl FnOnce(&mut Entries)) {
        let mut entries = self.entries.lock().unwrap();
        let before = entries.clone();
        change(&mut entries);
        if *entries == before {
            return;
        }
        let saved = serde_json::to_vec_pretty(&*entries).map_err(anyhow::Error::from).and_then(|b| Ok(churchshow::safewrite::write(&self.file, &b)?));
        if let Err(e) = saved {
            eprintln!("warning: the known servers weren't saved: {e}");
        }
    }

    pub fn web(&self, name: &WebName) -> Option<WebEntry> {
        self.entries.lock().unwrap().web.iter().find(|e| e.name == *name).cloned()
    }

    pub fn local(&self, name: &LocalName) -> Option<LocalEntry> {
        self.entries.lock().unwrap().local.iter().find(|e| e.name == *name).cloned()
    }

    /// Changes the entry of a typed Web Address, which is made the first time.
    pub fn change_web(&self, name: &WebName, change: impl FnOnce(&mut WebEntry)) {
        self.change(|entries| {
            let at = entries.web.iter().position(|e| e.name == *name).unwrap_or_else(|| {
                entries.web.push(WebEntry { name: name.clone(), title: String::new(), near: None });
                entries.web.len() - 1
            });
            change(&mut entries.web[at]);
        });
    }

    /// Changes the entry of a confirmed key, if there is one: only `confirmed` makes them.
    pub fn change_local(&self, name: &LocalName, change: impl FnOnce(&mut LocalEntry)) {
        self.change(|entries| {
            if let Some(e) = entries.local.iter_mut().find(|e| e.name == *name) {
                change(e);
            }
        });
    }

    /// A person said that this server's code matches.
    pub fn confirmed(&self, met: &Met) -> LocalName {
        let name = met.name();
        self.change(|entries| {
            if !entries.local.iter().any(|e| e.name == name) {
                entries.local.push(LocalEntry { name: name.clone(), title: met.title.clone(), places: Places::default(), web: None });
            }
        });
        name
    }

    /// The key of the server with this name answered at this address.
    pub fn worked(&self, name: &ServerName, at: SocketAddr) {
        match name {
            ServerName::Web(name) => self.change_web(name, |e| {
                if let Some(near) = &mut e.near {
                    near.places.worked(at);
                }
            }),
            ServerName::Local(name) => self.change_local(name, |e| e.places.worked(at)),
        }
    }

    /// A person removed the server. Added again, its code is compared again.
    pub fn forget(&self, name: &ServerName) {
        self.change(|entries| match name {
            ServerName::Web(name) => entries.web.retain(|e| e.name != *name),
            ServerName::Local(name) => entries.local.retain(|e| e.name != *name),
        });
    }

    /// Whether some server was used at this address before.
    pub fn reached_at(&self, at: SocketAddr) -> bool {
        let entries = self.entries.lock().unwrap();
        let mut all = entries.web.iter().filter_map(|e| e.near.as_ref()).map(|n| &n.places).chain(entries.local.iter().map(|e| &e.places));
        all.any(|p| p.reached && p.list.contains(&at))
    }
}
