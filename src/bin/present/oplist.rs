//! Church Show's own playlists and services
//! (in ~/Library/Application Support/Church Show/playlists.json).
//! Each item is a deck source (see deck.rs): a presentation file, a song or Bible verses.
//!
//! A playlist with a date is a service. Lists are found by their id (`op:<id>` sources);
//! names are only for people, so every week's service can be called "Sunday Morning".
//! Items whose source is `section:<name>` are a service's section headings; a heading's
//! `kind` ("worship", "message", "announcements", "loop", "other"), and a loop's `every`
//! (seconds) and `countdown`, are extra fields older versions keep as they are.
//! `List::sections` is the one place that turns the items into sections.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use crate::team_live::LibraryScope;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub name: String,
    pub src: String,
    /// Screens this item goes to (None = all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screens: Option<Vec<String>>,
    /// Fields from a newer Church Show, kept as they are (so syncing through this version
    /// doesn't drop them).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct List {
    /// How it's found (`op:<id>`, and library sync); given on first save.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub name: String,
    pub items: Vec<Entry>,
    /// A service's day ("2026-12-07") and start time ("10:30"); None for a plain playlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    /// Fields from a newer Church Show, kept as they are.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// The sections a new service starts with until the church sets its own
/// (Settings → Services).
pub const DEFAULT_SECTIONS: [(&str, SectionKind); 6] = [
    ("Pre-Service", SectionKind::Loop),
    ("Worship", SectionKind::Worship),
    ("Announcements", SectionKind::Announcements),
    ("Message", SectionKind::Message),
    ("Response", SectionKind::Other),
    ("Post-Service", SectionKind::Loop),
];

/// The section a presentation's own list starts with.
pub const SLIDES_SECTION: &str = "Slides";
/// Marks a presentation's own list: the presentation's document id, and the file it was made for.
const PRESENTATION: &str = "presentation";
const PRESENTATION_FILE: &str = "presentation_file";

pub fn section(name: &str) -> Entry {
    let mut e = Entry { name: name.into(), src: format!("section:{name}"), ..Default::default() };
    e.extra.insert("sid".into(), new_sid().into());
    e
}

/// A section heading's lasting id (kept when sections are added, moved or synced).
fn new_sid() -> String {
    churchshow::doc::new_id().chars().filter(char::is_ascii_alphanumeric).take(10).collect()
}

/// A heading's id: its "sid", or (saved before sections had ids) its place.
fn sid_of(e: &Entry, at: usize) -> String {
    e.extra.get("sid").and_then(|v| v.as_str()).filter(|s| !s.is_empty() && *s != "-").map_or_else(|| at.to_string(), str::to_string)
}

/// A copy of a section heading for another list, with an id of its own.
pub fn heading_copy(e: &Entry, name: &str) -> Entry {
    let mut e = e.clone();
    e.extra.insert("sid".into(), new_sid().into());
    e.name = name.into();
    e.src = format!("section:{name}");
    e
}

/// A section heading of a kind.
pub fn section_of_kind(name: &str, kind: SectionKind) -> Entry {
    let mut e = section(name);
    e.extra.insert("kind".into(), kind.key().into());
    e
}

/// A heading for a new service, from a starting section (with its starting lanes).
pub fn start_heading(s: &crate::servicesections::StartSection) -> Entry {
    let mut e = section_of_kind(&s.name, s.kind);
    store_lanes(&mut e, &s.lanes, &s.other_lanes);
    e
}

/// What a section is for: what opens when you pick it, and whether it loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    /// Songs: Lyrics opens.
    Worship,
    /// The sermon and readings: Scripture opens.
    Message,
    /// Media opens.
    Announcements,
    /// Before and after the service: its slides go round on a timer while it's up.
    Loop,
    Other,
}

impl SectionKind {
    pub const ALL: [SectionKind; 5] = [SectionKind::Worship, SectionKind::Message, SectionKind::Announcements, SectionKind::Loop, SectionKind::Other];

    pub fn key(self) -> &'static str {
        match self {
            SectionKind::Worship => "worship",
            SectionKind::Message => "message",
            SectionKind::Announcements => "announcements",
            SectionKind::Loop => "loop",
            SectionKind::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<SectionKind> {
        SectionKind::ALL.into_iter().find(|k| k.key() == s)
    }

    /// A heading saved before sections had kinds: by its name.
    pub fn guess(name: &str) -> SectionKind {
        let n = name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
        if has(&["pre-service", "pre service", "post-service", "post service", "loop", "countdown"]) {
            SectionKind::Loop
        } else if has(&["worship", "song", "music", "praise"]) {
            SectionKind::Worship
        } else if has(&["message", "sermon", "scripture", "reading", "word"]) {
            SectionKind::Message
        } else if has(&["announce", "news"]) {
            SectionKind::Announcements
        } else {
            SectionKind::Other
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SectionKind::Worship => "Worship",
            SectionKind::Message => "Message",
            SectionKind::Announcements => "Announcements",
            SectionKind::Loop => "Loop",
            SectionKind::Other => "Other",
        }
    }

    /// Its icon (Material Icons).
    pub fn icon(self) -> &'static str {
        match self {
            SectionKind::Worship => "music_note",
            SectionKind::Message => "menu_book",
            SectionKind::Announcements => "campaign",
            SectionKind::Loop => "autorenew",
            SectionKind::Other => "label",
        }
    }
}

/// Seconds between a loop's slides, unless set.
pub const LOOP_EVERY: u32 = 8;

/// One part of a service: its heading's place in the items (None: items before the first
/// heading) and the items under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Its lasting id ("-" for items before the first heading).
    pub id: String,
    pub at: Option<usize>,
    pub name: String,
    pub kind: SectionKind,
    pub items: std::ops::Range<usize>,
    /// Loops: seconds between slides, and whether a countdown to the start shows.
    pub every: u32,
    pub countdown: bool,
    /// Loop Options (heading fields): the rest of how a loop runs.
    pub opts: LoopOpts,
    /// The lanes this section gives other screens (heading field "lanes").
    pub lanes: Vec<Lane>,
}

/// How a Loop section runs, beyond its time and countdown (heading fields "shuffle",
/// "videos", "at_end", "countdown_at", "at_start"; older versions keep them as they are).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct LoopOpts {
    pub shuffle: bool,
    /// Videos use the timer instead of playing to the end.
    pub videos_timed: bool,
    /// After the last slide: 0 start over, 1 stay on the last, 2 go to the next section.
    pub at_end: u8,
    /// Where the countdown shows: 0 bottom right, 1 top right, 2 full screen in the last minute.
    pub countdown_at: u8,
    /// When the countdown reaches the start: 0 keep looping, 1 go to the next section.
    pub at_start: u8,
}

impl LoopOpts {
    fn from(e: &Entry) -> LoopOpts {
        let n = |k: &str, most: u64| e.extra.get(k).and_then(|v| v.as_u64()).map_or(0, |v| v.min(most) as u8);
        let b = |k: &str| e.extra.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        LoopOpts { shuffle: b("shuffle"), videos_timed: e.extra.get("videos").and_then(|v| v.as_str()) == Some("timer"), at_end: n("at_end", 2), countdown_at: n("countdown_at", 2), at_start: n("at_start", 1) }
    }
}

/// A Loop item's own timing (playlist entry fields "loop_secs", "loop_skip").
impl Entry {
    pub fn loop_secs(&self) -> Option<u32> {
        self.extra.get("loop_secs").and_then(|v| v.as_u64()).map(|v| v.clamp(2, 600) as u32)
    }
    pub fn loop_skip(&self) -> bool {
        self.extra.get("loop_skip").and_then(|v| v.as_bool()).unwrap_or(false)
    }
    /// "Don't show on stage": the Stage screen leaves this item's words out (entry field "nostage").
    pub fn no_stage(&self) -> bool {
        self.extra.get("nostage").and_then(|v| v.as_bool()).unwrap_or(false)
    }
}

// ------------------------------------------------------------------ lanes

/// What a lane does on its screen while its section runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaneMode {
    /// Its own items, on their own timer.
    #[default]
    Items,
    /// "Show Main here": the screen shows Main (this also ends a kept lane from an earlier section).
    Main,
    /// "Blank here": the screen shows nothing.
    Blank,
}

/// A screen on this computer as lanes know it: its id from Settings → Screens, its name and the
/// lane it is in (Settings → Lanes; empty: it only shows Main).
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub id: String,
    pub name: String,
    pub lane: String,
}

impl Screen {
    /// A screen in the lane named after it (how every screen started out, see `legacy_lane_id`).
    #[cfg(test)]
    pub fn new(id: &str, name: &str) -> Screen {
        Screen::in_lane(id, name, &legacy_lane_id(name))
    }

    pub fn in_lane(id: &str, name: &str, lane: &str) -> Screen {
        Screen { id: id.into(), name: name.into(), lane: lane.into() }
    }

    /// The lane of the screen here with this id ("" if it isn't one or is in no lane).
    #[cfg(test)]
    pub fn lane_of(here: &[Screen], id: &str) -> String {
        here.iter().find(|s| s.id == id).map(|s| s.lane.clone()).unwrap_or_default()
    }
}

/// The id of the lane a screen called `name` had before lanes were set up on their own (0.46 and
/// earlier, one lane per screen). Church Show's first lanes get these ids, so every computer makes
/// the same ones and lanes saved by older versions find theirs.
pub fn legacy_lane_id(name: &str) -> String {
    // Lane sources are "lane:<service>#<section>@<lane id>", so the id has no # or @.
    let name = name.trim().to_lowercase().replace(['#', '@'], "-");
    if name.is_empty() { String::new() } else { format!("screen:{name}") }
}

/// A lane's own list of items in one section of a service. Stored in the section's heading
/// (field "lanes", a list of these), so it syncs and copies with the service. `lane` is the id of
/// the lane in Settings → Lanes it belongs to. Lanes saved before 0.47 have no `lane` but name the
/// screen they were planned for (`screen`, its id, and `screen_name`): `read_lanes` gives them the
/// lane named after that screen, and the screen fields are dropped when the lane is next changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lane: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub screen: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub screen_name: String,
    #[serde(default)]
    pub mode: LaneMode,
    /// "Keep showing after this section": stays until a later section gives this screen another lane.
    #[serde(default)]
    pub keep: bool,
    /// Seconds between slides (an item's own `loop_secs` wins).
    #[serde(default = "lane_every")]
    pub every: u32,
    /// The same options Main's section has (older versions keep these fields as they are): play slides in a shuffled
    /// order, videos by the timer, what happens after the last slide (Loop), a countdown to the start, where it shows
    /// (0 bottom right, 1 top right, 2 full screen in the last minute).
    #[serde(default, skip_serializing_if = "is_false")]
    pub shuffle: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub videos_timed: bool,
    #[serde(default, skip_serializing_if = "AtEnd::loops")]
    pub at_end: AtEnd,
    #[serde(default, skip_serializing_if = "is_false")]
    pub countdown: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub countdown_at: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Entry>,
    /// A template (its file) that restyles every slide this lane shows ("": the slides' own look).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template: String,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// What a lane does after its last slide: Loop on starts over on a timer, Loop off
