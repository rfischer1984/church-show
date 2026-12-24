//! Rebase queued snapshots onto the last server acknowledgement using SuiteSpot's
//! service-wide section and item identities, placement, and ordering rules.
//!
//! Keep these rules in step with suite-sync/src/db/team_services/merge.rs.

use super::assets::{self, Body, FileInfo};
use crate::oplist::List;
use anyhow::Result;
use std::path::Path;

pub(super) fn after_save(root: &Path, sent: &Body, saved: &Body, local: &Body) -> Result<Body> {
    if sent == saved {
        return Ok(local.clone());
    }
    let mut list = merge_lists(&sent.list, &saved.list, &local.list)?;
    let mut files: BTreeMap<String, FileInfo> = keys([&sent.files, &saved.files, &local.files])
        .into_iter()
        .filter_map(|key| {
            last_change(
                sent.files.get(&key),
                saved.files.get(&key),
                local.files.get(&key),
            )
            .cloned()
            .map(|info| (key, info))
        })
        .collect();
    for hash in assets::used_files(root, &mut list, &saved.files, &local.files)? {
        if let Some(info) = local.files.get(&hash).or_else(|| saved.files.get(&hash)) {
            files.entry(hash).or_insert_with(|| info.clone());
        }
    }
    Ok(Body { list, files })
}

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Object = Map<String, Value>;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Place {
    Main,
    Lane(String, String),
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Key {
    Section(String),
    Item(String),
}

#[derive(Clone, PartialEq)]
struct Entry {
    place: Place,
    data: Object,
}

#[derive(Default)]
struct Outline {
    metadata: Object,
    entries: BTreeMap<Key, Entry>,
    order: BTreeMap<Place, Vec<Key>>,
    lanes: BTreeMap<Place, Object>,
    screens: BTreeMap<String, Vec<String>>,
}

impl Outline {
    fn parse(mut list: Object) -> Result<Self> {
        if !list.get("name").is_some_and(Value::is_string)
            || !list
                .get("date")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(anyhow::anyhow!("A team service needs a name and date."));
        }
        let Some(Value::Array(items)) = list.remove("items") else {
            return Err(anyhow::anyhow!("A service needs an items list."));
        };
        let mut outline = Self {
            metadata: list,
            ..Self::default()
        };
        outline.read_items(Place::Main, items)?;
        Ok(outline)
    }

    fn read_items(&mut self, place: Place, items: Vec<Value>) -> Result<()> {
        for item in items {
            let Value::Object(mut data) = item else {
                return Err(anyhow::anyhow!("Service items must be objects."));
            };
            let src = field(&data, "src")?;
            if !data.get("name").is_some_and(Value::is_string) {
                return Err(anyhow::anyhow!("Service items need a name."));
            }
            let key = if src.starts_with("section:") {
                if place != Place::Main {
                    return Err(anyhow::anyhow!("Sections belong in the main service."));
                }
                let id = identity(&data, "sid")?;
                self.read_lanes(&id, data.remove("lanes"))?;
                Key::Section(id)
            } else {
                Key::Item(identity(&data, "team_item_id")?)
            };
            if self
                .entries
                .insert(
                    key.clone(),
                    Entry {
                        place: place.clone(),
                        data,
                    },
                )
                .is_some()
            {
                return Err(anyhow::anyhow!(
                    "Service items and sections need unique IDs."
                ));
            }
            self.order.entry(place.clone()).or_default().push(key);
        }
        Ok(())
    }

    fn read_lanes(&mut self, section: &str, value: Option<Value>) -> Result<()> {
        let Some(value) = value else { return Ok(()) };
        let Value::Array(lanes) = value else {
            return Err(anyhow::anyhow!("Section lanes must be a list."));
        };
        for lane in lanes {
            let Value::Object(mut data) = lane else {
                return Err(anyhow::anyhow!("Service lanes must be objects."));
            };
            let screen = field(&data, "screen")?.to_owned();
            let place = Place::Lane(section.into(), screen.clone());
            if let Some(items) = data.remove("items") {
                let Value::Array(items) = items else {
                    return Err(anyhow::anyhow!("Lane items must be a list."));
                };
                self.read_items(place.clone(), items)?;
            }
            if self.lanes.insert(place, data).is_some() {
                return Err(anyhow::anyhow!("A section can have one lane per screen."));
            }
            self.screens.entry(section.into()).or_default().push(screen);
        }
        Ok(())
    }

    fn items_at(&self, place: &Place) -> Vec<Value> {
        self.order
            .get(place)
            .into_iter()
            .flatten()
            .map(|key| {
                let mut entry = self.entries[key].data.clone();
                if let Key::Section(section) = key {
                    let lanes: Vec<Value> = self
                        .screens
                        .get(section)
                        .into_iter()
                        .flatten()
                        .map(|screen| {
                            let place = Place::Lane(section.clone(), screen.clone());
                            let mut lane = self.lanes[&place].clone();
                            let items = self.items_at(&place);
                            if !items.is_empty() {
                                lane.insert("items".into(), Value::Array(items));
                            }
                            Value::Object(lane)
                        })
                        .collect();
                    if !lanes.is_empty() {
                        entry.insert("lanes".into(), Value::Array(lanes));
                    }
                }
                Value::Object(entry)
            })
            .collect()
    }
}

