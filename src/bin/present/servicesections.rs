//! The sections a new service starts with (Settings → Services), kept in
//! service-sections.json and the same on every computer (library sync item
//! `servicesections/sections`). A starting section can also hold starting lanes; a new
//! service gets copies of them. The lanes are kept apart, in service-lanes.json (sync item
//! `servicelanes/lanes`), by section name: Church Show 0.38 rewrites the sections item with
//! only names and kinds and sends that back, which must not take the lanes with it.

use crate::librarysync::{each_lane_item, hash, own_sources, take_foreign, Foreign, Item, Kind};
use crate::oplist::{Lane, SectionKind, DEFAULT_SECTIONS};
use crate::sync_client::Client;
use anyhow::Result;
use churchshow::library::Library;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// One section a new service starts with.
#[derive(Clone, Debug, PartialEq)]
pub struct StartSection {
    pub name: String,
    pub kind: SectionKind,
    pub lanes: Vec<Lane>,
    /// Lanes from a newer version this one can't read, kept as they are.
    pub other_lanes: Vec<Value>,
    /// The section's fields from a newer version, kept as they are.
    pub extra: Map<String, Value>,
}

impl StartSection {
    pub fn new(name: &str, kind: SectionKind) -> StartSection {
        StartSection { name: name.into(), kind, lanes: Vec::new(), other_lanes: Vec::new(), extra: Map::new() }
    }
}

fn path() -> PathBuf {
    churchshow::platform::app_dir().join("service-sections.json")
}

fn lanes_path() -> PathBuf {
    churchshow::platform::app_dir().join("service-lanes.json")
}

/// Told when the list changes here (library sync).
pub static CHANGED: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

pub fn defaults() -> Vec<StartSection> {
    DEFAULT_SECTIONS.iter().map(|(n, k)| StartSection::new(n, *k)).collect()
}

/// The sections list (names, kinds and any newer fields). Lanes written inside it by an
/// early 0.39 build are read too, for sections the lanes file says nothing about.
fn parse(v: &Value) -> Option<Vec<StartSection>> {
    let list: Vec<StartSection> = v
        .as_array()?
        .iter()
        .filter_map(|s| {
            let name = s["name"].as_str()?.trim();
            let name: String = name.chars().take(60).collect();
            (!name.is_empty()).then(|| {
                let kind = s["kind"].as_str().and_then(SectionKind::parse).unwrap_or_else(|| SectionKind::guess(&name));
                let mut extra = s.as_object().cloned().unwrap_or_default();
                extra.remove("name");
                extra.remove("kind");
                let (lanes, other_lanes) = crate::oplist::read_lanes(extra.remove("lanes").as_ref());
                StartSection { name, kind, lanes, other_lanes, extra }
            })
        })
        .take(50)
        .collect();
    Some(list)
}

/// The sections list as stored and synced: no lanes.
fn to_value(list: &[StartSection]) -> Value {
    list.iter()
        .map(|s| {
            let mut v = s.extra.clone();
            v.insert("name".into(), s.name.clone().into());
            v.insert("kind".into(), s.kind.key().into());
            Value::Object(v)
        })
        .collect()
}

/// The lanes list as stored and synced: each section that has lanes, by name, in order.
fn lanes_to_value(list: &[StartSection]) -> Value {
    list.iter().filter_map(|s| Some(json!({ "name": s.name, "lanes": crate::oplist::lanes_value(&s.lanes, &s.other_lanes)? }))).collect()
}

/// Puts the stored lanes on the sections with their names (case aside); the first of two
/// sections with one name gets the first lanes with it.
fn join(mut list: Vec<StartSection>, lanes: &Value) -> Vec<StartSection> {
    let mut given = vec![false; list.len()];
    for entry in lanes.as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default().trim().to_lowercase();
        if let Some(i) = (0..list.len()).find(|i| !given[*i] && list[*i].name.to_lowercase() == name) {
            given[i] = true;
            (list[i].lanes, list[i].other_lanes) = crate::oplist::read_lanes(entry.get("lanes"));
        }
    }
    list
}

fn read_json(p: PathBuf) -> Option<Value> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
}

/// The starting sections with their lanes, in order (the usual ones until the church sets its own).
pub fn read() -> Vec<StartSection> {
    let list = read_json(path()).and_then(|v| parse(&v)).unwrap_or_else(defaults);
    match read_json(lanes_path()) {
        Some(lanes) => join(list, &lanes),
        None => list,
    }
}

/// The starting lanes as stored (an empty list when there are none).
pub(crate) fn stored_lanes() -> Value {
    read_json(lanes_path()).unwrap_or_else(|| json!([]))
}

/// The stored starting lanes as they go to the server: a path that came from there goes back as it was.
fn lanes_to_wire(mut lanes: Value) -> Value {
    for lanes in lanes.as_array_mut().into_iter().flatten().filter_map(|s| s.get_mut("lanes")) {
        each_lane_item(lanes, |src, fields| {
            if let Some(original) = take_foreign(src, fields) {
                *src = original;
            }
        });
    }
    lanes
}