/// stays on each slide until a tile is clicked. Stored as lane field "at_end": 0 or left out
/// for Loop on (lanes saved before 0.48), 1 for Loop off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub enum AtEnd {
    #[default]
    Loop,
    Stay,
}

impl AtEnd {
    pub fn loops(&self) -> bool {
        *self == AtEnd::Loop
    }
}

impl From<u8> for AtEnd {
    fn from(n: u8) -> AtEnd {
        if n == 0 { AtEnd::Loop } else { AtEnd::Stay }
    }
}

impl From<AtEnd> for u8 {
    fn from(a: AtEnd) -> u8 {
        u8::from(a == AtEnd::Stay)
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// The time between slides after pressing − or + (small steps up to 10 seconds, then 5 at a time).
pub fn step_every(now: u32, up: bool) -> u32 {
    let step = if (up && now >= 10) || (!up && now > 10) { 5 } else { 1 };
    (if up { now + step } else { now.saturating_sub(step) }).clamp(2, 600)
}

fn lane_every() -> u32 {
    LOOP_EVERY
}

impl Lane {
    /// A new lane starts with Loop off: it stays on its first slide until the operator clicks another tile.
    pub fn new(lane: &str) -> Lane {
        Lane { lane: lane.to_string(), screen: String::new(), screen_name: String::new(), mode: LaneMode::Items, keep: false, template: String::new(), every: LOOP_EVERY, shuffle: false, videos_timed: false, at_end: AtEnd::Stay, countdown: false, countdown_at: 0, items: Vec::new(), extra: Default::default() }
    }

    /// A lane's setting from the same bar and Options window Main's section uses (`field` as `List::set_loop_opt`
    /// names them, plus "step" with "1" or "-1", "countdown" and "loop" with "true" or "false").
    pub fn set_opt(&mut self, field: &str, value: &serde_json::Value) -> anyhow::Result<()> {
        let flag = value.as_bool().or_else(|| value.as_str().map(|s| s == "true"));
        let num = |most: u64| value.as_u64().or_else(|| value.as_str().and_then(|s| s.parse().ok())).map_or(0, |v| v.min(most) as u8);
        match field {
            "step" => {
                let up = value.as_str() == Some("1") || value.as_i64() == Some(1);
                self.every = step_every(self.every, up);
            }
            "shuffle" => self.shuffle = flag.unwrap_or(false),
            "countdown" => self.countdown = flag.unwrap_or(false),
            "videos" => self.videos_timed = value.as_str() == Some("timer"),
            "loop" => self.at_end = if flag == Some(false) { AtEnd::Stay } else { AtEnd::Loop },
            "at_end" => self.at_end = AtEnd::from(num(1)),
            "countdown_at" => self.countdown_at = num(2),
            "at_start" => {}
            _ => anyhow::bail!("unknown lane option"),
        }
        Ok(())
    }

    /// Saved before 0.47 (it names a screen instead of a lane).
    fn is_legacy(&self) -> bool {
        !self.screen.is_empty() || !self.screen_name.is_empty()
    }

    /// A lane saved before 0.47 belongs to the lane named after its screen.
    fn with_lane_id(mut self) -> Lane {
        if self.lane.is_empty() {
            self.lane = if self.screen_name.is_empty() { format!("screen-id:{}", self.screen) } else { legacy_lane_id(&self.screen_name) };
        }
        self
    }

    /// An "own items" lane with nothing in it: its screen shows Main.
    pub fn is_empty(&self) -> bool {
        self.mode == LaneMode::Items && self.items.is_empty()
    }

    /// What the planning cards say: "QR code (kept)", "shows Main", "Blank", "3 items".
    pub fn summary(&self) -> String {
        let what = match self.mode {
            LaneMode::Main => return "shows Main".into(),
            LaneMode::Blank => "Blank".to_string(),
            LaneMode::Items => match self.items.as_slice() {
                [] => "nothing yet".to_string(),
                [one] => item_kind_name(one),
                many => format!("{} items", many.len()),
            },
        };
        if self.keep { format!("{what} (kept)") } else { what }
    }
}

/// "QR code", "Countdown" or the item's own name.
pub fn item_kind_name(e: &Entry) -> String {
    if e.src.starts_with("qr:") {
        "QR code".into()
    } else if e.src.starts_with("countdown:") {
        "Countdown".into()
    } else {
        e.name.clone()
    }
}

/// A stored list of lanes, one lane at a time: the lanes this version can read (each with its lane
/// id set), and the ones it can't (from a newer version), kept as they are so saving doesn't drop them.
pub fn read_lanes(v: Option<&serde_json::Value>) -> (Vec<Lane>, Vec<serde_json::Value>) {
    let (mut lanes, mut other) = (Vec::new(), Vec::new());
    for x in v.and_then(|v| v.as_array()).into_iter().flatten() {
        match serde_json::from_value::<Lane>(x.clone()) {
            Ok(l) => lanes.push(l.with_lane_id()),
            Err(_) => other.push(x.clone()),
        }
    }
    (lanes, other)
}

/// The stored form of `read_lanes`' two lists (None when both are empty). A lane saved before
/// 0.47 and not changed since is stored as it was (by its screen, without the lane id it was given).
pub fn lanes_value(lanes: &[Lane], other: &[serde_json::Value]) -> Option<serde_json::Value> {
    let stored = |l: &Lane| {
        let mut v = serde_json::to_value(l).ok()?;
        if l.is_legacy() {
            v.as_object_mut()?.remove("lane");
        }
        Some(v)
    };
    let all: Vec<serde_json::Value> = lanes.iter().filter_map(stored).chain(other.iter().cloned()).collect();
    (!all.is_empty()).then_some(serde_json::Value::Array(all))
}

/// A heading's lanes (the ones this version can read).
pub fn heading_lanes(e: &Entry) -> Vec<Lane> {
    read_lanes(e.extra.get("lanes")).0
}

fn store_lanes(e: &mut Entry, lanes: &[Lane], other: &[serde_json::Value]) {
    match lanes_value(lanes, other) {
        Some(v) => e.extra.insert("lanes".into(), v),
        None => e.extra.remove("lanes"),
    };
}

/// Lane `id`'s place in `lanes` (none for "", a screen in no lane).
pub fn lane_index(lanes: &[Lane], id: &str) -> Option<usize> {
    if id.is_empty() {
        return None;
    }
    lanes.iter().position(|l| l.lane == id)
}

/// Lane `id` in `lanes` to change (a new empty one if there is none). A lane saved before 0.47
/// drops its screen fields: it is stored under its lane id alone from now on.
pub fn lane_mut<'a>(lanes: &'a mut Vec<Lane>, id: &str) -> &'a mut Lane {
    let i = lane_index(lanes, id).unwrap_or_else(|| {
        lanes.push(Lane::new(id));
        lanes.len() - 1
    });
    let l = &mut lanes[i];
    l.screen.clear();
    l.screen_name.clear();
    l
}

/// Lane `id` in `lanes` (see `lane_index`).
pub fn lane_for<'a>(lanes: &'a [Lane], id: &str) -> Option<&'a Lane> {
    lane_index(lanes, id).map(|i| &lanes[i])
}

/// The lane `id` (a screen's lane) follows while section number `at` (an index into the service's
/// sections) runs, and the section it came from: the latest section up to `at` that says anything
/// about the lane, if it is the section itself or its lane is kept. A "Show Main here" lane
/// answers for later sections too, so a kept lane before it doesn't come back.
pub fn effective_lane<'a>(sections: &'a [Section], at: usize, id: &str) -> Option<(usize, &'a Lane)> {
    let (j, lane) = (0..=at.min(sections.len().saturating_sub(1))).rev().find_map(|j| Some((j, lane_for(&sections[j].lanes, id)?)))?;
    (j == at || lane.keep).then_some((j, lane))
}

impl Section {
    /// How the sidebar and sources name it: the heading's place, "-" before the first.
    pub fn key(&self) -> String {
        self.id.clone()
    }
}

impl Entry {
    /// The picture or video its slides show over, if it has one of its own.
    pub fn background(&self) -> Option<&str> {
        self.extra.get("background")?.as_str()
    }

    /// Its own look (`set_item_template`), if it has one.
    pub fn template(&self) -> Option<&str> {
        self.extra.get("template")?.as_str()
    }

    pub fn set_template(&mut self, path: Option<&str>) {
        match path {
            Some(p) => self.extra.insert("template".into(), p.into()),
            None => self.extra.remove("template"),
        };
    }

    pub fn new(name: &str, src: &str) -> Entry {
        Entry { name: if name.is_empty() { "Item".into() } else { name.into() }, src: src.into(), ..Default::default() }
    }

    pub fn team_item_id(&self) -> Option<&str> {
        self.extra.get("team_item_id").and_then(serde_json::Value::as_str)
    }

    pub fn is_section(&self) -> bool {
        self.src.starts_with("section:")
    }

    /// A heading's kind (from its name, if it was saved before kinds).
    pub fn section_kind(&self) -> SectionKind {
        self.extra.get("kind").and_then(|k| k.as_str()).and_then(SectionKind::parse).unwrap_or_else(|| SectionKind::guess(&self.name))
    }
}

