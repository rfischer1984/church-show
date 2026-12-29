//! The sync servers this computer knows, and how it reaches the one it uses.
//!
//! What it knows is in servers.json in the settings folder, apart from settings.json: a version
//! before 0.91.0 leaves out what it doesn't know when it saves its settings, and a lost key would
//! have to be compared again.

use crate::localserver::{self, Listening, Met, ServerId, ServerKey};
use crate::syncserver::{ServerName, SyncServer, Way};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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
}

/// The server in use, as Settings shows it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shown {
    /// The server's own name, or its address if it has none.
    pub title: String,
    pub address: String,
}

pub struct Connection {
    file: PathBuf,
    pub nearby: Arc<Listening>,
    known: Mutex<Vec<Known>>,
    current: Mutex<Option<SyncServer>>,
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
        Connection { file, nearby, known: Mutex::new(known.unwrap_or_default()), current: Mutex::default() }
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
        *self.current.lock().unwrap() = name.and_then(|name| Some(SyncServer::new(name.clone(), self.way(name)?)));
    }

    fn way(&self, name: &ServerName) -> Option<Way> {
        if let Some(address) = name.web() {
            return Some(Way::Web(address.to_string()));
        }
        let known = self.find(|k| k.name == *name)?;
        Some(Way::Local(*known.local.first()?, known.key?))
    }

    /// The server in use.
    pub fn server(&self) -> Option<SyncServer> {
        self.current.lock().unwrap().clone()
    }

    pub fn shown(&self, name: &ServerName) -> Shown {
        let known = self.find(|k| k.name == *name);
        let address = match name.web() {
            Some(web) => web.to_string(),
            None => known.as_ref().and_then(|k| k.local.first()).map(SocketAddr::to_string).unwrap_or_default(),
        };
        let title = known.map(|k| k.title).filter(|t| !t.is_empty());
        Shown { title: title.unwrap_or_else(|| if address.is_empty() { "Your sync server".into() } else { address.clone() }), address }
    }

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
                known.push(Known { id: met.id.clone(), name: name.clone(), title: String::new(), key: None, local: Vec::new() });
                known.len() - 1
            });
            let k = &mut known[at];
            k.key = Some(met.key);
            k.title = met.title.clone();
            k.local.retain(|a| *a != met.at);
            k.local.insert(0, met.at);
            k.local.truncate(localserver::MAX_ADDRESSES);
            name = k.name.clone();
        });
        name
    }
}