fn field<'a>(value: &'a Object, key: &str) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!("A service item, section or lane is missing a required field.")
        })
}

fn identity(value: &Object, key: &str) -> Result<String> {
    let id = field(value, key)?;
    super::wire::check_id(id)?;
    Ok(id.to_owned())
}

fn merge_lists(base: &List, current: &List, incoming: &List) -> Result<List> {
    fn outline(list: &List) -> Result<Outline> {
        let Value::Object(list) = serde_json::to_value(list)? else {
            unreachable!()
        };
        Outline::parse(list)
    }
    let b = outline(base)?;
    let c = outline(current)?;
    let i = outline(incoming)?;
    let mut merged = Outline {
        metadata: fields(&b.metadata, &c.metadata, &i.metadata),
        ..Outline::default()
    };
    for key in keys([&b.lanes, &c.lanes, &i.lanes]) {
        if let Some(value) = merge_object(b.lanes.get(&key), c.lanes.get(&key), i.lanes.get(&key)) {
            merged.lanes.insert(key, value);
        }
    }
    for key in keys([&b.entries, &c.entries, &i.entries]) {
        let before = b.entries.get(&key);
        let current = c.entries.get(&key);
        let incoming = i.entries.get(&key);
        let entry = match (current, incoming) {
            (Some(c), Some(i)) => {
                let place = last_change(
                    before.map(|entry| &entry.place),
                    Some(&c.place),
                    Some(&i.place),
                )
                .unwrap()
                .clone();
                let data = match (&key, before) {
                    (Key::Section(_), Some(b)) => fields(&b.data, &c.data, &i.data),
                    _ => last_change(
                        before.map(|entry| &entry.data),
                        Some(&c.data),
                        Some(&i.data),
                    )
                    .unwrap()
                    .clone(),
                };
                Some(Entry { place, data })
            }
            _ => last_change(before, current, incoming).cloned(),
        };
        if let Some(entry) = entry {
            merged.entries.insert(key, entry);
        }
    }
    // A later edit can keep an item that the other save removed along with its lane.
    // Keep only the containers needed to render surviving items and lanes.
    for entry in merged.entries.values() {
        if let Place::Lane(..) = &entry.place
            && !merged.lanes.contains_key(&entry.place)
        {
            let lane = i
                .lanes
                .get(&entry.place)
                .or_else(|| c.lanes.get(&entry.place))
                .ok_or(anyhow::anyhow!("A merged item is missing its lane."))?;
            merged.lanes.insert(entry.place.clone(), lane.clone());
        }
    }
    for place in merged.lanes.keys() {
        if let Place::Lane(section, _) = place {
            let key = Key::Section(section.clone());
            if !merged.entries.contains_key(&key) {
                let section = i
                    .entries
                    .get(&key)
                    .or_else(|| c.entries.get(&key))
                    .ok_or(anyhow::anyhow!("A merged lane is missing its section."))?;
                merged.entries.insert(key, section.clone());
            }
        }
    }
    let mut in_place: BTreeMap<Place, BTreeSet<Key>> = BTreeMap::new();
    for (key, entry) in &merged.entries {
        in_place
            .entry(entry.place.clone())
            .or_default()
            .insert(key.clone());
    }
    for (place, allowed) in in_place {
        let order = ordered(
            b.order.get(&place),
            c.order.get(&place),
            i.order.get(&place),
            &allowed,
        );
        merged.order.insert(place, order);
    }
    let mut by_section: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for place in merged.lanes.keys() {
        if let Place::Lane(section, screen) = place {
            by_section
                .entry(section.clone())
                .or_default()
                .insert(screen.clone());
        }
    }
    for (section, allowed) in by_section {
        let screens = ordered(
            b.screens.get(&section),
            c.screens.get(&section),
            i.screens.get(&section),
            &allowed,
        );
        merged.screens.insert(section, screens);
    }
    let items = merged.items_at(&Place::Main);
    merged.metadata.insert("items".into(), Value::Array(items));
    Ok(serde_json::from_value(Value::Object(merged.metadata))?)
}