pub fn day(date: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

/// The day a week later ("2026-12-13" for "2026-12-06").
pub fn next_week(date: &str) -> Option<String> {
    day(date).map(|d| (d + chrono::Duration::days(7)).format("%Y-%m-%d").to_string())
}

impl List {
    /// Works in sections, with lanes and loops: a dated service, or a presentation's own list.
    pub fn is_service(&self) -> bool {
        self.is_dated() || self.presentation().is_some()
    }

    /// A service on the calendar (a presentation's own list has no day).
    pub fn is_dated(&self) -> bool {
        self.date.is_some()
    }

    /// The presentation this list belongs to (its document id), when the list holds a presentation's sections.
    pub fn presentation(&self) -> Option<&str> {
        self.extra.get(PRESENTATION)?.as_str().filter(|id| !id.is_empty())
    }

    /// Whether this is the list of the presentation at `path` with document id `doc`. A copy of the file keeps the
    /// document's id, so with both files there (`same_doc`) the list stays with the one it was made for.
    pub fn is_for_presentation(&self, path: &Path, doc: &str, same_doc: impl Fn(&Path) -> bool) -> bool {
        if self.presentation() != Some(doc) {
            return false;
        }
        let Some(file) = self.extra.get(PRESENTATION_FILE).and_then(|v| v.as_str()) else { return true };
        path.file_name().is_some_and(|n| n == file) || !same_doc(&path.with_file_name(file))
    }

    /// A presentation's own list as it starts: one section with all of its slides.
    pub fn for_presentation(id: String, doc: &str, name: &str, path: &Path) -> List {
        let mut heading = section_of_kind(SLIDES_SECTION, SectionKind::Other);
        heading.extra.insert("sid".into(), new_sid().into());
        let mut extra = serde_json::Map::new();
        extra.insert(PRESENTATION.into(), doc.into());
        extra.insert(PRESENTATION_FILE.into(), path.file_name().unwrap_or_default().to_string_lossy().into_owned().into());
        List { id, name: name.into(), items: vec![heading, Entry::new(name, &format!("file:{}", path.display()))], extra, ..Default::default() }
    }

    /// Whether slides of item `src` are changed right there: in a presentation's own list, the presentation itself
    /// and the groups its slides were moved into. Everywhere else a change is made on a new copy.
    pub fn edits_in_place(&self, src: &str) -> bool {
        let Some(doc) = self.presentation() else { return false };
        src.strip_prefix("file:").map(Path::new).filter(|p| churchshow::doc::is_native_path(p) && !crate::teams::is_cache_path(p))
            .and_then(churchshow::library::deck_facts).is_some_and(|f| f.service_clip || f.id == doc)
    }

    /// Whether a presentation's list still only says "all of the slides": nothing added, looped, laned or restyled.
    pub fn is_whole_presentation(&self) -> bool {
        let [heading, item] = self.items.as_slice() else { return false };
        heading.is_section() && heading.section_kind() == SectionKind::Other
            && heading.extra.keys().all(|k| k == "sid" || k == "kind")
            && item.src.starts_with("file:") && item.extra.is_empty() && item.screens.is_none()
    }

    /// The screens one of its items goes to (None: every screen). A service routes only by its lanes (the screen
    /// tabs), so its items' own Screens choices, left over from before, count for nothing; a playlist's count.
    pub fn screens_of(&self, e: &Entry) -> Option<Vec<String>> {
        e.screens.clone().filter(|_| !self.is_service())
    }

    /// What the sidebar shows: "Dec 6 · Sunday Morning", or the playlist's name.
    pub fn label(&self) -> String {
        match self.date.as_deref().and_then(day) {
            Some(d) => format!("{} · {}", d.format("%b %-d"), self.name),
            None => self.name.clone(),
        }
    }

    /// The heading over its slides: "Sunday Morning · Sunday, December 6 at 10:30 AM".
    pub fn title(&self) -> String {
        let Some(d) = self.date.as_deref().and_then(day) else { return self.name.clone() };
        let at = self.time.as_deref().and_then(|t| chrono::NaiveTime::parse_from_str(t, "%H:%M").ok()).map(|t| format!(" at {}", t.format("%-I:%M %p"))).unwrap_or_default();
        format!("{} · {}{at}", self.name, d.format("%A, %B %-d"))
    }

    /// Adds an item where new items go: before the Post-Service heading, if there is one.
    /// Adds an item where new items go: before a closing Loop section (Post-Service),
    /// else at the end.
    pub fn add(&mut self, item: Entry) {
        let sections = self.sections();
        let at = match sections.last() {
            Some(s) if s.kind == SectionKind::Loop && sections.len() > 1 => s.at.unwrap_or(self.items.len()),
            _ => self.items.len(),
        };
        self.items.insert(at, item);
    }

    /// The sections in order: items before the first heading (if any), then each heading
    /// with the items under it.
    pub fn sections(&self) -> Vec<Section> {
        let mut out = Vec::new();
        let first = self.items.iter().position(Entry::is_section).unwrap_or(self.items.len());
        if first > 0 {
            out.push(Section { id: "-".into(), at: None, name: "Items".into(), kind: SectionKind::Other, items: 0..first, every: LOOP_EVERY, countdown: false, opts: LoopOpts::default(), lanes: Vec::new() });
        }
        for (at, e) in self.items.iter().enumerate().filter(|(_, e)| e.is_section()) {
            let end = self.items[at + 1..].iter().position(Entry::is_section).map_or(self.items.len(), |n| at + 1 + n);
            let every = e.extra.get("every").and_then(|v| v.as_u64()).map_or(LOOP_EVERY, |v| v.clamp(2, 600) as u32);
            let countdown = e.extra.get("countdown").and_then(|v| v.as_bool()).unwrap_or(false);
            out.push(Section { id: sid_of(e, at), at: Some(at), name: e.name.clone(), kind: e.section_kind(), items: at + 1..end, every, countdown, opts: LoopOpts::from(e), lanes: heading_lanes(e) });
        }
        out
    }

    /// A section by its key (`Section::key`).
    pub fn section(&self, key: &str) -> Option<Section> {
        self.sections().into_iter().find(|s| s.key() == key)
    }

    /// Adds an item to a section (by key); with none, where it belongs: songs in the first
    /// Worship section, verses in the first Message section, anything else before
    /// Post-Service. A section that's gone is an error: the item never goes somewhere else instead.
    pub fn add_in(&mut self, item: Entry, key: Option<&str>) -> anyhow::Result<()> {
        let sections = self.sections();
        let target = match key {
            Some(k) => Some(sections.iter().find(|s| s.key() == k).ok_or_else(|| anyhow::anyhow!("That section isn't there any more. Choose another one and try again."))?),
            None => {
                let kind = if item.src.starts_with("song:") {
                    Some(SectionKind::Worship)
                } else if item.src.starts_with("scripture:") {
                    Some(SectionKind::Message)
                } else {
                    None
                };
                kind.and_then(|k| sections.iter().find(|s| s.kind == k))
            }
        };
        match target {
            Some(s) => self.items.insert(s.items.end, item),
            None => self.add(item),
        }
        Ok(())
    }

    /// Adds a presentation to a service, optionally immediately after an existing item.
    /// A stale section or item is an error, even if the service still exists.
    pub fn attach_presentation(&mut self, item: Entry, section: Option<&str>, after: Option<(usize, &Entry)>) -> anyhow::Result<()> {
        anyhow::ensure!(self.is_service(), "Choose a service");
        let section_items = section.map(|key| self.section(key).ok_or_else(|| anyhow::anyhow!("That section isn't there any more"))).transpose()?;
        if let Some((at, expected)) = after {
            anyhow::ensure!(self.items.get(at).is_some_and(|entry| entry == expected && !entry.is_section())
                && section_items.as_ref().is_none_or(|section| section.items.contains(&at)), "The selected item changed. Select it again");
            self.items.insert(at + 1, item);
        } else {
            self.add_in(item, section)?;
        }
        Ok(())
    }

    /// Sources held by this list, including items on every screen lane.
    pub fn item_sources(&self) -> impl Iterator<Item = &str> {
        let lanes = self.items.iter().filter(|entry| entry.is_section()).flat_map(|entry| {
            entry.extra.get("lanes").and_then(serde_json::Value::as_array).into_iter().flatten()
                .flat_map(|lane| lane["items"].as_array().into_iter().flatten())
                .filter_map(|item| item["src"].as_str())
        });
        self.items.iter().map(|entry| entry.src.as_str()).chain(lanes)
    }

    /// Changes a section heading (by key): its name, kind, loop time or countdown.
    pub fn set_section(&mut self, key: &str, name: Option<&str>, kind: Option<SectionKind>, every: Option<u32>, countdown: Option<bool>) -> anyhow::Result<()> {
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        let e = &mut self.items[at];
        if let Some(n) = name.map(str::trim) {
            anyhow::ensure!(!n.is_empty() && n.chars().count() <= 60, "give the section a name");
            e.name = n.into();
            e.src = format!("section:{n}");
        }
        if let Some(k) = kind {
            e.extra.insert("kind".into(), k.key().into());
        }
        if let Some(s) = every {
            e.extra.insert("every".into(), s.clamp(2, 600).into());
        }
        if let Some(c) = countdown {
            e.extra.insert("countdown".into(), c.into());
        }
        Ok(())
    }

    /// When the section is planned to start ("HH:MM", heading field "starts"). Only a note: nothing starts by itself.
    pub fn section_start(&self, key: &str) -> Option<String> {
        self.items.get(self.section(key)?.at?)?.extra.get("starts").and_then(|v| v.as_str()).and_then(clock)
    }

    /// Sets the time a section is planned to start, as typed ("12:00 PM"); empty takes it away.
    pub fn set_section_start(&mut self, key: &str, typed: &str) -> anyhow::Result<()> {
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("That section isn't there any more. Choose another one and try again."))?;
        if typed.trim().is_empty() {
            self.items[at].extra.remove("starts");
            return Ok(());
        }
        let time = clock(typed).ok_or_else(|| anyhow::anyhow!("“{}” isn't a time. Type it like 12:00 PM.", typed.trim()))?;
        self.items[at].extra.insert("starts".into(), time.into());
        Ok(())
    }

    /// Changes the day and the start time of a dated service (an empty time: none).
    pub fn set_when(&mut self, date: &str, time: &str) -> anyhow::Result<()> {
        anyhow::ensure!(day(date).is_some(), "Pick a day for the service.");
        let time = match time.trim() {
            "" => None,
            t => Some(clock(t).ok_or_else(|| anyhow::anyhow!("“{t}” isn't a time. Type it like 10:30 AM."))?),
        };
        (self.date, self.time) = (Some(date.to_string()), time);
        Ok(())
    }

    /// The sections something can be put in: the open one (`first`) first, the rest in their order.
    pub fn places(&self, first: Option<&str>) -> Vec<Section> {
        let mut sections = self.sections();
        if let Some(i) = first.and_then(|k| sections.iter().position(|s| s.key() == k)) {
            sections[..=i].rotate_right(1);
        }
        sections
    }

    /// Whether adding needs a section: a service with headings. Church Show asks instead of guessing.
    pub fn needs_section(&self) -> bool {
        self.is_service() && self.items.iter().any(Entry::is_section)
    }

    /// The section's own vMix choice (heading field "vmix": {"shows", "sound"}), if it has one.
    pub fn vmix_of(&self, key: &str) -> Option<&serde_json::Value> {
        self.items.get(self.section(key)?.at?)?.extra.get("vmix")
    }

    /// Sets (or, with None, clears) one part of a section's own vMix choice ("shows" or "sound").
    pub fn set_vmix(&mut self, key: &str, field: &str, value: Option<serde_json::Value>) -> anyhow::Result<()> {
        anyhow::ensure!(matches!(field, "shows" | "sound"), "unknown vMix field");
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        let extra = &mut self.items[at].extra;
        let mut m = extra.get("vmix").and_then(|v| v.as_object().cloned()).unwrap_or_default();
        match value {
            Some(v) => m.insert(field.into(), v),
            None => m.remove(field),
        };
        if m.is_empty() {
            extra.remove("vmix");
        } else {
            extra.insert("vmix".into(), m.into());
        }
        Ok(())
    }

    /// The one-time change to the one routing model (docs/screen-lanes.md): a service item set to only some
    /// screens, without Main, moves into those screens' lanes for its section. An item that had Main ticked
    /// stays on Main with its screen choice cleared (no lane copy). Items for every screen, items before the
    /// first section and screens this computer doesn't have are left alone (services ignore per-item screens
    /// anyway). Runs once per service (a marker on the service), and only where this computer has screens to
    /// name. Returns how many items moved and the names of the screens that got them. Playlists are never touched.
    pub fn convert_screens(&mut self, here: &[Screen]) -> (usize, Vec<String>) {
        let mut names: Vec<String> = Vec::new();
        let named = here.iter().any(|s| s.id != "main" && !s.lane.is_empty());
        if !self.is_service() || !named || self.extra.get("lanes_converted").and_then(|v| v.as_bool()) == Some(true) {
            return (0, names);
        }
        self.extra.insert("lanes_converted".into(), true.into());
        let sections = self.sections();
        let mut moved = 0;
        let mut remove = Vec::new();
        for index in 0..self.items.len() {
            if self.items[index].is_section() {
                continue;
            }
            let Some(chosen) = self.items[index].screens.clone() else { continue };
            let Some(section) = sections.iter().find(|s| s.items.contains(&index) && s.at.is_some()) else { continue };
            let all = chosen.iter().any(|c| c == "main") && here.iter().all(|s| chosen.contains(&s.id));
            if all {
                continue;
            }
            if chosen.iter().any(|c| c == "main") {
                self.items[index].screens = None;
                continue;
            }
            // One copy per lane, however many of its screens were ticked; a screen in no lane is left alone.
            let mut targets: Vec<&Screen> = Vec::new();
            for s in here.iter().filter(|s| chosen.contains(&s.id) && !s.lane.is_empty()) {
                if !targets.iter().any(|t| t.lane == s.lane) {
                    targets.push(s);
                }
            }
            if targets.is_empty() {
                continue;
            }
            let mut item = self.items[index].clone();
            item.screens = None;
            // All its lanes or none: a lane that can't be written leaves the item as it was.
            let heading = section.at.map(|at| self.items[at].clone());
            if targets.iter().any(|t| self.lane_add(&section.key(), &t.lane, item.clone()).is_err()) {
                if let (Some(at), Some(h)) = (section.at, heading) {
                    self.items[at] = h;
                }
                continue;
            }
            moved += 1;
            remove.push(index);
            for t in targets {
                if !names.contains(&t.name) {
                    names.push(t.name.clone());
                }
            }
        }
        for i in remove.into_iter().rev() {
            self.items.remove(i);
        }
        (moved, names)
    }

    /// Main's Loop switch: on makes the section a Loop section (its slides go round on its timer); off gives it
    /// back the kind its name suggests (Other if that would be Loop), so the clicker moves its slides.
    pub fn set_looping(&mut self, key: &str, on: bool) -> anyhow::Result<()> {
        let s = self.section(key).filter(|s| s.at.is_some()).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        let kind = match (on, s.kind) {
            (true, _) => SectionKind::Loop,
            (false, SectionKind::Loop) => match SectionKind::guess(&s.name) {
                SectionKind::Loop => SectionKind::Other,
                k => k,
            },
            (false, k) => k,
        };
        self.set_section(key, None, Some(kind), None, None)
    }

    /// Sets one Loop Options field on a section heading (by key).
    pub fn set_loop_opt(&mut self, key: &str, field: &str, value: serde_json::Value) -> anyhow::Result<()> {
        anyhow::ensure!(matches!(field, "shuffle" | "videos" | "at_end" | "countdown_at" | "at_start"), "unknown loop option");
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        self.items[at].extra.insert(field.into(), value);
        Ok(())
    }

    fn item_mut(&mut self, index: usize) -> anyhow::Result<&mut Entry> {
        self.items.get_mut(index).filter(|e| !e.is_section()).ok_or_else(|| anyhow::anyhow!("that item isn't there any more"))
    }

    /// Sets an item's background (a picture or video path; None takes it away).
    pub fn set_item_background(&mut self, index: usize, path: Option<&str>) -> anyhow::Result<()> {
        let e = self.item_mut(index)?;
        match path {
            Some(p) => e.extra.insert("background".into(), p.into()),
            None => e.extra.remove("background"),
        };
        Ok(())
    }

    /// Puts `with` in the place of an item. It keeps the item's screens and loop timing.
    pub fn replace_item(&mut self, index: usize, mut with: Entry) -> anyhow::Result<()> {
        let old = self.item_mut(index)?;
        with.screens = old.screens.take();
        // Its ids too: it's the same item, showing something else.
        for key in ["loop_secs", "loop_skip", "team_item_id", "planner_item_id"] {
            if let Some(v) = old.extra.remove(key) {
                with.extra.insert(key.into(), v);
            }
        }
        *old = with;
        Ok(())
    }

    /// Sets an item's own look (a presentation whose first text slide restyles all its slides), or None.
    pub fn set_item_template(&mut self, index: usize, path: Option<&str>) -> anyhow::Result<()> {
        self.item_mut(index)?.set_template(path);
        Ok(())
    }

    /// Sets an item's own loop timing: show for `secs` (None: the loop's time), or skip it.
    pub fn set_item_loop(&mut self, index: usize, secs: Option<Option<u32>>, skip: Option<bool>) -> anyhow::Result<()> {
        let e = self.item_mut(index)?;
        match secs {
            Some(Some(s)) => {
                e.extra.insert("loop_secs".into(), s.clamp(2, 600).into());
            }
            Some(None) => {
                e.extra.remove("loop_secs");
            }
            None => {}
        }
        if let Some(k) = skip {
            if k { e.extra.insert("loop_skip".into(), true.into()) } else { e.extra.remove("loop_skip") };
        }
        Ok(())
    }

    /// Adds a section heading after another section (by key), or at the end.
    pub fn add_section(&mut self, name: &str, kind: SectionKind, after: Option<&str>) -> anyhow::Result<String> {
        let name = name.trim();
        anyhow::ensure!(!name.is_empty() && name.chars().count() <= 60, "give the section a name");
        let at = after.and_then(|k| self.section(k)).map_or(self.items.len(), |s| s.items.end);
        let e = section_of_kind(name, kind);
        let id = sid_of(&e, at);
        self.items.insert(at, e);
        Ok(id)
    }

    /// Takes out a section heading (by key); its items join the section before.
    pub fn remove_section(&mut self, key: &str) -> anyhow::Result<()> {
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        self.items.remove(at);
        Ok(())
    }

    /// Moves a section (heading and items) one place up (-1) or down (1).
    pub fn move_section(&mut self, key: &str, by: i32) -> anyhow::Result<()> {
        let sections: Vec<Section> = self.sections().into_iter().filter(|s| s.at.is_some()).collect();
        let i = sections.iter().position(|s| s.key() == key).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        let j = i as i32 + by;
        if j < 0 || j as usize >= sections.len() {
            return Ok(());
        }
        let (a, b) = if by < 0 { (&sections[j as usize], &sections[i]) } else { (&sections[i], &sections[j as usize]) };
        // Swap two neighbouring blocks: a (first) and b (second).
        let (start, mid, end) = (a.at.unwrap(), b.at.unwrap(), b.items.end);
        self.items[start..end].rotate_left(mid - start);
        Ok(())
    }

    /// Lanes saved before 0.47 that name one of `screens` (screen id, lane id) by id go to that
    /// screen's lane (0.46 found a lane by its screen's id before its name).
    pub fn stamp_lanes(&mut self, screens: &[(String, String)]) {
        for e in self.items.iter_mut().filter(|e| e.is_section()) {
            let (mut lanes, other) = read_lanes(e.extra.get("lanes"));
            let mut changed = false;
            for l in lanes.iter_mut().filter(|l| l.is_legacy()) {
                if let Some((_, lane)) = screens.iter().find(|(id, _)| *id == l.screen) {
                    l.lane = lane.clone();
                    l.screen.clear();
                    l.screen_name.clear();
                    changed = true;
                }
            }
            if changed {
                store_lanes(e, &lanes, &other);
            }
        }
    }

    /// A section's lane by its lane id.
    pub fn lane(&self, key: &str, lane: &str) -> Option<Lane> {
        self.section(key)?.lanes.into_iter().find(|l| l.lane == lane)
    }

    /// Changes a section's lane `lane` (a lane id; a new empty one if the section has none).
    pub fn edit_lane<T>(&mut self, key: &str, lane: &str, f: impl FnOnce(&mut Lane) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        anyhow::ensure!(!lane.is_empty(), "that screen isn't in a lane");
        let (mut lanes, other) = read_lanes(self.items[at].extra.get("lanes"));
        let out = f(lane_mut(&mut lanes, lane))?;
        store_lanes(&mut self.items[at], &lanes, &other);
        Ok(out)
    }

    /// Takes lane `lane` out of a section (its screens show Main there again).
    pub fn remove_lane(&mut self, key: &str, lane: &str) -> anyhow::Result<()> {
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        let (mut lanes, other) = read_lanes(self.items[at].extra.get("lanes"));
        if let Some(i) = lane_index(&lanes, lane) {
            lanes.remove(i);
        }
        store_lanes(&mut self.items[at], &lanes, &other);
        Ok(())
    }

    /// Adds an item to the end of a section's lane `lane`.
    pub fn lane_add(&mut self, key: &str, lane: &str, item: Entry) -> anyhow::Result<()> {
        self.edit_lane(key, lane, |l| {
            l.mode = LaneMode::Items;
            l.items.push(item);
            Ok(())
        })
    }

    /// Sets one item's "Don't show on stage" choice.
    pub fn set_item_no_stage(&mut self, index: usize, on: bool) -> anyhow::Result<()> {
        let e = self.item_mut(index)?;
        if on { e.extra.insert("nostage".into(), true.into()) } else { e.extra.remove("nostage") };
        Ok(())
    }

    /// The template (its file) that restyles a section's slides on Main (heading field "template"; "" = none).
    pub fn section_template(&self, key: &str) -> String {
        self.section(key).and_then(|s| s.at).and_then(|at| self.items[at].extra.get("template")?.as_str().map(str::to_string)).unwrap_or_default()
    }

    /// Sets a section's template ("" = the slides' own look).
    pub fn set_section_template(&mut self, key: &str, path: &str) -> anyhow::Result<()> {
        let at = self.section(key).and_then(|s| s.at).ok_or_else(|| anyhow::anyhow!("that section isn't there any more"))?;
        let e = &mut self.items[at];
        if path.is_empty() { e.extra.remove("template") } else { e.extra.insert("template".into(), path.into()) };
        Ok(())
    }

    /// The section headings, in order.
    pub fn headings(&self) -> Vec<&str> {
        self.items.iter().filter(|e| e.is_section()).map(|e| e.name.as_str()).collect()
    }

    /// The section item `index` is in ("" before the first heading).
    pub fn section_of(&self, index: usize) -> &str {
        self.items[..index.min(self.items.len())].iter().rev().find(|e| e.is_section()).map_or("", |e| e.name.as_str())
    }

    /// Moves an item to the end of a section (its heading is made if it's missing).
    /// `section` is the section's key (two sections can share a name); a name is still understood (made if missing).
    pub fn move_to_section(&mut self, index: usize, target: &str) -> anyhow::Result<()> {
        anyhow::ensure!(index < self.items.len() && !self.items[index].is_section(), "no such item");
        let by_key = self.section(target).and_then(|s| s.at);
        let section_name = target;
        let item = self.items.remove(index);
        let by_key = by_key.map(|at| if at > index { at - 1 } else { at });
        let head = match by_key.or_else(|| self.items.iter().position(|e| e.is_section() && e.name == section_name)) {
            Some(h) => h,
            None => {
                self.items.push(section(section_name));
                self.items.len() - 1
            }
        };
        let end = self.items[head + 1..].iter().position(Entry::is_section).map_or(self.items.len(), |n| head + 1 + n);
        self.items.insert(end, item);
        Ok(())
    }

    /// When it starts (Unix seconds, this computer's clock), if it has a day and time.
    pub fn start(&self) -> Option<i64> {
        crate::countdown::start_of(self.date.as_deref()?, self.time.as_deref()?)
    }

    /// Runs `f` on every item: the sections' headings, the items under them and the ones in their lanes.
    pub fn for_each_entry(&mut self, mut f: impl FnMut(&mut Entry) -> anyhow::Result<()>) -> anyhow::Result<()> {
        for e in &mut self.items {
            f(e)?;
            if e.is_section() {
                let (mut lanes, other) = read_lanes(e.extra.get("lanes"));
                if lanes.is_empty() {
                    continue;
                }
                for item in lanes.iter_mut().flat_map(|l| &mut l.items) {
                    f(item)?;
                }
                store_lanes(e, &lanes, &other);
            }
        }
        Ok(())
    }

    /// The same service on another day (a new id; same name, time and items).
    pub fn copy_to(&self, date: Option<&str>) -> List {
        List { id: churchshow::doc::new_id(), date: date.map(str::to_string), ..self.clone() }
    }
}

