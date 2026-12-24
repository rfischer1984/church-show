//! Saved trivia games (trivia-games.json): named trivia, kept in the Library's Trivia folder and
//! added to services as a copy. Library sync keeps them the same on every computer, one item
//! per game (kind "triviagame"), so versions that don't know them leave them alone.

use crate::deck::TriviaSpec;
use crate::librarysync::{hash, Item, Kind};
use crate::sync_client::Client;
use anyhow::Result;
use churchshow::library::Library;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The most games kept, and the longest name.
const MAX: usize = 500;
const NAME: usize = 80;

#[derive(Clone, Serialize, Deserialize)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub spec: TriviaSpec,
}

impl Game {
    /// What a service gets: its own copy of the game.
    pub fn src(&self) -> String {
        format!("trivia:{}", serde_json::to_string(&self.spec).unwrap_or_default())
    }
}

fn path() -> PathBuf {
    churchshow::platform::app_dir().join("trivia-games.json")
}

/// Told when the games change here (library sync).
pub static CHANGED: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

/// Games in name order.
pub fn read() -> Vec<Game> {
    read_from(&path())
}

fn read_from(file: &Path) -> Vec<Game> {
    let mut games: Vec<Game> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    games.sort_by_key(|g| g.name.to_lowercase());
    games
}

pub fn get(id: &str) -> Option<Game> {
    read().into_iter().find(|g| g.id == id)
}

fn write_to(file: &Path, games: &[Game]) -> Result<()> {
    crate::project::write_json(file, &serde_json::to_value(games)?)
}

fn changed() {
    if let Some(f) = CHANGED.get() {
        f();
    }
}

/// A plain name: trimmed, at most 80 characters.
fn clean_name(name: &str) -> Result<String> {
    let name: String = name.trim().chars().take(NAME).collect();
    anyhow::ensure!(!name.is_empty(), "Give the game a name.");
    Ok(name)
}

/// Adds a game or replaces the one with its id (and syncs it).
pub fn save(game: Game) -> Result<Game> {
    let game = save_in(&path(), game)?;
    changed();
    Ok(game)
}

fn save_in(file: &Path, mut game: Game) -> Result<Game> {
    game.name = clean_name(&game.name)?;
    let mut games = read_from(file);
    match games.iter_mut().find(|g| g.id == game.id) {
        Some(g) => *g = game.clone(),
        None => {
            anyhow::ensure!(games.len() < MAX, "You have {MAX} trivia games. Delete one to save another.");
            games.push(game.clone());
        }
    }
    write_to(file, &games)?;
    Ok(game)
}

/// Deletes a game here and on every signed-in computer.
pub fn delete(id: &str) -> Result<()> {
    delete_in(&path(), id)?;
    changed();
    Ok(())
}

fn delete_in(file: &Path, id: &str) -> Result<()> {
    let mut games = read_from(file);
    games.retain(|g| g.id != id);
    write_to(file, &games)
}

/// The sync item's body: what another computer needs.
fn body(g: &Game) -> Value {
    serde_json::json!({ "name": g.name, "spec": g.spec })
}

/// A game from another computer, put in (or replacing the one with its id).
fn apply_in(file: &Path, id: &str, body_in: &Value) -> Result<Game> {
    let spec: TriviaSpec = serde_json::from_value(body_in["spec"].clone())?;
    let name = clean_name(body_in["name"].as_str().unwrap_or_default()).unwrap_or_else(|_| "Trivia".into());
    let game = Game { id: id.into(), name, spec };
    let mut games = read_from(file);
    games.retain(|g| g.id != id);
    games.push(game.clone());
    write_to(file, &games)?;
    Ok(game)
}

/// A copy saved under a new name ("Kids Trivia copy").
pub fn duplicate(id: &str) -> Result<Game> {
    let g = get(id).ok_or_else(|| anyhow::anyhow!("That game was deleted."))?;
    save(Game { id: churchshow::doc::new_id(), name: format!("{} copy", g.name), spec: g.spec })
}

/// The library sync items: one per game.
pub struct TriviaGames;

impl Kind for TriviaGames {
    fn name(&self) -> &'static str {
        "triviagame"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        Ok(read()
            .into_iter()
            .map(|g| {
                let body = body(&g);
                (g.id, Item { name: g.name, hash: hash(&body), body, files: BTreeMap::new() })
            })
            .collect())
    }

    fn apply(&self, _lib: &Library, _client: &Client, id: &str, body_in: &Value) -> Result<Item> {
        let g = apply_in(&path(), id, body_in)?;
        let body = body(&g);
        Ok(Item { name: g.name, hash: hash(&body), body, files: BTreeMap::new() })
    }

    fn remove(&self, _lib: &Library, id: &str) -> Result<()> {
        delete_in(&path(), id)
    }

    fn copy(&self, body: &Value, _id: &str, device: &str) -> Value {
        let mut b = body.clone();
        b["name"] = format!("{} ({device})", body["name"].as_str().unwrap_or("Trivia")).into();
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> PathBuf {
        let d = std::env::temp_dir().join(format!("cs-trivia-games-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("trivia-games.json")
    }

    fn game(id: &str, name: &str) -> Game {
        Game { id: id.into(), name: name.into(), spec: TriviaSpec::new("KJV") }
    }

    #[test]
    fn games_are_saved_renamed_and_deleted_by_id() {
        let f = file();
        save_in(&f, game("b", "  Youth Night  ")).unwrap();
        save_in(&f, game("a", "Easter")).unwrap();
        assert_eq!(read_from(&f).iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Easter", "Youth Night"]);
        // Saving the same id replaces it.
        save_in(&f, game("a", "Easter Sunday")).unwrap();
        assert_eq!(read_from(&f).len(), 2);
        assert!(save_in(&f, game("c", "   ")).is_err());
        delete_in(&f, "b").unwrap();
        assert_eq!(read_from(&f).iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn a_game_from_another_computer_keeps_its_settings_and_questions() {
        let (here, there) = (file(), file());
        let mut g = game("x", "Kids");
        g.spec.kids = true;
        g.spec.count = 7;
        g.spec.keys = vec!["q1".into(), "q2".into()];
        save_in(&here, g.clone()).unwrap();
        let got = apply_in(&there, "x", &body(&g)).unwrap();
        assert_eq!((got.name.as_str(), got.spec.kids, got.spec.count), ("Kids", true, 7));
        assert_eq!(got.spec.keys, ["q1", "q2"]);
        // Both computers now hash the game the same, so it isn't sent back and forth.
        assert_eq!(hash(&body(&got)), hash(&body(&g)));
        // A service gets a copy: the trivia source carries the game's settings.
        assert!(got.src().starts_with("trivia:{"));
    }
}