fn keys<K: Clone + Ord, V>(maps: [&BTreeMap<K, V>; 3]) -> BTreeSet<K> {
    maps.into_iter()
        .flat_map(|map| map.keys().cloned())
        .collect()
}

fn last_change<'a, T: PartialEq>(
    base: Option<&T>,
    current: Option<&'a T>,
    incoming: Option<&'a T>,
) -> Option<&'a T> {
    if incoming == base { current } else { incoming }
}

fn merge_object(
    base: Option<&Object>,
    current: Option<&Object>,
    incoming: Option<&Object>,
) -> Option<Object> {
    match (base, current, incoming) {
        (Some(b), Some(c), Some(i)) => Some(fields(b, c, i)),
        _ => last_change(base, current, incoming).cloned(),
    }
}

fn fields(base: &Object, current: &Object, incoming: &Object) -> Object {
    let keys: BTreeSet<_> = base
        .keys()
        .chain(current.keys())
        .chain(incoming.keys())
        .collect();
    keys.into_iter()
        .filter_map(|key| {
            let b = base.get(key);
            let c = current.get(key);
            let i = incoming.get(key);
            let value = match (b, c, i) {
                (Some(Value::Object(b)), Some(Value::Object(c)), Some(Value::Object(i))) => {
                    Some(Value::Object(fields(b, c, i)))
                }
                _ => last_change(b, c, i).cloned(),
            };
            value.map(|v| (key.clone(), v))
        })
        .collect()
}

/// Keep the current order for entries the incoming save did not move. Insert the
/// incoming additions and moves before their next surviving anchor.
fn ordered<K: Clone + Ord + std::hash::Hash>(
    base: Option<&Vec<K>>,
    current: Option<&Vec<K>>,
    incoming: Option<&Vec<K>>,
    allowed: &BTreeSet<K>,
) -> Vec<K> {
    let base: HashMap<_, _> = base
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, key)| (key, i))
        .collect();
    let current: Vec<_> = current
        .into_iter()
        .flatten()
        .filter(|key| allowed.contains(*key))
        .collect();
    let incoming: Vec<_> = incoming
        .into_iter()
        .flatten()
        .filter(|key| allowed.contains(*key))
        .collect();
    let unchanged = unchanged_order(&base, &incoming);
    let moved: HashSet<_> = incoming
        .iter()
        .enumerate()
        .filter(|(i, _)| !unchanged.contains(i))
        .map(|(_, key)| *key)
        .collect();
    let backbone: Vec<_> = current
        .into_iter()
        .filter(|key| !moved.contains(key))
        .collect();
    let positions: HashMap<_, _> = backbone
        .iter()
        .enumerate()
        .map(|(i, key)| (*key, i))
        .collect();

    let mut before = vec![Vec::new(); backbone.len() + 1];
    let mut slot = backbone.len();
    for key in incoming.into_iter().rev() {
        if let Some(&i) = positions.get(key) {
            slot = i;
        } else {
            before[slot].push(key);
        }
    }
    let mut result: Vec<K> = before
        .into_iter()
        .zip(backbone.into_iter().map(Some).chain([None]))
        .flat_map(|(following, key)| following.into_iter().rev().chain(key))
        .cloned()
        .collect();
    let assigned: HashSet<_> = result.iter().collect();
    let missing: Vec<_> = allowed
        .iter()
        .filter(|key| !assigned.contains(key))
        .cloned()
        .collect();
    result.extend(missing);
    result
}

/// The longest incoming subsequence still in base order. Matching stable IDs makes
/// this an increasing subsequence of base positions, found in O(n log n).
fn unchanged_order<K: Eq + std::hash::Hash>(
    base: &HashMap<&K, usize>,
    incoming: &[&K],
) -> HashSet<usize> {
    let mut tails: Vec<(usize, usize)> = Vec::new();
    let mut previous = vec![None; incoming.len()];
    for (i, key) in incoming.iter().enumerate() {
        let Some(&base_pos) = base.get(key) else {
            continue;
        };
        let slot = tails.partition_point(|(tail, _)| *tail < base_pos);
        previous[i] = slot.checked_sub(1).map(|j| tails[j].1);
        if slot == tails.len() {
            tails.push((base_pos, i));
        } else {
            tails[slot] = (base_pos, i);
        }
    }
    let mut ids = HashSet::new();
    let mut cursor = tails.last().map(|(_, i)| *i);
    while let Some(i) = cursor {
        ids.insert(i);
        cursor = previous[i];
    }
    ids
}