/// A service's one-time move into lanes (`List::convert_screens`), as the notice and its Undo and Redo need it.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub after: List,
    /// The service as it was, with the marker, so it is never converted again.
    pub undone: List,
    pub moved: usize,
    /// The screens that got lanes.
    pub screens: Vec<String>,
}

/// The conversion of `before` on a computer with screens `here` (None when nothing changes).
pub fn conversion(before: &List, here: &[Screen]) -> Option<Conversion> {
    let mut after = before.clone();
    let (moved, screens) = after.convert_screens(here);
    if after == *before {
        return None;
    }
    let mut undone = before.clone();
    undone.extra.insert("lanes_converted".into(), true.into());
    Some(Conversion { after, undone, moved, screens })
}

/// One Undo or Redo of a conversion: `to`, if the stored service is still `from` (None: it changed since, so nothing is done).
pub fn swap_if_unchanged(stored: Option<&List>, from: &List, to: &List) -> Option<List> {
    (stored == Some(from)).then(|| to.clone())
}

/// Each slide's stored entry and its section (`Section::key`, and name), given each
/// slide's (source, item): items that couldn't load are left out of the slides, so each
/// is matched by source, the n-th copy to the n-th copy.
pub fn entries_for_slides<'a>(items: &'a [Entry], slides: impl Iterator<Item = (&'a str, usize)>) -> Vec<Option<(String, &'a str, &'a Entry)>> {
    use std::collections::HashMap;
    let mut by_source: HashMap<(&str, usize), (String, &str, &Entry)> = HashMap::new();
    let (mut key, mut sect, mut seen) = ("-".to_string(), "", HashMap::<&str, usize>::new());
    for (at, e) in items.iter().enumerate() {
        if e.is_section() {
            key = sid_of(e, at);
            sect = &e.name;
            continue;
        }
        let n = seen.entry(e.src.as_str()).or_default();
        by_source.insert((e.src.as_str(), *n), (key.clone(), sect, e));
        *n += 1;
    }
    let mut copy: HashMap<&str, (usize, usize)> = HashMap::new();
    slides
        .map(|(src, item)| {
            let slot = copy.entry(src).or_insert((usize::MAX, 0));
            if slot.0 != item {
                if slot.0 != usize::MAX {
                    slot.1 += 1;
                }
                slot.0 = item;
            }
            by_source.get(&(src, slot.1)).cloned()
        })
        .collect()
}