/// The server's starting lanes as they are stored here: another computer's file paths are marked, because a new
/// service copies these items and would otherwise upload the files they name.
fn lanes_from_wire(mut lanes: Value, foreign: &Foreign) -> Value {
    for lanes in lanes.as_array_mut().into_iter().flatten().filter_map(|s| s.get_mut("lanes")) {
        each_lane_item(lanes, |src, fields| foreign.mark(src, fields));
    }
    lanes
}

fn write_file(p: PathBuf, v: &Value) -> Result<()> {
    std::fs::create_dir_all(p.parent().unwrap())?;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(v)?)?;
    Ok(())
}

fn write_lanes(lanes: &Value) -> Result<()> {
    if lanes.as_array().is_some_and(|a| a.is_empty()) {
        match std::fs::remove_file(lanes_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => return Ok(()),
        }
    }
    write_file(lanes_path(), lanes)
}

/// Saves the starting sections and their lanes (and syncs them).
pub fn write(list: &[StartSection]) -> Result<()> {
    anyhow::ensure!(list.iter().all(|s| !s.name.trim().is_empty() && s.name.chars().count() <= 60), "give each section a name");
    write_file(path(), &to_value(list))?;
    write_lanes(&lanes_to_value(list))?;
    if let Some(f) = CHANGED.get() {
        f();
    }
    Ok(())
}

/// The library sync item for the sections.
pub struct ServiceSections;

const ID: &str = "sections";

impl Kind for ServiceSections {
    fn name(&self) -> &'static str {
        "servicesections"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        // Nothing to send until the church changes the usual list.
        if !path().exists() {
            return Ok(BTreeMap::new());
        }
        let body = json!({ "sections": to_value(&read()) });
        Ok(BTreeMap::from([(ID.to_string(), Item { name: "Service sections".into(), hash: hash(&body), body, files: BTreeMap::new() })]))
    }

    fn apply(&self, _lib: &Library, _client: &Client, id: &str, body: &Value) -> Result<Item> {
        anyhow::ensure!(id == ID, "the server sent an unknown service setting");
        // A missing or empty list never leaves new services with no sections.
        let list = parse(&body["sections"]).filter(|l| !l.is_empty()).unwrap_or_else(read);
        write_file(path(), &to_value(&list))?;
        let body = json!({ "sections": to_value(&list) });
        Ok(Item { name: "Service sections".into(), hash: hash(&body), body, files: BTreeMap::new() })
    }

    fn remove(&self, _lib: &Library, _id: &str) -> Result<()> {
        let _ = std::fs::remove_file(path());
        Ok(())
    }

    /// Changed on two computers: the server's list wins.
    fn keep_copies(&self) -> bool {
        false
    }

    fn copy(&self, body: &Value, _id: &str, _device: &str) -> Value {
        body.clone()
    }
}

/// The library sync item for the starting lanes (a kind Church Show 0.38 doesn't know, so it
/// passes it by).
pub struct ServiceLanes;

const LANES_ID: &str = "lanes";

