//! Trivia the church keeps (trivia.json, the same on every computer through library sync,
//! item `trivia/store`): its own questions, and the questions used lately (so new trivia
//! doesn't repeat them).

use crate::librarysync::{hash, Item, Kind};
use crate::sync_client::Client;
use anyhow::Result;
use churchshow::library::Library;
use churchshow::trivia::Custom;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// How many recent questions are remembered.
const RECENT: usize = 50;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Store {
    pub custom: Vec<Custom>,
    pub recent: Vec<String>,
}

fn path() -> PathBuf {
    churchshow::platform::app_dir().join("trivia.json")
}

/// Told when the store changes here (library sync).
pub static CHANGED: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Keeps a store within its limits (from this computer or another).
fn tidy(mut s: Store) -> Store {
    s.custom.retain(|c| !c.id.is_empty() && !c.question.trim().is_empty() && !c.answer.trim().is_empty());
    s.custom.truncate(500);
    for c in &mut s.custom {
        c.question = c.question.chars().take(300).collect();
        c.answer = c.answer.chars().take(120).collect();
        c.wrong.truncate(3);
        for w in &mut c.wrong {
            *w = w.chars().take(120).collect();
        }
    }
    let n = s.recent.len();
    if n > RECENT {
        s.recent.drain(..n - RECENT);
    }
    s
}

pub fn read() -> Store {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).map(tidy).unwrap_or_default()
}

fn write_quiet(s: &Store) -> Result<()> {
    crate::project::write_json(&path(), &serde_json::to_value(s)?)
}

/// Saves the store (and syncs it).
pub fn write(s: &Store) -> Result<()> {
    write_quiet(&tidy(s.clone()))?;
    if let Some(f) = CHANGED.get() {
        f();
    }
    Ok(())
}

/// New trivia used these questions: they're left out of the next few.
pub fn used(keys: &[String]) {
    let mut s = read();
    s.recent.retain(|k| !keys.contains(k));
    s.recent.extend(keys.iter().cloned());
    let _ = write(&s);
}

/// The library sync item.
pub struct TriviaStore;

const ID: &str = "store";

impl Kind for TriviaStore {
    fn name(&self) -> &'static str {
        "trivia"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        if !path().exists() {
            return Ok(BTreeMap::new());
        }
        let body = serde_json::to_value(read())?;
        Ok(BTreeMap::from([(ID.to_string(), Item { name: "Trivia".into(), hash: hash(&body), body, files: BTreeMap::new() })]))
    }

    fn apply(&self, _lib: &Library, _client: &Client, id: &str, body: &Value) -> Result<Item> {
        anyhow::ensure!(id == ID, "the server sent an unknown trivia item");
        let s = tidy(serde_json::from_value(body.clone()).unwrap_or_default());
        write_quiet(&s)?;
        let body = serde_json::to_value(&s)?;
        Ok(Item { name: "Trivia".into(), hash: hash(&body), body, files: BTreeMap::new() })
    }

    fn remove(&self, _lib: &Library, _id: &str) -> Result<()> {
        let _ = std::fs::remove_file(path());
        Ok(())
    }

    /// Changed on two computers: the server's wins.
    fn keep_copies(&self) -> bool {
        false
    }

    fn copy(&self, body: &Value, _id: &str, _device: &str) -> Value {
        body.clone()
    }
}