/// A typed time ("10:30", "7:00 PM", "7pm") as 24-hour "HH:MM".
pub fn clock(t: &str) -> Option<String> {
    let t = t.trim().to_uppercase().replace('.', "");
    let mut t = t.replace("AM", " AM").replace("PM", " PM").split_whitespace().collect::<Vec<_>>().join(" ");
    // "7 PM": no minutes, which the parser needs.
    if !t.contains(':') {
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        t.insert_str(digits, ":00");
    }
    ["%H:%M", "%I:%M %p"].iter().find_map(|f| chrono::NaiveTime::parse_from_str(&t, f).ok()).map(|x| x.format("%H:%M").to_string())
}

/// Whether a service is today or later (by this computer's calendar); None for a playlist.
pub fn upcoming(l: &List) -> Option<bool> {
    let d = l.date.as_deref().and_then(day)?;
    Some(d >= chrono::Local::now().date_naive())
}

/// Whether a service is under way: it's today (by this computer's clock) and its start time has come.
/// It stays current for the rest of the day. A service with no start time never is.
/// The one service that's Current now: of today's services whose start time has passed, the one that started
/// last (a 9:00 and an 11:00 service: the 11:00 one from 11:00 on).
pub fn current_id(lists: &[List]) -> Option<String> {
    current_in(lists, chrono::Local::now().naive_local())
}

fn current_in(lists: &[List], now: chrono::NaiveDateTime) -> Option<String> {
    lists.iter().filter_map(|l| started_today(l, now).map(|t| (t, l))).max_by_key(|(t, _)| *t).map(|(_, l)| l.id.clone())
}

/// When a service started today, if it has.
fn started_today(l: &List, now: chrono::NaiveDateTime) -> Option<chrono::NaiveTime> {
    let d = l.date.as_deref().and_then(day)?;
    let t = l.time.as_deref().and_then(clock).and_then(|t| chrono::NaiveTime::parse_from_str(&t, "%H:%M").ok())?;
    (d == now.date() && now.time() >= t).then_some(t)
}

/// How a new service starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    /// Pre-Service, Service and Post-Service headings.
    Sections,
    /// A copy of the most recent service before this date.
    Last,
    Empty,
}

/// A new service (not yet stored).
pub fn new_service(lists: &[List], name: &str, date: Option<&str>, time: Option<&str>, start: Start) -> anyhow::Result<List> {
    new_service_with_sections(lists, name, date, time, start, || {
        crate::servicesections::read().iter().map(start_heading).collect()
    })
}

pub fn new_service_with_sections(
    lists: &[List], name: &str, date: Option<&str>, time: Option<&str>, start: Start,
    sections: impl FnOnce() -> Vec<Entry>,
) -> anyhow::Result<List> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty() && name.chars().count() <= 80, "give the service a name");
    if let Some(d) = date {
        anyhow::ensure!(day(d).is_some(), "that isn't a date");
    }
    let time = match time.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => Some(clock(t).ok_or_else(|| anyhow::anyhow!("enter the start time like 10:30 or 7:00 PM"))?),
        None => None,
    };
    let items = match start {
        Start::Sections => sections(),
        Start::Empty => Vec::new(),
        Start::Last => lists
            .iter()
            .filter(|l| l.is_dated() && (date.is_none() || l.date.as_deref() < date))
            .max_by(|a, b| (&a.date, &a.time).cmp(&(&b.date, &b.time)))
            .map(|l| l.items.clone())
            .unwrap_or_else(sections),
    };
    Ok(List { id: churchshow::doc::new_id(), name: name.into(), items, date: date.map(str::to_string), time, ..Default::default() })
}

// ------------------------------------------------------------------ storage

#[cfg(not(test))]
fn path() -> PathBuf {
    churchshow::platform::app_dir().join("playlists.json")
}

/// Tests never read or write the real services.
#[cfg(test)]
fn path() -> PathBuf {
    std::env::temp_dir().join(format!("church-show-test-playlists-{}.json", std::process::id()))
}

/// Church Show 0.30 to 0.32 kept a service's day in its name too ("Sunday (2026-12-06)"),
/// and 0.29 and earlier could drop the date field while syncing: the day goes back in the
/// date and out of the name. Returns whether anything changed.
pub fn tidy(lists: &mut [List]) -> bool {
    let mut changed = false;
    for l in lists.iter_mut() {
        if l.date.is_none() && l.presentation().is_none() {
            let found = l.name.match_indices(" (").filter_map(|(i, _)| l.name[i + 2..].get(..10).filter(|d| day(d).is_some() && l.name[i + 12..].starts_with(')')).map(str::to_string)).next();
            if found.is_some() {
                l.date = found;
                changed = true;
            }
        }
        if let Some(d) = &l.date {
            let tag = format!(" ({d})");
            if l.name.contains(&tag) {
                l.name = l.name.replace(&tag, "");
                changed = true;
            }
        }
        if l.id.is_empty() {
            changed = true;
        }
        // Every section heading gets its lasting id.
        for e in l.items.iter_mut().filter(|e| e.is_section()) {
            if e.extra.get("sid").and_then(|v| v.as_str()).is_none_or(str::is_empty) {
                e.extra.insert("sid".into(), new_sid().into());
                changed = true;
            }
        }
    }
    changed
}

/// The services file as last read: its path, when it was changed and its size, and what it holds. Reading the lists is
/// done in many places (some while presenting); the file is read and parsed again only when it changed on disk (by
/// a save here, sync or anything else).
type Cached = (std::path::PathBuf, std::time::SystemTime, u64, Vec<List>);
static FILE_CACHE: std::sync::Mutex<Option<Cached>> = std::sync::Mutex::new(None);

fn read_file(file: &Path) -> anyhow::Result<Vec<List>> {
    let meta = std::fs::metadata(file)?;
    let stamp = (meta.modified()?, meta.len());
    let mut cache = FILE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, m, l, lists)) = cache.as_ref()
        && p == file && (*m, *l) == stamp
    {
        return Ok(lists.clone());
    }
    let lists: Vec<List> = serde_json::from_slice(&std::fs::read(file)?)?;
    *cache = Some((file.to_path_buf(), stamp.0, stamp.1, lists.clone()));
    Ok(lists)
}

fn read_raw() -> Vec<List> {
    match read_file(&path()) {
        Ok(lists) => lists,
        Err(e) => {
            // Damaged or from a newer version: a copy is kept (playlists.json.bad-…) before anything can save over it.
            if let Some(keep) = churchshow::safewrite::keep_damaged(&path()) {
                eprintln!("warning: services couldn't be read ({e}); a copy is kept at {}", keep.display());
            }
            Vec::new()
        }
    }
}

/// Recheck a running service by id. A read failure cannot confirm that it was removed.
pub fn running_service(id: &str) -> anyhow::Result<Option<(List, LibraryScope)>> {
    Ok(running_list(id)?.filter(|(list, _)| list.is_service()))
}

/// Recheck the service or playlist on Main by id, as `running_service` does.
pub fn running_list(id: &str) -> anyhow::Result<Option<(List, LibraryScope)>> {
    let personal = read_personal_checked()?;
    let found = personal.into_iter().find(|list| list.id == id)
        .map(|list| (list, LibraryScope::Personal))
        .or_else(|| crate::teams::lists().into_iter().find(|list| list.id == id)
            .map(|list| (list, LibraryScope::Team)));
    Ok(project_playback(found))
}

/// Section and lane templates that point at a removed template go back to none
/// (`same` says whether a stored path is that template). True if anything changed.
pub fn forget_template(lists: &mut [List], same: impl Fn(&str) -> bool) -> bool {
    let mut changed = false;
    for e in lists.iter_mut().flat_map(|l| l.items.iter_mut()) {
        if e.extra.get("template").and_then(|v| v.as_str()).is_some_and(&same) {
            e.extra.remove("template");
            changed = true;
        }
        for lane in e.extra.get_mut("lanes").and_then(|v| v.as_array_mut()).into_iter().flatten() {
            if lane.get("template").and_then(|v| v.as_str()).is_some_and(&same) {
                lane.as_object_mut().map(|o| o.remove("template"));
                changed = true;
            }
        }
    }
    changed
}

/// Personal lists alone, for personal sync and project archives.
pub fn read_personal() -> Vec<List> {
    let mut lists = read_raw();
    tidy(&mut lists);
    lists
}

