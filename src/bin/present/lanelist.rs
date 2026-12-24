//! The lanes a church sets up in Settings → Lanes (see docs/screen-lanes.md, "Custom lanes").
//!
//! Main isn't in the list: every screen shows Main unless a lane it is in is playing. The list
//! (names) is kept in lanes.json and synced (library sync item `lanelist/lanelist`; record ids are shared by
//! every kind, and `lanes` is the starting lanes'); which screens a
//! lane covers is a setting of each computer (`OutputCfg::lane`, `Settings::main_lane`). A lane
//! keeps its id when renamed, so services' items stay with it. Removing a lane only marks it
//! removed: services keep its items hidden, and adding a lane with the same name brings them back.

use crate::librarysync::{hash, Item, Kind};
use crate::oplist::legacy_lane_id;
use crate::settings::Settings;
use crate::sync_client::Client;
use anyhow::Result;
use churchshow::library::Library;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const MAX_NAME: usize = 40;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LaneDef {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// The template (its file) that restyles what this lane shows, unless a service's lane sets its own ("": none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template: String,
    /// Fields from a newer Church Show, kept as they are (so saving or syncing here doesn't drop them).
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[cfg(not(test))]
fn path() -> PathBuf {
    churchshow::platform::app_dir().join("lanes.json")
}

/// Tests never read or write the real list.
#[cfg(test)]
fn path() -> PathBuf {
    std::env::temp_dir().join(format!("church-show-test-lanes-{}.json", std::process::id()))
}

/// Told when the list changes here (library sync).
pub static CHANGED: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

fn parse(v: &Value) -> Vec<LaneDef> {
    v.as_array().into_iter().flatten().filter_map(|x| serde_json::from_value::<LaneDef>(x.clone()).ok()).filter(|d| !d.id.is_empty() && !d.name.trim().is_empty()).collect()
}

/// The list as last read or written, so the many callers (`Settings::screens_here`, some while
/// the settings are locked) don't read the file each time. Only this process writes the file.
static CACHE: std::sync::Mutex<Option<Vec<LaneDef>>> = std::sync::Mutex::new(None);

/// Every lane, removed ones too, in order.
pub fn read_all() -> Vec<LaneDef> {
    let mut cache = CACHE.lock().unwrap();
    if let Some(list) = cache.as_ref() {
        return list.clone();
    }
    // A file that can't be read counts as empty, and is tried again next time; a copy is kept first, so the next save
    // can't lose it.
    let list = read_checked().map_err(|e| {
        let keep = churchshow::safewrite::keep_damaged(&path());
        eprintln!("warning: lanes couldn't be read ({e}); a copy is kept at {}", keep.map(|k| k.display().to_string()).unwrap_or_default());
    }).ok();
    *cache = list.clone();
    list.unwrap_or_default()
}

/// The list as saved; an error when the file is there but can't be read (it is never sent then).
fn read_checked() -> Result<Vec<LaneDef>> {
    match std::fs::read(path()) {
        Ok(b) => Ok(parse(&serde_json::from_slice::<Value>(&b)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

/// Two computers' lists as one: every lane either has, in the server's order and then this
/// computer's own; a lane both have is taken as the server has it.
fn union(here: &[LaneDef], theirs: &[LaneDef]) -> Vec<LaneDef> {
    let mut out = theirs.to_vec();
    out.extend(here.iter().filter(|d| !theirs.iter().any(|t| t.id == d.id)).cloned());
    out
}

/// The lanes in Settings → Lanes (not removed), in order.
pub fn read() -> Vec<LaneDef> {
    read_all().into_iter().filter(|d| !d.removed).collect()
}

fn write_file(list: &[LaneDef]) -> Result<()> {
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(list)?)?;
    *CACHE.lock().unwrap() = Some(list.to_vec());
    Ok(())
}

fn write(list: &[LaneDef]) -> Result<()> {
    write_file(list)?;
    if let Some(f) = CHANGED.get() {
        f();
    }
    Ok(())
}

fn clean_name(name: &str) -> Result<String> {
    let name: String = name.trim().chars().take(MAX_NAME).collect();
    anyhow::ensure!(!name.is_empty(), "Give the lane a name.");
    anyhow::ensure!(!name.eq_ignore_ascii_case("main"), "Main is already a lane. Choose another name.");
    Ok(name)
}

fn taken(list: &[LaneDef], name: &str, except: &str) -> bool {
    list.iter().any(|d| !d.removed && d.id != except && d.name.to_lowercase() == name.to_lowercase())
}

/// A new lane (or a removed one with the same name back, with its items in every service), in `list`
/// (every lane, removed ones too). Settings → Lanes changes a copy and writes it with Save (`save`).
pub fn add_to(list: &mut Vec<LaneDef>, name: &str) -> Result<LaneDef> {
    let name = clean_name(name)?;
    anyhow::ensure!(!taken(list, &name, ""), "There's already a lane called {name}.");
    let def = match list.iter_mut().find(|d| d.removed && d.name.to_lowercase() == name.to_lowercase()) {
        Some(d) => {
            d.removed = false;
            d.name = name;
            d.clone()
        }
        None => {
            let mut id = legacy_lane_id(&name);
            if list.iter().any(|d| d.id == id) {
                id = format!("lane:{}", churchshow::doc::new_id());
            }
            let d = LaneDef { id, name, removed: false, template: String::new(), extra: Default::default() };
            list.push(d.clone());
            d
        }
    };
    Ok(def)
}

fn live_mut<'a>(list: &'a mut [LaneDef], id: &str) -> Result<&'a mut LaneDef> {
    list.iter_mut().find(|d| d.id == id && !d.removed).ok_or_else(|| anyhow::anyhow!("That lane isn't there any more."))
}

pub fn rename_in(list: &mut [LaneDef], id: &str, name: &str) -> Result<()> {
    let name = clean_name(name)?;
    anyhow::ensure!(!taken(list, &name, id), "There's already a lane called {name}.");
    live_mut(list, id)?.name = name;
    Ok(())
}

/// Sets a lane's template ("" = the slides' own look).
pub fn set_template_in(list: &mut [LaneDef], id: &str, path: &str) -> Result<()> {
    live_mut(list, id)?.template = path.to_string();
    Ok(())
}

/// Takes a lane out of Settings → Lanes. Services keep its items, hidden.
pub fn remove_in(list: &mut [LaneDef], id: &str) -> Result<()> {
    live_mut(list, id)?.removed = true;
    Ok(())
}

/// Moves a lane up or down the list (the order of Show's tabs).
pub fn shift_in(list: &mut [LaneDef], id: &str, up: bool) -> Result<()> {
    let live: Vec<usize> = list.iter().enumerate().filter(|(_, d)| !d.removed).map(|(i, _)| i).collect();
    let Some(k) = live.iter().position(|&i| list[i].id == id) else { anyhow::bail!("That lane isn't there any more.") };
    let other = if up { k.checked_sub(1) } else { (k + 1 < live.len()).then_some(k + 1) };
    if let Some(o) = other {
        list.swap(live[k], live[o]);
    }
    Ok(())
}

/// Settings → Lanes' changes (`draft`, edited from `base`, the list when Settings opened) laid onto the list as it
/// is now (`current`: sync may have changed it meanwhile). A lane changed here wins; a lane changed only elsewhere,
/// or added elsewhere, stays as it is now. A new order made here is kept for the lanes it names.
pub fn merge(base: &[LaneDef], draft: &[LaneDef], current: &[LaneDef]) -> Vec<LaneDef> {
    let mut out = current.to_vec();
    for d in draft {
        if base.iter().any(|b| b == d) {
            continue;
        }
        match out.iter_mut().find(|c| c.id == d.id) {
            Some(c) => *c = d.clone(),
            None => out.push(d.clone()),
        }
    }
    let ids = |l: &[LaneDef]| l.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
    if ids(base) != ids(draft) {
        let order = ids(draft);
        out.sort_by_key(|x| order.iter().position(|id| *id == x.id).unwrap_or(usize::MAX));
    }
    out
}

/// Writes the whole list (Save in Settings) when it differs from the one saved.
/// Lanes whose template is the removed one (`same` says so) go back to none. True if any did.
pub fn forget_template(list: &mut [LaneDef], same: impl Fn(&str) -> bool) -> bool {
    let mut changed = false;
    for d in list.iter_mut().filter(|d| !d.template.is_empty() && same(&d.template)) {
        d.template.clear();
        changed = true;
    }
    changed
}

pub fn save(list: &[LaneDef]) -> Result<()> {
    if read_all() == list { Ok(()) } else { write(list) }
}

/// The same, on the saved list at once (tests).
#[cfg(test)]
fn change<T>(f: impl FnOnce(&mut Vec<LaneDef>) -> Result<T>) -> Result<T> {
    let mut list = read_all();
    let out = f(&mut list)?;
    save(&list)?;
    Ok(out)
}

#[cfg(test)]
pub fn add(name: &str) -> Result<LaneDef> {
    change(|l| add_to(l, name))
}

#[cfg(test)]
pub fn rename(id: &str, name: &str) -> Result<()> {
    change(|l| rename_in(l, id, name))
}

#[cfg(test)]
pub fn remove(id: &str) -> Result<()> {
    change(|l| remove_in(l, id))
}

#[cfg(test)]
pub fn shift(id: &str, up: bool) -> Result<()> {
    change(|l| shift_in(l, id, up))
}

/// A lane's template from Settings → Lanes ("" when it has none).
pub fn template(id: &str) -> String {
    read_all().into_iter().find(|d| d.id == id).map(|d| d.template).unwrap_or_default()
}

/// `id` if it is a lane in Settings → Lanes, else "" (no lane: edits are refused).
pub fn known(id: &str) -> String {
    if read().iter().any(|d| d.id == id) { id.to_string() } else { String::new() }
}

/// How many saved services give the lane any items or settings.
pub fn services_using(id: &str) -> usize {
    crate::oplist::read().iter().filter(|l| l.is_service() && l.sections().iter().any(|s| s.lanes.iter().any(|lane| lane.lane == id))).count()
}

/// The first time this version runs: one lane per screen except the one Church Show draws first,
/// named after the screen and with that screen in it, so tabs and services look as they did.
/// Returns whether `st` changed (the caller saves it).
pub fn first_run(st: &mut Settings) -> bool {
    if path().exists() {
        return false;
    }
    let mut list: Vec<LaneDef> = Vec::new();
    for o in &mut st.outputs {
        let id = legacy_lane_id(&o.name);
        if id.is_empty() {
            continue;
        }
        if !list.iter().any(|d| d.id == id) {
            list.push(LaneDef { id: id.clone(), name: o.name.trim().chars().take(MAX_NAME).collect(), removed: false, template: String::new(), extra: Default::default() });
        }
        o.lane = id;
    }
    if let Err(e) = write_file(&list) {
        eprintln!("warning: can't save the lanes: {e}");
        return false;
    }
    // 0.46 found a lane by its screen's id first: a lane saved before that screen was renamed
    // belongs to that screen's lane, not to one named after the old name.
    let ids: Vec<(String, String)> = st.outputs.iter().filter(|o| !o.lane.is_empty()).map(|o| (o.id.clone(), o.lane.clone())).collect();
    if !ids.is_empty()
        && let Err(e) = crate::oplist::update_personal(|lists| {
            for list in lists.iter_mut() {
                list.stamp_lanes(&ids);
            }
            Ok(())
        }) {
            eprintln!("warning: can't update the services' lanes: {e}");
        }
    !list.is_empty()
}

/// The library sync item for the list of lanes.
pub struct LaneList;

/// Not "lanes": the server keys records by id alone, and the starting lanes are `servicelanes/lanes`.
const ID: &str = "lanelist";

fn item(list: &[LaneDef]) -> Item {
    let body = json!({ "lanes": list });
    Item { name: "Lanes".into(), hash: hash(&body), body, files: BTreeMap::new() }
}

impl Kind for LaneList {
    fn name(&self) -> &'static str {
        "lanelist"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        if !path().exists() {
            return Ok(BTreeMap::new());
        }
        Ok(BTreeMap::from([(ID.to_string(), item(&read_checked()?))]))
    }

    /// Changed on two computers (or met for the first time): both lists' lanes are kept.
    fn merge(&self, here: &Value, theirs: &Value) -> Option<Value> {
        let merged = union(&parse(&here["lanes"]), &parse(&theirs["lanes"]));
        Some(json!({ "lanes": merged }))
    }

    fn apply(&self, _lib: &Library, _client: &Client, id: &str, body: &Value) -> Result<Item> {
        anyhow::ensure!(id == ID, "the server sent an unknown lane setting");
        let list = parse(&body["lanes"]);
        write_file(&list)?;
        Ok(item(&list))
    }

    fn remove(&self, _lib: &Library, _id: &str) -> Result<()> {
        Ok(())
    }

    fn keep_copies(&self) -> bool {
        false
    }

    fn copy(&self, body: &Value, _id: &str, _device: &str) -> Value {
        body.clone()
    }
}

#[cfg(test)]
mod merge_tests {
    use super::{merge, LaneDef};
    fn lane(id: &str, name: &str) -> LaneDef {
        LaneDef { id: id.into(), name: name.into(), removed: false, template: String::new(), extra: Default::default() }
    }
    #[test]
    fn settings_changes_land_on_what_sync_brought_meanwhile() {
        let base = vec![lane("a", "Foyer"), lane("b", "Kids")];
        // Here: Kids renamed. Elsewhere (synced while Settings was open): Foyer renamed, Stream added.
        let draft = vec![lane("a", "Foyer"), lane("b", "Children")];
        let current = vec![lane("a", "Lobby"), lane("b", "Kids"), lane("c", "Stream")];
        let out = merge(&base, &draft, &current);
        let names: Vec<&str> = out.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Lobby", "Children", "Stream"]);
        // Nothing changed here: the list stays exactly as it is now.
        assert_eq!(merge(&base, &base, &current), current);
        // A new order made here is kept.
        let moved = vec![lane("b", "Kids"), lane("a", "Foyer")];
        let out = merge(&base, &moved, &current);
        assert_eq!(out.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::OutputCfg;

    fn remove_list() {
        let _ = std::fs::remove_file(path());
        *CACHE.lock().unwrap() = None;
    }

    /// The list lives in one test file per run, so these steps run as one test.
    #[test]
    fn lanes_are_set_up_renamed_removed_and_brought_back() {
        remove_list();
        // First run: a lane per screen, named after it, with the screen in it.
        let mut st = Settings { outputs: vec![OutputCfg { id: "o1".into(), name: "Lobby".into(), ..OutputCfg::default() }, OutputCfg { id: "o2".into(), name: "Live Stream".into(), ..OutputCfg::default() }], ..Settings::default() };
        assert!(first_run(&mut st));
        assert_eq!(st.outputs.iter().map(|o| o.lane.as_str()).collect::<Vec<_>>(), ["screen:lobby", "screen:live stream"]);
        assert_eq!(read().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Lobby", "Live Stream"]);
        assert!(!first_run(&mut st), "only once");
        // Names: unique, not Main, not empty.
        let front = add("Front").unwrap();
        assert!(add("front").is_err());
        assert!(add("Main").is_err());
        assert!(add("  ").is_err());
        assert!(rename(&front.id, "Lobby").is_err());
        rename(&front.id, "Front screens").unwrap();
        assert_eq!(read().iter().find(|d| d.id == front.id).unwrap().name, "Front screens");
        // Removed: hidden; the same name again brings back the same lane (and its items in services).
        remove(&front.id).unwrap();
        assert!(read().iter().all(|d| d.id != front.id));
        assert_eq!(known(&front.id), "");
        assert_eq!(add("FRONT SCREENS").unwrap().id, front.id);
        // Order.
        shift(&front.id, true).unwrap();
        assert_eq!(read().iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Lobby", "FRONT SCREENS", "Live Stream"]);
        // A screen in a removed lane is in none.
        st.outputs[0].lane = front.id.clone();
        remove(&front.id).unwrap();
        assert_eq!(st.screens_here()[1].lane, "");
        remove_list();
    }
}