impl Kind for ServiceLanes {
    fn name(&self) -> &'static str {
        "servicelanes"
    }

    fn local(&self, _lib: &Library) -> Result<BTreeMap<String, Item>> {
        let Some(lanes) = read_json(lanes_path()) else { return Ok(BTreeMap::new()) };
        let body = json!({ "sections": lanes_to_wire(lanes) });
        Ok(BTreeMap::from([(LANES_ID.to_string(), Item { name: "Starting lanes".into(), hash: hash(&body), body, files: BTreeMap::new() })]))
    }

    fn apply(&self, _lib: &Library, _client: &Client, id: &str, body: &Value) -> Result<Item> {
        anyhow::ensure!(id == LANES_ID, "the server sent an unknown service setting");
        let lanes = body["sections"].as_array().cloned().map(Value::Array).unwrap_or_else(|| json!([]));
        let settings = crate::settings::Settings::load();
        let (library, media) = (std::fs::canonicalize(settings.library_dir()).ok(), settings.media_dir());
        let foreign = Foreign::new(own_sources(&crate::oplist::read_personal()), library.as_deref(), Some(&media));
        let lanes = lanes_from_wire(lanes, &foreign);
        write_lanes(&lanes)?;
        let body = json!({ "sections": lanes_to_wire(lanes) });
        Ok(Item { name: "Starting lanes".into(), hash: hash(&body), body, files: BTreeMap::new() })
    }

    fn remove(&self, _lib: &Library, _id: &str) -> Result<()> {
        let _ = std::fs::remove_file(lanes_path());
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
mod tests {
    use super::*;
    use crate::oplist::{Entry, LaneMode};

    fn with_lane() -> Vec<StartSection> {
        let mut list = parse(&json!([{ "name": "Pre-Service", "kind": "loop" }, { "name": "Worship" }])).unwrap();
        let mut lane = Lane::new("screen:lobby");
        lane.keep = true;
        lane.items.push(Entry::new("Give", "qr:{\"link\":\"https://example.org/give\"}"));
        list[0].lanes.push(lane);
        list
    }

    #[test]
    fn a_list_from_before_lanes_loads_and_a_starting_lane_survives_saving() {
        let old = json!([{ "name": "Pre-Service", "kind": "loop" }, { "name": "Worship" }]);
        let list = parse(&old).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|s| s.lanes.is_empty()));
        assert_eq!(list[1].kind, SectionKind::Worship, "a missing kind is guessed from the name");
        let with = with_lane();
        let back = join(parse(&to_value(&with)).unwrap(), &lanes_to_value(&with));
        assert_eq!(back, with);
        assert_eq!(back[0].lanes[0].mode, LaneMode::Items);
        assert_eq!(to_value(&with), json!([{ "name": "Pre-Service", "kind": "loop" }, { "name": "Worship", "kind": "worship" }]), "the sections are written as they always were, lanes apart");
    }

    #[test]
    fn starting_lanes_survive_a_0_38_computer_rewriting_the_sections() {
        let with = with_lane();
        // What 0.38 does with the synced sections: reads names and kinds, writes only those back.
        let rewritten: Value = to_value(&with).as_array().unwrap().iter().map(|s| json!({ "name": s["name"], "kind": s["kind"] })).collect();
        assert_eq!(hash(&json!({ "sections": rewritten })), hash(&json!({ "sections": to_value(&with) })), "nothing changes, so 0.38 sends nothing back");
        // The lanes are their own item, which 0.38 never touches.
        let back = join(parse(&rewritten).unwrap(), &lanes_to_value(&with));
        assert_eq!(back[0].lanes, with[0].lanes);
        // Renamed on a 0.38 computer: that section's lanes wait for its old name; nothing breaks.
        let renamed = join(parse(&json!([{ "name": "Before", "kind": "loop" }, { "name": "Worship" }])).unwrap(), &lanes_to_value(&with));
        assert!(renamed.iter().all(|s| s.lanes.is_empty()));
    }

    #[test]
    fn a_starting_lanes_file_from_another_computer_is_marked_and_sent_back_unchanged() {
        let wire = json!([
            { "name": "Worship", "future": 1, "lanes": [{ "screen": "o1", "items": [
                { "name": "Loop", "src": "media:/Users/anna/loop.mp4", "newer": null },
                { "name": "Net", "src": r"media:\\evil\s\x.mp4" },
                { "name": "Give", "src": "qr:{}" },
            ] }, { "screen": "o2", "items": ["unreadable"] }] },
            { "name": "No lanes" }, 7,
        ]);
        let foreign = Foreign::new(Default::default(), None, None);
        let stored = lanes_from_wire(wire.clone(), &foreign);
        assert!(!stored[0]["lanes"][0]["items"][1]["src"].as_str().unwrap().contains("evil"));
        // The mark goes along into a new service, where sync looks for it.
        let list = join(parse(&json!([{ "name": "Worship" }])).unwrap(), &stored);
        let mut item = list[0].lanes[0].items[0].clone();
        assert_eq!(take_foreign(&item.src, &mut item.extra).as_deref(), Some("media:/Users/anna/loop.mp4"));
        assert_eq!(lanes_to_wire(stored), wire);
        // The computer that made it keeps it as its own.
        let own = Foreign::new(["media:/Users/anna/loop.mp4".to_string()].into(), None, None);
        assert!(lanes_from_wire(wire, &own)[0]["lanes"][0]["items"][0].get("laneSyncForeign").is_none());
    }

    #[test]
    fn a_newer_versions_fields_and_lanes_are_kept() {
        let v = json!([{ "name": "Pre-Service", "kind": "loop", "color": "#123456" }]);
        let list = parse(&v).unwrap();
        assert_eq!(to_value(&list), v);
        let lanes = json!([{ "name": "pre-service", "lanes": [{ "screen": "o1", "mode": "video" }, { "screen": "o2", "screen_name": "Stream" }] }]);
        let joined = join(list, &lanes);
        assert_eq!((joined[0].lanes.len(), joined[0].other_lanes.len()), (1, 1), "a lane this version can't read is kept as it is");
        assert_eq!(lanes_to_value(&joined)[0]["lanes"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn lanes_written_inside_the_sections_by_an_early_build_still_load() {
        let v = json!([{ "name": "Pre-Service", "kind": "loop", "lanes": [{ "screen": "o1", "keep": true }] }]);
        let list = parse(&v).unwrap();
        assert_eq!(list[0].lanes.len(), 1);
        assert!(to_value(&list)[0].get("lanes").is_none());
    }
}