fn append_team_lists(lists: &mut Vec<List>) {
    let team = crate::teams::lists();
    let existing: std::collections::HashSet<_> = lists.iter().map(|list| list.id.clone()).collect();
    lists.extend(team.into_iter().filter(|list| list.is_service() && !existing.contains(&list.id)));
}

pub fn read() -> Vec<List> {
    let mut lists = read_personal();
    append_team_lists(&mut lists);
    lists
}

fn write(lists: &[List]) -> anyhow::Result<()> {
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    // Read again next time (a write within the same instant and size would look unchanged).
    *FILE_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(lists)?)?;
    *FILE_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

static LIST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn read_personal_checked() -> anyhow::Result<Vec<List>> {
    let mut lists = match read_file(&path()) {
        Ok(lists) => lists,
        Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    tidy(&mut lists);
    Ok(lists)
}

/// Checks references while holding the same lock as local service edits.
pub fn inspect<T>(f: impl FnOnce(&[List]) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let _guard = LIST_LOCK.lock().unwrap();
    let mut lists = read_personal_checked()?;
    append_team_lists(&mut lists);
    f(&lists)
}

/// Applies a private library change. The personal sync protocol cannot write team services.
pub fn update_personal<T>(f: impl FnOnce(&mut Vec<List>) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let _guard = LIST_LOCK.lock().unwrap();
    let mut lists = read_personal_checked()?;
    let before = lists.clone();
    let out = f(&mut lists)?;
    assign_ids(&mut lists);
    crate::teams::validate_personal_changes(&before, &lists)?;
    write(&lists)?;
    Ok(out)
}

fn assign_ids(lists: &mut [List]) {
    for list in lists.iter_mut().filter(|list| list.id.is_empty()) {
        list.id = churchshow::doc::new_id();
    }
}

/// Applies a workspace change to one library under the existing edit lock.
pub fn update<T>(f: impl FnOnce(&mut Vec<List>) -> anyhow::Result<T>) -> anyhow::Result<T> {
    let step = std::time::Instant::now();
    let _guard = LIST_LOCK.lock().unwrap();
    crate::slow("service change: waiting for another change", step);
    let step = std::time::Instant::now();
    let mut lists = read_personal_checked()?;
    crate::slow("service change: reading services", step);
    let personal = lists.clone();
    append_team_lists(&mut lists);
    let team = lists[personal.len()..].to_vec();
    let team_ids: std::collections::HashSet<_> = team.iter().map(|list| list.id.as_str()).collect();
    let out = f(&mut lists)?;
    assign_ids(&mut lists);
    let (new_team, new_personal): (Vec<_>, Vec<_>) =
        lists.into_iter().partition(|list| team_ids.contains(list.id.as_str()));
    anyhow::ensure!(new_team == team || new_personal == personal, "Make changes to one library at a time.");
    if new_team != team {
        crate::teams::queue_changes(&team, &new_team)?;
    } else {
        crate::teams::validate_personal_changes(&personal, &new_personal)?;
        write(&new_personal)?;
    }
    Ok(out)
}

/// Stores what `read` tidies (ids, and days out of names), if anything.
pub fn tidy_stored() -> anyhow::Result<()> {
    if tidy(&mut read_raw()) {
        update_personal(|_| Ok(()))?;
    }
    Ok(())
}

/// A target like "abc#3": the list's id and, after `#`, one of its sections (`Section::key`).
pub fn split_key(key: &str) -> (&str, Option<&str>) {
    match key.split_once('#') {
        Some((id, s)) => (id, Some(s)),
        None => (key, None),
    }
}

/// Where a list is, by its id or by its name (playlists saved before they had ids).
pub fn position(lists: &[List], key: &str) -> anyhow::Result<usize> {
    lists.iter().position(|l| l.id == key).or_else(|| lists.iter().position(|l| l.name == key)).ok_or_else(|| anyhow::anyhow!("that playlist isn't there any more"))
}

/// A list by its id, or by its name (playlists saved before they had ids).
pub fn find(key: &str) -> Option<List> {
    let lists = read();
    let i = lists.iter().position(|l| l.id == key).or_else(|| lists.iter().position(|l| l.name == key))?;
    lists.into_iter().nth(i)
}

/// A live deck can hold the old version of the item on a screen.
pub fn find_playback(key: &str) -> Option<List> {
    find_playback_scoped(key).map(|(list, _)| list)
}

pub fn find_playback_scoped(key: &str) -> Option<(List, LibraryScope)> {
    project_playback(find_scoped(key))
}

pub fn find_scoped(key: &str) -> Option<(List, LibraryScope)> {
    let mut lists = read_personal();
    let personal_count = lists.len();
    append_team_lists(&mut lists);
    let index = position(&lists, key).ok()?;
    let scope = if index < personal_count { LibraryScope::Personal } else { LibraryScope::Team };
    lists.into_iter().nth(index).map(|list| (list, scope))
}

fn project_playback(found: Option<(List, LibraryScope)>) -> Option<(List, LibraryScope)> {
    let (mut list, scope) = found?;
    crate::team_live::project(&mut list, scope);
    Some((list, scope))
}

/// Upcoming services soonest first, then playlists, then past services newest first.
pub fn sorted() -> Vec<List> {
    let mut lists = read();
    let rank = |l: &List| match upcoming(l) {
        Some(true) => 0,
        None => 1,
        Some(false) => 2,
    };
    lists.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| match rank(a) {
            0 => (&a.date, &a.time).cmp(&(&b.date, &b.time)),
            2 => (&b.date, &b.time).cmp(&(&a.date, &a.time)),
            _ => std::cmp::Ordering::Equal,
        })
    });
    lists
}

pub struct ServiceDestination {
    pub id: String,
    pub label: String,
    pub sections: Vec<ServiceDestinationSection>,
}

pub struct ServiceDestinationSection {
    pub key: String,
    pub name: String,
}

/// Every list but the presentations' own: services and playlists, as `sorted` orders them.
pub fn listed() -> Vec<List> {
    sorted().into_iter().filter(|l| l.presentation().is_none()).collect()
}

/// Where "Add to Service" can put something: the open service first (`open`, even a past one), then the upcoming ones
/// by day and time. Past services aren't offered, nor any `editable` says no to.
pub fn add_places(lists: Vec<List>, open: Option<&str>, editable: impl Fn(&str) -> bool) -> Vec<List> {
    let is_open = |l: &List| Some(l.id.as_str()) == open;
    let mut out: Vec<List> = lists.into_iter().filter(|l| l.is_service() && (is_open(l) || upcoming(l) == Some(true)) && editable(&l.id)).collect();
    out.sort_by_key(|l| !is_open(l));
    out
}

/// A 24-hour "HH:MM" as people read it: "12:00 PM".
pub fn clock_label(t: &str) -> String {
    chrono::NaiveTime::parse_from_str(t, "%H:%M").map_or_else(|_| t.to_string(), |t| t.format("%-I:%M %p").to_string())
}

/// Upcoming services in date and time order, with their sections in service order.
pub fn service_destinations(open: Option<&str>) -> Vec<ServiceDestination> {
    add_places(sorted(), open, crate::teams::can_edit_service).into_iter().map(|list| ServiceDestination {
        label: list.label(),
        sections: list.sections().into_iter().map(|section| ServiceDestinationSection {
            key: section.key(),
            name: section.name,
        }).collect(),
        id: list.id,
    }).collect()
}

#[cfg(test)]
mod tests {
    fn dated(id: &str, date: &str) -> super::List {
        super::List { id: id.into(), name: id.into(), date: Some(date.into()), ..Default::default() }
    }

    #[test]
    fn a_section_start_is_kept_cleared_and_copied() {
        let mut l = dated("s", "2099-01-04");
        let key = l.add_section("Worship", super::SectionKind::Worship, None).unwrap();
        assert_eq!(l.section_start(&key), None);
        l.set_section_start(&key, "12 pm").unwrap();
        assert_eq!(l.section_start(&key).as_deref(), Some("12:00"));
        let error = l.set_section_start(&key, "noonish").unwrap_err().to_string();
        assert!(error.contains("noonish") && error.contains("12:00 PM"));
        assert_eq!(l.section_start(&key).as_deref(), Some("12:00"), "a mistyped time changes nothing");
        let copy = l.copy_to(super::next_week("2099-01-04").as_deref());
        assert_eq!(copy.section_start(&key).as_deref(), Some("12:00"));
        l.set_section_start(&key, " ").unwrap();
        assert_eq!(l.section_start(&key), None);
        assert_eq!(super::clock_label("12:00"), "12:00 PM");
    }

    #[test]
    fn a_service_can_move_to_another_day_and_time() {
        let mut l = dated("s", "2099-01-04");
        l.set_when("2099-01-05", "7pm").unwrap();
        assert_eq!((l.date.as_deref(), l.time.as_deref()), (Some("2099-01-05"), Some("19:00")));
        assert!(l.set_when("2099-01-06", "late").is_err() && l.set_when("", "7pm").is_err());
        assert_eq!(l.date.as_deref(), Some("2099-01-05"));
        l.set_when("2099-01-05", "").unwrap();
        assert_eq!(l.time, None);
    }

    #[test]
    fn the_open_service_and_section_come_first() {
        let lists = || vec![dated("next", "2099-01-04"), dated("later", "2099-01-11"), super::List { id: "songs".into(), ..Default::default() }, dated("old", "2001-01-07"), dated("view-only", "2099-02-01")];
        let ids = |open| super::add_places(lists(), open, |id| id != "view-only").into_iter().map(|l| l.id).collect::<Vec<_>>();
        assert_eq!(ids(None), ["next", "later"]);
        assert_eq!(ids(Some("later")), ["later", "next"]);
        assert_eq!(ids(Some("old")), ["old", "next", "later"], "the open one is there even when it's past");
        assert_eq!(ids(Some("view-only")), ["next", "later"]);

        let mut l = dated("s", "2099-01-04");
        assert!(!l.needs_section());
        for n in ["Welcome", "Worship", "Message"] {
            l.add_section(n, super::SectionKind::guess(n), None).unwrap();
        }
        assert!(l.needs_section());
        let message = l.sections()[2].key();
        let names = |first: Option<&str>| l.places(first).into_iter().map(|s| s.name).collect::<Vec<_>>();
        assert_eq!(names(None), ["Welcome", "Worship", "Message"]);
        assert_eq!(names(Some(&message)), ["Message", "Welcome", "Worship"]);
    }

    #[test]
    fn a_presentations_list_works_like_a_service_without_a_day() {
        use super::{Entry, List, SectionKind};
        use std::path::Path;
        let path = Path::new("/lib/Easter (2026-04-05).bcog");
        let mut l = List::for_presentation("pres-d1".into(), "d1", "Easter (2026-04-05)", path);
        assert!(l.is_service() && !l.is_dated() && l.is_whole_presentation());
        assert_eq!(super::upcoming(&l), None);
        // A date in the presentation's name doesn't put it on the calendar.
        super::tidy(std::slice::from_mut(&mut l));
        assert_eq!((l.date.as_deref(), l.name.as_str()), (None, "Easter (2026-04-05)"));
        // The marker lasts through saving.
        let back: List = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
        assert_eq!(back.presentation(), Some("d1"));
        // A loop, a second section or a lane makes it more than the plain slides.
        let key = l.sections()[0].key();
        let mut looped = l.clone();
        looped.set_section(&key, None, Some(SectionKind::Loop), None, None).unwrap();
        assert!(!looped.is_whole_presentation());
        let mut laned = l.clone();
        laned.lane_add(&key, "right", Entry::new("Logo", "media:/a.png")).unwrap();
        assert!(!laned.is_whole_presentation());
        l.add_section("Extras", SectionKind::Other, None).unwrap();
        assert!(!l.is_whole_presentation());
    }

    #[test]
    fn a_copied_presentation_file_gets_its_own_list() {
        use std::path::Path;
        let (first, copy) = (Path::new("/lib/Easter.bcog"), Path::new("/lib/Easter copy.bcog"));
        let l = super::List::for_presentation("pres-d1".into(), "d1", "Easter", first);
        assert!(l.is_for_presentation(first, "d1", |_| true));
        assert!(!l.is_for_presentation(copy, "d1", |p| p == first), "the original is still there");
        assert!(l.is_for_presentation(copy, "d1", |_| false), "the file was renamed");
        assert!(!l.is_for_presentation(first, "d2", |_| true));
    }

    #[test]
    fn a_new_service_never_starts_from_a_presentations_list() {
        let mut dated = super::List { id: "a".into(), date: Some("2026-12-06".into()), ..Default::default() };
        dated.items.push(super::section("Worship"));
        let pres = super::List::for_presentation("pres-d1".into(), "d1", "Easter", std::path::Path::new("/lib/Easter.bcog"));
        let made = super::new_service_with_sections(&[pres, dated], "Sunday", Some("2026-12-13"), None, super::Start::Last, Vec::new).unwrap();
        assert_eq!(made.items[0].name, "Worship");
    }

    #[test]
    fn a_service_is_current_from_its_start_time_until_the_next_one_or_the_day_ends() {
        let svc = |id: &str, time: &str| super::List { id: id.into(), date: Some("2026-12-06".into()), time: Some(time.into()), ..Default::default() };
        let lists = vec![svc("early", "9:00 AM"), svc("late", "11:00 AM"), super::List { id: "notime".into(), date: Some("2026-12-06".into()), ..Default::default() }];
        let at = |d: &str, t: &str| chrono::NaiveDateTime::parse_from_str(&format!("{d} {t}"), "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(super::current_in(&lists, at("2026-12-06", "08:59")), None);
        assert_eq!(super::current_in(&lists, at("2026-12-06", "09:00")).as_deref(), Some("early"));
        assert_eq!(super::current_in(&lists, at("2026-12-06", "10:59")).as_deref(), Some("early"));
        assert_eq!(super::current_in(&lists, at("2026-12-06", "11:00")).as_deref(), Some("late"));
        assert_eq!(super::current_in(&lists, at("2026-12-06", "23:59")).as_deref(), Some("late"));
        assert_eq!(super::current_in(&lists, at("2026-12-07", "11:01")), None);
    }

    use super::*;

    #[test]
    fn services_are_named_like_people_say_them() {
        let a = new_service(&[], "Sunday Morning", Some("2026-12-06"), Some("10:30"), Start::Sections).unwrap();
        assert_eq!(a.name, "Sunday Morning");
        assert_eq!(a.label(), "Dec 6 · Sunday Morning");
        assert_eq!(a.title(), "Sunday Morning · Sunday, December 6 at 10:30 AM");
        let names: Vec<String> = crate::servicesections::read().into_iter().map(|s| s.name).collect();
        assert_eq!(a.headings(), names);
        let b = new_service(std::slice::from_ref(&a), "Sunday Morning", Some("2026-12-06"), None, Start::Empty).unwrap();
        assert_ne!(a.id, b.id, "same name and day: two services");
        assert_eq!(clock("7pm").as_deref(), Some("19:00"));
        assert_eq!(clock("7:15 PM").as_deref(), Some("19:15"));
        assert_eq!(clock("10:30").as_deref(), Some("10:30"));
        assert!(clock("soon").is_none());
        assert_eq!(next_week("2026-12-28").as_deref(), Some("2027-01-04"));
    }

    #[test]
    fn days_come_out_of_older_names() {
        let mut lists = vec![
            List { id: "a".into(), name: "Sunday Service (2026-11-29)".into(), ..Default::default() },
            List { id: "b".into(), name: "Sunday Service (2026-11-29) (conflict, PC)".into(), date: Some("2026-11-29".into()), ..Default::default() },
            List { id: "c".into(), name: "Youth (fall)".into(), ..Default::default() },
        ];
        assert!(tidy(&mut lists));
        assert_eq!((lists[0].name.as_str(), lists[0].date.as_deref()), ("Sunday Service", Some("2026-11-29")));
        assert_eq!(lists[1].name, "Sunday Service (conflict, PC)");
        assert_eq!((lists[2].name.as_str(), lists[2].date.as_deref()), ("Youth (fall)", None));
        assert!(!tidy(&mut lists), "tidy once");
    }

    #[test]
    fn new_items_go_before_post_service_and_can_move_between_sections() {
        let mut s = svc(vec![section("Pre-Service"), section("Service"), section("Post-Service")]);
        s.add(Entry::new("Song", "song:1"));
        let names: Vec<&str> = s.items.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Pre-Service", "Service", "Song", "Post-Service"]);
        assert_eq!(s.section_of(2), "Service");
        s.move_to_section(2, "Pre-Service").unwrap();
        let names: Vec<&str> = s.items.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Pre-Service", "Song", "Service", "Post-Service"]);
        assert_eq!(s.section_of(1), "Pre-Service");
    }

    #[test]
    fn last_week_copies_the_service_before() {
        let mut old = new_service(&[], "Sunday", Some("2026-11-29"), None, Start::Sections).unwrap();
        old.add(Entry::new("Song", "song:1"));
        let new = new_service(std::slice::from_ref(&old), "Sunday", Some("2026-12-06"), None, Start::Last).unwrap();
        assert_eq!(new.items, old.items);
    }

    #[test]
    fn slides_find_their_entries_even_with_skipped_items() {
        let items = vec![section("Pre-Service"), Entry::new("A", "file:a"), section("Service"), Entry::new("Missing", "file:gone"), Entry::new("A again", "file:a")];
        // file:gone didn't load: its slides aren't there; file:a's two copies are items 0 and 1.
        let slides = [("file:a", 0), ("file:a", 0), ("file:a", 1)];
        let got = entries_for_slides(&items, slides.iter().copied());
        let names: Vec<(&str, &str)> = got.iter().map(|e| e.as_ref().map(|(_, s, e)| (*s, e.name.as_str())).unwrap()).collect();
        assert_eq!(names, [("Pre-Service", "A"), ("Pre-Service", "A"), ("Service", "A again")]);
    }

    #[test]
    fn a_slides_screens_are_its_own_copys_even_when_the_same_file_is_in_two_sections() {
        let mut later = Entry::new("A", "file:a");
        later.screens = Some(vec!["main".into()]);
        let items = vec![section("Pre-Service"), Entry::new("A", "file:a"), section("Post-Service"), later];
        let slides = [("file:a", 0), ("file:a", 0), ("file:a", 1)];
        let got = entries_for_slides(&items, slides.iter().copied());
        let screens: Vec<Option<Vec<String>>> = got.iter().map(|e| e.as_ref().unwrap().2.screens.clone()).collect();
        assert_eq!(screens, [None, None, Some(vec!["main".to_string()])]);
    }

    fn svc(items: Vec<Entry>) -> List {
        List { id: "s".into(), name: "S".into(), date: Some("2026-12-06".into()), items, ..Default::default() }
    }

    #[test]
    fn a_service_splits_into_its_sections() {
        let mut pre = section("Pre-Service");
        pre.extra.insert("every".into(), 12.into());
        let s = svc(vec![Entry::new("Loose", "file:x"), pre, Entry::new("Welcome", "file:w"), section_of_kind("Songs", SectionKind::Worship), Entry::new("Song", "song:1"), section("Post-Service")]);
        let got = s.sections();
        let short: Vec<(SectionKind, std::ops::Range<usize>)> = got.iter().map(|x| (x.kind, x.items.clone())).collect();
        assert_eq!(short, [(SectionKind::Other, 0..1), (SectionKind::Loop, 2..3), (SectionKind::Worship, 4..5), (SectionKind::Loop, 6..6)]);
        assert_eq!(got[0].key(), "-");
        assert_ne!(got[1].key(), got[2].key(), "each heading has its own id");
        assert_eq!(got[1].every, 12);
        assert_eq!(got[3].every, LOOP_EVERY);
    }

    fn two_screens() -> Vec<Screen> {
        vec![Screen::new("r", "Right"), Screen::new("l", "Lobby")]
    }

    #[test]
    fn a_screen_finds_the_lane_it_is_in() {
        let mine = Lane::new("screen:lobby");
        assert_eq!(lane_for(std::slice::from_ref(&mine), "screen:lobby"), Some(&mine));
        // Saved by 0.46: by screen name (any case), or by screen id before screens had names.
        let (named, _) = read_lanes(Some(&serde_json::json!([{ "screen": "remote", "screen_name": "LOBBY" }])));
        assert_eq!(named[0].lane, "screen:lobby");
        assert_eq!(lane_for(&named, "screen:lobby"), Some(&named[0]));
        // One with only a screen id is moved into that screen's lane on the first run (`stamp_lanes`).
        let mut list = List { items: vec![section("S")], ..Default::default() };
        list.items[0].extra.insert("lanes".into(), serde_json::json!([{ "screen": "lobby" }]));
        list.stamp_lanes(&[("lobby".into(), "screen:lobby".into())]);
        assert_eq!(list.sections()[0].lanes[0].lane, "screen:lobby");
        // In no lane, or in another: none.
        assert!(lane_for(std::slice::from_ref(&mine), "").is_none());
        assert!(lane_for(std::slice::from_ref(&mine), "lane:front").is_none());
        // Editing another lane in the section stores the old one as it was.
        let old = serde_json::json!({ "screen": "o2", "screen_name": "LOBBY", "mode": "items", "keep": false, "every": 8 });
        list.items[0].extra.insert("lanes".into(), serde_json::json!([old.clone()]));
        let key = list.sections()[0].key();
        list.lane_add(&key, "screen:right", Entry::new("x", "file:x")).unwrap();
        assert_eq!(list.items[0].extra["lanes"][0], old);
        // Lane ids never hold the characters lane sources use.
        assert_eq!(legacy_lane_id("Room #2 @ back"), "screen:room -2 - back");
    }

    #[test]
    fn items_for_some_screens_move_into_lanes_once() {
        let mut only = Entry::new("Giving", "file:g");
        only.screens = Some(vec!["l".into()]);
        let mut both = Entry::new("Both", "file:b");
        both.screens = Some(vec!["r".into(), "l".into()]);
        let mut with_main = Entry::new("Welcome", "file:w");
        with_main.screens = Some(vec!["main".into(), "r".into()]);
        let mut every = Entry::new("Everyone", "file:e");
        every.screens = Some(vec!["main".into(), "r".into(), "l".into()]);
        let plain = Entry::new("Plain", "file:p");
        let mut s = svc(vec![section("Pre"), only, both, with_main, every, plain, section("Post")]);
        let here = two_screens();
        assert_eq!(s.convert_screens(&here), (2, vec!["Lobby".to_string(), "Right".to_string()]));
        let k = s.sections()[0].key();
        let sec = s.section(&k).unwrap();
        // Giving and Both left Main for their lanes; Welcome stays on Main with its screens cleared and no lane copy;
        // the item for every screen is untouched.
        let names: Vec<&str> = s.items[sec.items.clone()].iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Welcome", "Everyone", "Plain"]);
        assert!(s.items[sec.items.clone()].iter().all(|e| (e.name == "Everyone") == e.screens.is_some()));
        let lane = |id: &str| sec.lanes.iter().find(|l| l.lane == id).unwrap().items.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        assert_eq!(lane("screen:lobby"), ["Giving", "Both"]);
        assert_eq!(lane("screen:right"), ["Both"]);
        // Once: a second pass is not made.
        let again = s.clone();
        assert_eq!(s.convert_screens(&here).0, 0);
        assert_eq!(s, again);
    }

    #[test]
    fn conversion_leaves_playlists_and_unknown_screens_alone() {
        let mut item = Entry::new("A", "file:a");
        item.screens = Some(vec!["l".into()]);
        let mut playlist = List { id: "p".into(), name: "P".into(), items: vec![section("S"), item.clone()], ..Default::default() };
        let before = playlist.clone();
        assert_eq!(playlist.convert_screens(&two_screens()).0, 0);
        assert_eq!(playlist, before);
        // A service on a computer with no screens set up keeps its choice for later.
        let mut s = svc(vec![section("S"), item.clone()]);
        assert_eq!(s.convert_screens(&[]).0, 0);
        assert!(!s.extra.contains_key("lanes_converted"));
        // A screen this computer does not have: nothing to move into.
        item.screens = Some(vec!["zzz".into()]);
        let mut s = svc(vec![section("S"), item]);
        assert_eq!(s.convert_screens(&two_screens()).0, 0);
        assert!(s.items[1].screens.is_some());
    }

    #[test]
    fn conversion_undo_only_swaps_an_unchanged_service_and_keeps_the_marker() {
        let mut only = Entry::new("Giving", "file:g");
        only.screens = Some(vec!["l".into()]);
        let before = svc(vec![section("S"), only, Entry::new("Plain", "file:p")]);
        let c = conversion(&before, &two_screens()).unwrap();
        assert_eq!((c.moved, c.screens.as_slice()), (1, ["Lobby".to_string()].as_slice()));
        // Undo puts the items back, marked, so the next opening never converts again.
        assert_eq!(c.undone.items, before.items);
        assert!(conversion(&c.undone, &two_screens()).is_none());
        // Undo works only while the stored service is the converted one; Redo likewise from the undone one.
        assert_eq!(swap_if_unchanged(Some(&c.after), &c.after, &c.undone), Some(c.undone.clone()));
        let mut edited = c.after.clone();
        edited.items.push(Entry::new("New", "file:n"));
        assert_eq!(swap_if_unchanged(Some(&edited), &c.after, &c.undone), None);
        assert_eq!(swap_if_unchanged(None, &c.after, &c.undone), None);
        assert_eq!(swap_if_unchanged(Some(&c.undone), &c.undone, &c.after), Some(c.after.clone()));
        // Nothing to convert: no notice, and a service already marked is left as it is.
        assert!(conversion(&svc(vec![section("S"), Entry::new("Plain", "file:p")]), &two_screens()).is_some_and(|c| c.moved == 0));
    }

    #[test]
    fn a_services_items_route_only_by_lanes() {
        let mut item = Entry::new("A", "file:a");
        item.screens = Some(vec!["main".into()]);
        let s = svc(vec![section("S"), item.clone()]);
        assert_eq!(s.screens_of(&s.items[1]), None, "a leftover Screens choice in a service counts for nothing");
        let playlist = List { id: "p".into(), name: "P".into(), items: vec![item], ..Default::default() };
        assert_eq!(playlist.screens_of(&playlist.items[0]), Some(vec!["main".to_string()]));
    }

    #[test]
    fn mains_loop_switch_sets_the_sections_kind() {
        let mut s = svc(vec![section("Pre-Service"), section_of_kind("Songs", SectionKind::Worship), section("Offering")]);
        let keys: Vec<String> = s.sections().iter().map(Section::key).collect();
        let kind = |s: &List, k: &str| s.section(k).unwrap().kind;
        // An old Loop section loads with Loop on; turning it off gives it a kind that doesn't loop.
        assert_eq!(kind(&s, &keys[0]), SectionKind::Loop);
        s.set_looping(&keys[0], false).unwrap();
        assert_eq!(kind(&s, &keys[0]), SectionKind::Other);
        // Any section can loop, and goes back to what it was named for.
        s.set_looping(&keys[1], true).unwrap();
        assert_eq!(kind(&s, &keys[1]), SectionKind::Loop);
        s.set_looping(&keys[1], false).unwrap();
        assert_eq!(kind(&s, &keys[1]), SectionKind::Worship);
        // Off on a section that doesn't loop changes nothing.
        s.set_looping(&keys[2], false).unwrap();
        assert_eq!(kind(&s, &keys[2]), SectionKind::Other);
        assert!(s.set_looping("nope", true).is_err());
    }

    #[test]
    fn a_lane_has_the_same_options_as_a_section() {
        let mut l = Lane::new("screen:right");
        l.set_opt("step", &"1".into()).unwrap();
        assert_eq!(l.every, LOOP_EVERY + 1);
        l.set_opt("shuffle", &"true".into()).unwrap();
        l.set_opt("loop", &"false".into()).unwrap();
        l.set_opt("videos", &"\"timer\"".into()).unwrap_or(());
        l.set_opt("countdown_at", &2.into()).unwrap();
        assert!(l.shuffle && l.at_end == AtEnd::Stay && l.countdown_at == 2);
        l.set_opt("loop", &"true".into()).unwrap();
        assert_eq!(l.at_end, AtEnd::Loop);
        assert!(l.set_opt("nope", &1.into()).is_err());
        // The settings travel with the lane and an older version keeps them.
        let back: Lane = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        assert_eq!(step_every(10, true), 15);
        assert_eq!(step_every(12, false), 7);
        assert_eq!(step_every(2, false), 2);
    }

    #[test]
    fn a_section_can_override_its_vmix_row() {
        let mut s = svc(vec![section("Worship"), Entry::new("Song", "song:1")]);
        let k = s.sections()[0].key();
        assert!(s.vmix_of(&k).is_none());
        s.set_vmix(&k, "shows", Some("camera".into())).unwrap();
        s.set_vmix(&k, "sound", Some(true.into())).unwrap();
        assert_eq!(s.vmix_of(&k).unwrap()["shows"], "camera");
        // It's a heading field, so it saves, syncs and survives an older version's round trip.
        let back: List = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.vmix_of(&k).unwrap()["sound"], true);
        s.set_vmix(&k, "shows", None).unwrap();
        s.set_vmix(&k, "sound", None).unwrap();
        assert!(s.vmix_of(&k).is_none());
        assert!(!s.items[0].extra.contains_key("vmix"));
    }

    #[test]
    fn new_items_go_where_they_belong() {
        let mut s = svc(DEFAULT_SECTIONS.iter().map(|(n, k)| section_of_kind(n, *k)).collect());
        s.add_in(Entry::new("Amazing Grace", "song:{}"), None).unwrap();
        s.add_in(Entry::new("John 3:16", "scripture:{}"), None).unwrap();
        s.add_in(Entry::new("Video", "media:/v.mp4"), None).unwrap();
        let msg = s.sections().iter().find(|x| x.name == "Announcements").unwrap().key();
        s.add_in(Entry::new("Picnic", "media:/p.png"), Some(&msg)).unwrap();
        let before = s.items.clone();
        assert!(s.add_in(Entry::new("Lost", "media:/l.png"), Some("gone")).is_err());
        assert_eq!(s.items, before, "nothing lands in another section");
        let by: Vec<(String, Vec<String>)> = s.sections().iter().map(|x| (x.name.clone(), s.items[x.items.clone()].iter().map(|e| e.name.clone()).collect())).collect();
        assert_eq!(by[1], ("Worship".into(), vec!["Amazing Grace".into()]));
        assert_eq!(by[2], ("Announcements".into(), vec!["Picnic".into()]));
        assert_eq!(by[3], ("Message".into(), vec!["John 3:16".into()]));
        assert_eq!(by[4], ("Response".into(), vec!["Video".into()]));
    }

    #[test]
    fn sections_can_be_added_changed_moved_and_removed() {
        let mut s = svc(vec![section("A"), Entry::new("a", "file:a"), section("B"), Entry::new("b", "file:b")]);
        let (a, b) = (s.sections()[0].key(), s.sections()[1].key());
        s.move_section(&b, -1).unwrap();
        let names: Vec<&str> = s.items.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["B", "b", "A", "a"]);
        assert_eq!(s.section(&a).map(|x| x.at), Some(Some(2)), "a section keeps its key when it moves");
        let k = s.add_section("Offering", SectionKind::Other, Some(&b)).unwrap();
        assert_eq!(s.section(&k).map(|x| x.at), Some(Some(2)));
        s.set_section(&k, Some("Giving"), Some(SectionKind::Announcements), None, None).unwrap();
        assert_eq!(s.section(&k).map(|x| (x.name, x.kind)), Some(("Giving".to_string(), SectionKind::Announcements)));
        s.remove_section(&k).unwrap();
        let names: Vec<&str> = s.items.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["B", "b", "A", "a"]);
        assert_eq!(SectionKind::guess("Pre-Service"), SectionKind::Loop);
        assert_eq!(SectionKind::guess("Sermon"), SectionKind::Message);
    }

    #[test]
    fn fields_from_a_newer_version_survive() {
        let json = r#"{"id":"a","name":"S","items":[{"name":"x","src":"song:1","color":"red"}],"date":"2026-12-06","team":["Ann"]}"#;
        let l: List = serde_json::from_str(json).unwrap();
        let back = serde_json::to_value(&l).unwrap();
        assert_eq!(back["team"][0], "Ann");
        assert_eq!(back["items"][0]["color"], "red");
    }

    #[test]
    fn a_removed_template_is_forgotten_in_sections_and_lanes() {
        let mut lists: Vec<List> = serde_json::from_value(serde_json::json!([{ "name": "S", "items": [
            { "name": "section:Worship", "src": "", "template": "/t/A.bcog" },
            { "name": "x", "src": "song:{}", "lanes": [{ "screen": "foyer", "template": "/t/A.bcog" }, { "screen": "kids", "template": "/t/B.bcog" }] }
        ] }])).unwrap();
        assert!(forget_template(&mut lists, |t| t == "/t/A.bcog"));
        let v = serde_json::to_value(&lists).unwrap();
        assert!(v[0]["items"][0].get("template").is_none());
        assert!(v[0]["items"][1]["lanes"][0].get("template").is_none());
        assert_eq!(v[0]["items"][1]["lanes"][1]["template"], "/t/B.bcog");
        assert!(!forget_template(&mut lists, |t| t == "/t/A.bcog"));
    }
}
