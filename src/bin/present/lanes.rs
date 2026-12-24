//! Lanes while a service runs (see docs/screen-lanes.md).
//!
//! A section can give a lane (a group of screens, Settings → Lanes) its own list of items. While
//! that section runs the lane's screens show it together, on one timer, instead of Main. This file holds the rules
//! and no screens: `plan` says what each screen should be doing for the section that is
//! up, `Lanes` remembers what each screen is doing and says what to change, and `Clock`
//! times a lane's slides. main.rs carries the changes out on the screens.

use crate::oplist::{self, LaneMode, Screen, Section};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// What one screen should be doing for the section that is up.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The section it comes from (an index into the service's sections) and that section's key.
    pub origin: usize,
    pub section_key: String,
    pub mode: LaneMode,
    /// The lane's id: screens with the same lane and section play it in step.
    pub lane_key: String,
    /// The lane as it is written now: when it changes, the lane starts over.
    pub fingerprint: String,
    /// Whether it starts by itself when its section runs: Loop on, or Blank here. A lane with Loop
    /// off waits until the operator clicks one of its tiles (see docs/screen-lanes.md, "When lanes play").
    pub auto: bool,
}

/// What each of this computer's screens (`here`, with the lane each is in) does while section
/// number `at` runs, by screen id. A screen with no lane in force isn't in the answer: it shows
/// Main. So does one whose lane is "own items" with nothing in it yet.
pub fn plan(sections: &[Section], at: usize, here: &[Screen]) -> BTreeMap<String, Plan> {
    here.iter()
        .filter_map(|screen| {
            let (origin, lane) = oplist::effective_lane(sections, at, &screen.lane)?;
            if lane.is_empty() {
                return None;
            }
            let auto = lane.mode == LaneMode::Blank || lane.at_end.loops();
            let plan = Plan { origin, section_key: sections[origin].key(), mode: lane.mode, lane_key: lane.lane.clone(), fingerprint: serde_json::to_string(lane).unwrap_or_default(), auto };
            Some((screen.id.clone(), plan))
        })
        .collect()
}

/// A change to make on a screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Show this lane's items (from the first).
    Start { screen: String, plan: Plan },
    /// Show nothing.
    Blank { screen: String },
    /// Back to showing Main.
    ShowMain { screen: String },
}

/// Times a lane's slides: each stays its own number of seconds, then the next comes, and
/// after the last the first comes again. One slide stays up for good.
#[derive(Clone, Debug, PartialEq)]
pub struct Clock {
    secs: Vec<u32>,
    /// The order the slides play in (a shuffled lane plays them mixed up) and where in it the lane is.
    order: Vec<usize>,
    pos: usize,
    /// After the last slide: start over, or stay on it.
    looping: bool,
    due: Option<Instant>,
}

impl Clock {
    /// Starts on the first slide at `now`.
    #[cfg(test)]
    pub fn new(secs: Vec<u32>, now: Instant) -> Clock {
        let order = (0..secs.len()).collect();
        Clock::ordered(secs, order, true, now)
    }

    /// A lane's clock: its own order (shuffled when the lane says so), and whether it starts over after the last slide.
    pub fn for_lane(lane: &oplist::Lane, secs: Vec<u32>, now: Instant) -> Clock {
        let mut order: Vec<usize> = (0..secs.len()).collect();
        if lane.shuffle {
            shuffle(&mut order, now);
        }
        Clock::ordered(secs, order, lane.at_end.loops(), now)
    }

    fn ordered(secs: Vec<u32>, order: Vec<usize>, looping: bool, now: Instant) -> Clock {
        let mut c = Clock { secs, order, pos: 0, looping, due: None };
        c.arm(now);
        c
    }

    /// Only a looping lane moves on its timer; with Loop off the operator moves it by clicking tiles.
    fn arm(&mut self, now: Instant) {
        self.due = (self.order.len() > 1 && self.looping).then(|| now + Duration::from_secs(self.secs[self.at()].max(1) as u64));
    }

    /// Goes to slide `slide` (and times it from `now`).
    fn go(&mut self, slide: usize, now: Instant) {
        if let Some(pos) = self.order.iter().position(|i| *i == slide) {
            self.pos = pos;
            self.arm(now);
        }
    }

    /// The slide that is up.
    pub fn at(&self) -> usize {
        self.order.get(self.pos).copied().unwrap_or(0)
    }

    /// The next slide if the one up has had its time.
    pub fn tick(&mut self, now: Instant) -> Option<usize> {
        if self.due.is_none_or(|d| now < d) {
            return None;
        }
        self.pos = (self.pos + 1) % self.order.len();
        self.arm(now);
        Some(self.at())
    }
}

/// Mixes the slides up (the same mixing for the same moment; no randomness crate needed).
fn shuffle(order: &mut [usize], now: Instant) {
    let mut x = (now.elapsed().as_nanos() as u64) ^ (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos() as u64)) | 1;
    for i in (1..order.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        order.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

/// A lane playing (or waiting to after a tile click) for one section: its screens, all on one clock.
#[derive(Default)]
struct Run {
    /// The lane as written when it started: when it changes, the lane starts over.
    fingerprint: String,
    mode: LaneMode,
    /// None until the caller knows the slides (`begin`).
    clock: Option<Clock>,
    /// The screens showing it now.
    screens: BTreeSet<String>,
    /// The operator clicked one of its tiles: it plays even with Loop off.
    clicked: bool,
}

impl Run {
    fn new(plan: &Plan) -> Run {
        Run { fingerprint: plan.fingerprint.clone(), mode: plan.mode, clock: None, screens: BTreeSet::new(), clicked: false }
    }
}

/// A running lane's key: its lane id and the section it comes from.
type RunKey = (String, usize);

fn run_key(plan: &Plan) -> RunKey {
    (plan.lane_key.clone(), plan.origin)
}

/// What each lane is doing, and which screens' lanes were ended by hand.
#[derive(Default)]
pub struct Lanes {
    /// The service the lanes belong to (its id).
    pub service: Option<String>,
    runs: HashMap<RunKey, Run>,
    /// Screen → the section a lane came from that was ended by hand (Clear all, Clear on a
    /// screen, Show Main): it doesn't start again until a different lane is in force.
    ended: HashMap<String, usize>,
    /// Screen → a lane that couldn't be shown (its items didn't load), as it was written: the
    /// screen shows Main until the lane is changed or another is in force.
    failed: HashMap<String, String>,
}

impl Lanes {
    /// Compares what the screens should do (`plans`) with what they are doing and returns the changes.
    pub fn reconcile(&mut self, plans: &BTreeMap<String, Plan>) -> Vec<Action> {
        let mut out = Vec::new();
        // A hand-ended lane is forgotten once the screen's plan is something else.
        self.ended.retain(|screen, origin| plans.get(screen).is_some_and(|p| p.origin == *origin));
        self.failed.retain(|screen, fp| plans.get(screen).is_some_and(|p| p.fingerprint == *fp));
        let before: BTreeSet<String> = self.runs.values().flat_map(|r| r.screens.iter().cloned()).collect();
        let screens: BTreeSet<String> = plans.keys().chain(&before).cloned().collect();
        for screen in &screens {
            let want = plans.get(screen).filter(|p| {
                self.ended.get(screen) != Some(&p.origin) && self.failed.get(screen) != Some(&p.fingerprint) && (p.auto || self.runs.get(&run_key(p)).is_some_and(|r| r.clicked))
            });
            match want {
                Some(p) if p.mode != LaneMode::Main => {
                    let key = run_key(p);
                    if self.runs.get(&key).is_some_and(|r| r.fingerprint == p.fingerprint && r.screens.contains(screen)) {
                        continue;
                    }
                    self.leave(screen);
                    let run = self.runs.entry(key).or_insert_with(|| Run::new(p));
                    if run.fingerprint != p.fingerprint {
                        // Edited while it runs: it starts over on every screen (a click still counts).
                        *run = Run { clicked: run.clicked, ..Run::new(p) };
                    }
                    run.screens.insert(screen.clone());
                    out.push(if p.mode == LaneMode::Blank { Action::Blank { screen: screen.clone() } } else { Action::Start { screen: screen.clone(), plan: p.clone() } });
                }
                _ => {
                    if before.contains(screen) {
                        self.leave(screen);
                        out.push(Action::ShowMain { screen: screen.clone() });
                    }
                }
            }
        }
        out
    }

    /// Takes a screen off the lane it shows. Returns whether it was showing one. A lane left with
    /// no screens starts from the beginning when one comes back (it is forgotten unless clicked).
    fn leave(&mut self, screen: &str) -> bool {
        let mut had = false;
        for r in self.runs.values_mut() {
            if r.screens.remove(screen) {
                had = true;
                if r.screens.is_empty() {
                    r.clock = None;
                }
            }
        }
        self.runs.retain(|_, r| r.clicked || !r.screens.is_empty());
        had
    }

    /// The operator clicked a tile of a lane (lane id, its section): it plays even with Loop off, and
    /// a stop by hand on its screens is forgotten.
    pub fn start(&mut self, lane_key: &str, origin: usize, plans: &BTreeMap<String, Plan>) {
        let key = (lane_key.to_string(), origin);
        let plan = plans.values().find(|p| run_key(p) == key);
        let run = self.runs.entry(key).or_insert_with(|| plan.map_or_else(Run::default, Run::new));
        run.clicked = true;
        self.ended.retain(|screen, o| !(plans.get(screen).is_some_and(|p| p.lane_key == lane_key) && *o == origin));
    }

    /// The operator stopped a lane (Show Main or Clear on its tab): it doesn't start again by itself
    /// for that section. Returns the lane's screens.
    pub fn stop(&mut self, lane_key: &str, plans: &BTreeMap<String, Plan>) -> Vec<String> {
        let mine: Vec<(String, usize)> = plans.iter().filter(|(_, p)| p.lane_key == lane_key).map(|(s, p)| (s.clone(), p.origin)).collect();
        for (screen, origin) in &mine {
            self.runs.remove(&(lane_key.to_string(), *origin));
            self.ended.insert(screen.clone(), *origin);
        }
        mine.into_iter().map(|(s, _)| s).collect()
    }

    /// Every screen playing lane `lane_key` goes to slide `slide`: (screen, slide) to show.
    pub fn jump(&mut self, lane_key: &str, slide: usize, now: Instant) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        for (_, r) in self.runs.iter_mut().filter(|((lane, _), _)| lane == lane_key) {
            let Some(c) = r.clock.as_mut() else { continue };
            c.go(slide, now);
            out.extend(r.screens.iter().map(|s| (s.clone(), c.at())));
        }
        out
    }

    /// A lane was put on `screen`: its slides (seconds each) are timed from `now`, from slide `keep`
    /// when given. A screen joining a lane its other screens already play takes their clock, so they
    /// stay at the same slide. Returns the slide to show.
    pub fn begin(&mut self, screen: &str, lane: &oplist::Lane, secs: Vec<u32>, now: Instant, keep: Option<usize>) -> usize {
        let Some(r) = self.runs.values_mut().find(|r| r.screens.contains(screen)) else { return 0 };
        if let Some(c) = r.clock.as_ref().filter(|c| c.secs == secs) {
            return c.at();
        }
        let mut clock = Clock::for_lane(lane, secs, now);
        if let Some(keep) = keep {
            clock.go(keep, now);
        }
        let first = clock.at();
        r.clock = Some(clock);
        first
    }

    /// A lane that was started couldn't be shown: its screen goes back to Main, and the lane
    /// isn't tried again until it is changed.
    pub fn fail(&mut self, screen: &str) {
        if let Some(r) = self.runs.values().find(|r| r.screens.contains(screen)) {
            self.failed.insert(screen.to_string(), r.fingerprint.clone());
            self.leave(screen);
        }
    }

    /// The screen was made again (its look or mode changed in Settings): it isn't showing its
    /// lane any more, so the next `reconcile` starts the lane in force there afresh.
    pub fn forget(&mut self, screen: &str) {
        self.leave(screen);
    }

    /// Ends one screen's lane by hand (the lane in force stays ended until another comes).
    /// Returns whether the screen had one.
    pub fn end_screen(&mut self, screen: &str, plans: &BTreeMap<String, Plan>) -> bool {
        if let Some(p) = plans.get(screen) {
            self.ended.insert(screen.to_string(), p.origin);
        }
        self.leave(screen)
    }

    /// Clear all: every lane ends, and none starts again until a section gives a screen another.
    /// Returns the screens that had one running.
    pub fn end_all(&mut self, plans: &BTreeMap<String, Plan>) -> Vec<String> {
        for (screen, p) in plans {
            self.ended.insert(screen.clone(), p.origin);
        }
        self.runs.drain().flat_map(|(_, r)| r.screens).collect()
    }

    /// Another service or playlist was opened (or nothing is presenting): every lane ends
    /// and nothing is remembered. Returns the screens that had one running.
    pub fn reset(&mut self) -> Vec<String> {
        self.service = None;
        self.ended.clear();
        self.failed.clear();
        self.runs.drain().flat_map(|(_, r)| r.screens).collect()
    }

    /// Lanes whose next slide is due: (screen, slide).
    pub fn tick(&mut self, now: Instant) -> Vec<(String, usize)> {
        let mut out = Vec::new();
        for r in self.runs.values_mut() {
            if let Some(slide) = r.clock.as_mut().and_then(|c| c.tick(now)) {
                out.extend(r.screens.iter().map(|s| (s.clone(), slide)));
            }
        }
        out
    }

    /// Whether any screen is on a lane.
    pub fn any(&self) -> bool {
        self.runs.values().any(|r| !r.screens.is_empty())
    }

    /// Whether a screen is running a lane (items or blank).
    pub fn has(&self, screen: &str) -> bool {
        self.runs.values().any(|r| r.screens.contains(screen))
    }

    /// The section a screen's running lane comes from, and whether it is blank.
    pub fn running(&self, screen: &str) -> Option<(usize, bool)> {
        self.runs.iter().find(|(_, r)| r.screens.contains(screen)).map(|((_, origin), r)| (*origin, r.mode == LaneMode::Blank))
    }
}

/// How long each slide of a lane stays: the item's own time, a video-style trivia slide's own
/// time, else the lane's. Unless the lane's videos use the timer, a video's slide stays at least as
/// long as the video (`video_secs`), as on Main. `items` are the names the loaded deck lists; `slides`
/// carry their item's number and source.
pub fn slide_secs(lane: &oplist::Lane, slides: &[crate::deck::Slide], items: &[String], video_secs: impl Fn(&crate::deck::Slide) -> Option<u32>) -> Vec<u32> {
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut by_item: HashMap<usize, Option<u32>> = HashMap::new();
    slides
        .iter()
        .map(|s| {
            let own = *by_item.entry(s.item).or_insert_with(|| {
                let name = items.get(s.item).cloned().unwrap_or_default();
                let nth = seen.entry((name.clone(), s.source.clone())).or_default();
                let hit = lane.items.iter().filter(|e| e.name == name && e.src == s.source).nth(*nth);
                *nth += 1;
                hit.and_then(|e| e.loop_secs())
            });
            let secs = crate::deck::trivia_secs(s).or(own).unwrap_or(lane.every);
            let video = if lane.videos_timed { None } else { video_secs(s) };
            secs.max(video.unwrap_or(0)).max(1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oplist::{section_of_kind, AtEnd, Entry, Lane, List, SectionKind};

    fn qr(link: &str) -> Entry {
        Entry::new("QR code", &format!("qr:{{\"link\":\"{link}\"}}"))
    }

    /// Pre-Service, Worship, Message, Post-Service: the lobby has a kept QR code from Pre-Service,
    /// Right has a looping trivia lane that isn't kept, the stream is blank in the Message.
    fn service() -> (List, Vec<String>) {
        let mut l = List { id: "s".into(), name: "S".into(), date: Some("2026-12-06".into()), ..Default::default() };
        for (n, k) in [("Pre-Service", SectionKind::Loop), ("Worship", SectionKind::Worship), ("Message", SectionKind::Message), ("Post-Service", SectionKind::Loop)] {
            l.items.push(section_of_kind(n, k));
            l.items.push(Entry::new(&format!("{n} item"), "file:x"));
        }
        let keys: Vec<String> = l.sections().iter().map(|s| s.key()).collect();
        l.edit_lane(&keys[0], &sc("lobby"), |x| {
            x.keep = true;
            x.items.push(qr("https://example.org/give"));
            Ok(())
        })
        .unwrap();
        l.lane_add(&keys[0], &sc("right"), Entry::new("Trivia 1", "trivia:{}")).unwrap();
        l.lane_add(&keys[0], &sc("right"), Entry::new("Trivia 2", "trivia:{}")).unwrap();
        l.edit_lane(&keys[2], &sc("stream"), |x| {
            x.mode = LaneMode::Blank;
            Ok(())
        })
        .unwrap();
        loop_all(&mut l);
        (l, keys)
    }

    /// Turns Loop on for every lane of `l` (lanes made since 0.48 start with Loop off), so they start by themselves.
    fn loop_all(l: &mut List) {
        for e in l.items.iter_mut().filter(|e| e.is_section()) {
            if let Some(lanes) = e.extra.get_mut("lanes").and_then(|v| v.as_array_mut()) {
                for lane in lanes.iter_mut().filter_map(|v| v.as_object_mut()) {
                    lane.remove("at_end");
                }
            }
        }
    }

    fn looping(lane: &str) -> Lane {
        let mut lane = Lane::new(lane);
        lane.at_end = AtEnd::Loop;
        lane
    }

    /// This computer's screens: ids right, lobby, stream named Right, Lobby, Stream.
    fn screens() -> Vec<Screen> {
        [("right", "Right"), ("lobby", "Lobby"), ("stream", "Stream")].map(|(id, name)| Screen::new(id, name)).to_vec()
    }

    /// The lane screen `id` is in.
    fn sc(id: &str) -> String {
        Screen::lane_of(&screens(), id)
    }

    fn keys_of(plans: &BTreeMap<String, Plan>) -> Vec<&str> {
        plans.keys().map(String::as_str).collect()
    }

    #[test]
    fn an_own_items_lane_with_nothing_in_it_leaves_its_screen_on_main() {
        let (mut l, keys) = service();
        // Planning: the Worship tab for the lobby was opened, so it has a lane with no items yet.
        l.edit_lane(&keys[1], &sc("lobby"), |_| Ok(())).unwrap();
        assert!(!plan(&l.sections(), 1, &screens()).contains_key("lobby"), "an empty lane shows Main, it doesn't freeze the screen");
        let mut lanes = Lanes::default();
        lanes.reconcile(&plan(&l.sections(), 0, &screens()));
        assert!(lanes.has("lobby"));
        assert!(lanes.reconcile(&plan(&l.sections(), 1, &screens())).contains(&Action::ShowMain { screen: "lobby".into() }), "the kept QR code gives way to Main");
    }

    #[test]
    fn a_lane_that_cannot_be_shown_lets_main_through_until_it_is_changed() {
        let (mut l, keys) = service();
        let mut lanes = Lanes::default();
        lanes.reconcile(&plan(&l.sections(), 0, &screens()));
        // Right's items didn't load: the screen goes back to Main and isn't retried at every rescan.
        lanes.fail("right");
        assert!(!lanes.has("right"));
        assert!(lanes.reconcile(&plan(&l.sections(), 0, &screens())).is_empty());
        // Changing the lane tries it again.
        l.lane_add(&keys[0], &sc("right"), Entry::new("Trivia 3", "trivia:{}")).unwrap();
        assert!(matches!(&lanes.reconcile(&plan(&l.sections(), 0, &screens()))[..], [Action::Start { screen, .. }] if screen == "right"));
    }

    #[test]
    fn a_screen_made_again_in_settings_gets_its_lane_back() {
        let (l, _) = service();
        let mut lanes = Lanes::default();
        lanes.reconcile(&plan(&l.sections(), 0, &screens()));
        lanes.forget("lobby");
        assert!(matches!(&lanes.reconcile(&plan(&l.sections(), 0, &screens()))[..], [Action::Start { screen, .. }] if screen == "lobby"));
    }

    #[test]
    fn a_lane_saved_by_an_older_version_belongs_to_the_lane_named_after_its_screen() {
        let (mut l, keys) = service();
        // Saved by 0.46 on the office computer: another id for the screen, the same name.
        let at = l.section(&keys[1]).unwrap().at.unwrap();
        let old = serde_json::json!([{ "screen": "o2", "screen_name": "LOBBY", "mode": "items", "keep": false, "every": 8, "items": [{ "name": "Welcome", "src": "file:w" }] }]);
        l.items[at].extra.insert("lanes".into(), old);
        let p = plan(&l.sections(), 1, &screens());
        assert_eq!(keys_of(&p), ["lobby"]);
        assert_eq!(p["lobby"].lane_key, "screen:lobby");
        assert_eq!(l.lane(&keys[1], &p["lobby"].lane_key).map(|x| x.items.len()), Some(1));
        // Editing it changes that lane, stored under its lane id from now on.
        l.lane_add(&keys[1], &sc("lobby"), Entry::new("Thanks", "file:t")).unwrap();
        let lanes = l.section(&keys[1]).unwrap().lanes;
        assert_eq!(lanes.len(), 1);
        assert_eq!((lanes[0].lane.as_str(), lanes[0].screen.as_str(), lanes[0].items.len()), ("screen:lobby", "", 2));
    }

    #[test]
    fn every_screen_in_a_lane_plays_it_at_the_same_slide() {
        let (mut l, keys) = service();
        l.lane_add(&keys[3], &sc("lobby"), Entry::new("A", "file:a")).unwrap();
        // Left and Right are both in Front; Lobby is in its own lane; the stream is in none.
        let front = |id: &str, name: &str| Screen::in_lane(id, name, "lane:front");
        let here = vec![front("left", "Left"), front("right", "Right"), Screen::new("lobby", "Lobby"), Screen::in_lane("stream", "Stream", "")];
        l.lane_add(&keys[3], "lane:front", Entry::new("One", "file:1")).unwrap();
        l.lane_add(&keys[3], "lane:front", Entry::new("Two", "file:2")).unwrap();
        loop_all(&mut l);
        let p = plan(&l.sections(), 3, &here);
        assert_eq!(keys_of(&p), ["left", "lobby", "right"], "the stream shows Main");
        assert_eq!(p["left"].fingerprint, p["right"].fingerprint);
        let mut lanes = Lanes::default();
        lanes.reconcile(&p);
        let t0 = Instant::now();
        let lane = l.lane(&keys[3], "lane:front").unwrap();
        lanes.begin("left", &lane, vec![5, 5], t0, None);
        // Right starts a moment later, on Left's clock.
        lanes.tick(t0 + Duration::from_secs(5));
        assert_eq!(lanes.begin("right", &lane, vec![5, 5], t0 + Duration::from_secs(6), None), 1, "Right joins at Left's slide");
        let moved = lanes.tick(t0 + Duration::from_secs(10));
        let mut moved: Vec<&str> = moved.iter().map(|(s, _)| s.as_str()).collect();
        moved.sort();
        assert_eq!(moved, ["left", "right"], "both move on together");
    }

    #[test]
    fn a_lane_with_loop_off_waits_for_a_tile_click_and_stays_stopped_when_stopped() {
        let (mut l, keys) = service();
        // A new lane: Loop off.
        l.lane_add(&keys[1], &sc("lobby"), Entry::new("Kids", "file:k")).unwrap();
        l.lane_add(&keys[1], &sc("lobby"), Entry::new("Kids 2", "file:k2")).unwrap();
        assert_eq!(l.lane(&keys[1], "screen:lobby").unwrap().at_end, AtEnd::Stay);
        let p = plan(&l.sections(), 1, &screens());
        assert!(!p["lobby"].auto);
        let mut lanes = Lanes::default();
        assert!(lanes.reconcile(&p).is_empty(), "it waits; the lobby shows Main");
        // The operator clicks its second tile: it plays, on the clicked tile, and the timer doesn't move it.
        lanes.start("screen:lobby", p["lobby"].origin, &p);
        assert!(matches!(&lanes.reconcile(&p)[..], [Action::Start { screen, .. }] if screen == "lobby"));
        let t0 = Instant::now();
        let lane = l.lane(&keys[1], "screen:lobby").unwrap();
        lanes.begin("lobby", &lane, vec![5, 5], t0, None);
        assert_eq!(lanes.jump("screen:lobby", 1, t0), [("lobby".to_string(), 1)]);
        assert!(lanes.tick(t0 + Duration::from_secs(60)).is_empty());
        // Show Main on its tab: it stops and doesn't come back by itself in this section.
        assert_eq!(lanes.stop("screen:lobby", &p), ["lobby"]);
        assert!(lanes.reconcile(&p).is_empty());
        // A looping lane still starts by itself (Pre-Service's lanes in the test service loop).
        let p0 = plan(&l.sections(), 0, &screens());
        assert!(p0["right"].auto && p0["lobby"].auto);
    }

    #[test]
    fn a_screen_in_no_lane_shows_main() {
        let (l, _) = service();
        let here = vec![Screen::in_lane("lobby", "Lobby", "")];
        assert!(plan(&l.sections(), 0, &here).is_empty());
    }

    #[test]
    fn a_lane_this_version_cannot_read_is_kept_when_another_is_edited() {
        let (mut l, keys) = service();
        let at = l.section(&keys[0]).unwrap().at.unwrap();
        l.items[at].extra.get_mut("lanes").unwrap().as_array_mut().unwrap().push(serde_json::json!({ "screen": "lobby2", "mode": "video" }));
        assert_eq!(l.section(&keys[0]).unwrap().lanes.len(), 2, "the readable lanes still work");
        l.lane_add(&keys[0], &sc("right"), Entry::new("Trivia 3", "trivia:{}")).unwrap();
        l.remove_lane(&keys[0], &sc("lobby")).unwrap();
        let stored = l.items[at].extra["lanes"].as_array().unwrap().clone();
        assert!(stored.iter().any(|x| x["mode"] == "video"), "the newer lane is still there");
        assert_eq!(stored.len(), 2);
    }

    #[test]
    fn a_section_with_only_lanes_plans_them() {
        // A new service from starting lanes: Pre-Service has no items of its own, only lanes.
        let mut l = List { id: "s".into(), name: "S".into(), date: Some("2026-12-06".into()), ..Default::default() };
        l.items.push(section_of_kind("Pre-Service", SectionKind::Loop));
        l.items.push(section_of_kind("Worship", SectionKind::Worship));
        l.items.push(Entry::new("Song", "file:s"));
        let keys: Vec<String> = l.sections().iter().map(|s| s.key()).collect();
        l.edit_lane(&keys[0], &sc("lobby"), |x| {
            x.keep = true;
            x.items.push(qr("https://example.org/give"));
            Ok(())
        })
        .unwrap();
        l.lane_add(&keys[0], &sc("stream"), Entry::new("Countdown", "countdown:")).unwrap();
        assert_eq!(keys_of(&plan(&l.sections(), 0, &screens())), ["lobby", "stream"]);
        assert_eq!(keys_of(&plan(&l.sections(), 1, &screens())), ["lobby"], "Worship: the QR code stays, the countdown ends");
    }

    #[test]
    fn a_kept_lane_stays_and_one_that_is_not_kept_ends_with_its_section() {
        let (l, _) = service();
        let sections = l.sections();
        let p0 = plan(&sections, 0, &screens());
        assert_eq!(p0.keys().map(String::as_str).collect::<Vec<_>>(), ["lobby", "right"]);
        // Worship: the lobby QR code is still up (kept); Right is back to Main (not kept).
        let p1 = plan(&sections, 1, &screens());
        assert_eq!(p1.keys().map(String::as_str).collect::<Vec<_>>(), ["lobby"]);
        assert_eq!(p1["lobby"].origin, 0);
        assert_eq!(p0["lobby"].fingerprint, p1["lobby"].fingerprint, "the same lane carries on, it doesn't start over");
        // Message: the stream goes blank; the lobby still has the QR code. Post-Service: the stream is Main again.
        assert_eq!(plan(&sections, 2, &screens()).keys().map(String::as_str).collect::<Vec<_>>(), ["lobby", "stream"]);
        assert_eq!(plan(&sections, 3, &screens()).keys().map(String::as_str).collect::<Vec<_>>(), ["lobby"]);
    }

    #[test]
    fn a_later_section_can_give_the_screen_another_lane_or_show_main_here() {
        let (mut l, keys) = service();
        l.lane_add(&keys[2], &sc("lobby"), Entry::new("Welcome", "file:w")).unwrap();
        let p = plan(&l.sections(), 2, &screens());
        assert_eq!(p["lobby"].origin, 2, "the Message's own lobby lane takes over");
        // Post-Service: nothing kept by the Message, and the earlier kept QR code does not come back
        // because the Message said something about the lobby later than Pre-Service did.
        assert!(!plan(&l.sections(), 3, &screens()).contains_key("lobby"));
        // "Show Main here" ends a kept lane for the section and after it.
        l.edit_lane(&keys[1], &sc("lobby"), |x| {
            x.mode = LaneMode::Main;
            Ok(())
        })
        .unwrap();
        let after = plan(&l.sections(), 1, &screens());
        assert_eq!(after["lobby"].mode, LaneMode::Main);
    }

    #[test]
    fn jumping_straight_to_a_later_section_finds_the_lane_that_is_in_force() {
        let (l, _) = service();
        // Skipping Pre-Service and Worship: the kept lobby lane is still in force in the Post-Service.
        assert!(plan(&l.sections(), 3, &screens()).contains_key("lobby"));
        // Going back is the same as going there.
        assert_eq!(plan(&l.sections(), 0, &screens()), plan(&l.sections(), 0, &screens()));
        assert!(!plan(&l.sections(), 0, &screens()).contains_key("stream"));
    }

    #[test]
    fn sections_changing_start_and_stop_lanes_and_a_kept_lane_is_left_alone() {
        let (l, _) = service();
        let sections = l.sections();
        let mut lanes = Lanes::default();
        let a = lanes.reconcile(&plan(&sections, 0, &screens()));
        let started: Vec<&str> = a.iter().filter_map(|x| if let Action::Start { screen, .. } = x { Some(screen.as_str()) } else { None }).collect();
        assert_eq!(started, ["lobby", "right"]);
        // The same section again: nothing to do.
        assert!(lanes.reconcile(&plan(&sections, 0, &screens())).is_empty());
        // Worship: Right goes back to Main; the lobby's kept lane is not touched.
        assert_eq!(lanes.reconcile(&plan(&sections, 1, &screens())), [Action::ShowMain { screen: "right".into() }]);
        assert!(lanes.has("lobby") && !lanes.has("right"));
        // Message: the stream goes blank.
        assert_eq!(lanes.reconcile(&plan(&sections, 2, &screens())), [Action::Blank { screen: "stream".into() }]);
        // Post-Service: the stream is Main again.
        assert_eq!(lanes.reconcile(&plan(&sections, 3, &screens())), [Action::ShowMain { screen: "stream".into() }]);
    }

    #[test]
    fn editing_a_running_lane_starts_it_over() {
        let (mut l, keys) = service();
        let mut lanes = Lanes::default();
        lanes.reconcile(&plan(&l.sections(), 0, &screens()));
        l.lane_add(&keys[0], &sc("right"), Entry::new("Trivia 3", "trivia:{}")).unwrap();
        let a = lanes.reconcile(&plan(&l.sections(), 0, &screens()));
        assert_eq!(a.len(), 1);
        assert!(matches!(&a[0], Action::Start { screen, .. } if screen == "right"));
    }

    #[test]
    fn clear_all_ends_every_lane_until_a_section_gives_a_screen_another() {
        let (l, keys) = service();
        let sections = l.sections();
        let mut lanes = Lanes::default();
        let plans = plan(&sections, 0, &screens());
        lanes.reconcile(&plans);
        let mut ended = lanes.end_all(&plans);
        ended.sort();
        assert_eq!(ended, ["lobby", "right"]);
        // Still in the Pre-Service: nothing starts again, even when Main moves or the list is rechecked.
        assert!(lanes.reconcile(&plan(&sections, 0, &screens())).is_empty());
        // Worship: the kept lobby lane is the same lane that was ended, so it stays ended.
        assert!(lanes.reconcile(&plan(&sections, 1, &screens())).is_empty());
        assert!(!lanes.has("lobby"));
        // The Message gives the stream (and could give the lobby) a lane of its own: that one starts.
        let a = lanes.reconcile(&plan(&sections, 2, &screens()));
        assert_eq!(a, [Action::Blank { screen: "stream".into() }]);
        // A new lane for the lobby later in the service starts too.
        let mut l2 = l.clone();
        l2.lane_add(&keys[3], &sc("lobby"), Entry::new("Thanks", "file:t")).unwrap();
        loop_all(&mut l2);
        let a = lanes.reconcile(&plan(&l2.sections(), 3, &screens()));
        assert!(a.iter().any(|x| matches!(x, Action::Start { screen, .. } if screen == "lobby")));
    }

    #[test]
    fn show_main_or_clear_on_one_screen_ends_only_that_screens_lane() {
        let (l, _) = service();
        let sections = l.sections();
        let mut lanes = Lanes::default();
        let plans = plan(&sections, 0, &screens());
        lanes.reconcile(&plans);
        assert!(lanes.end_screen("right", &plans));
        assert!(lanes.has("lobby") && !lanes.has("right"));
        assert!(lanes.reconcile(&plans).is_empty(), "a rescan does not bring it back");
        assert!(!lanes.end_screen("right", &plans), "nothing was running there");
    }

    #[test]
    fn opening_another_service_or_playlist_ends_everything_and_forgets_it() {
        let (l, _) = service();
        let plans = plan(&l.sections(), 0, &screens());
        let mut lanes = Lanes::default();
        lanes.service = Some("s".into());
        lanes.reconcile(&plans);
        lanes.end_screen("lobby", &plans);
        let mut gone = lanes.reset();
        gone.sort();
        assert_eq!(gone, ["right"]);
        assert_eq!(lanes.service, None);
        // Back in a service: lanes start fresh, including the one that had been ended by hand.
        let a = lanes.reconcile(&plans);
        assert_eq!(a.len(), 2);
    }

    #[test]
    fn items_outside_the_service_do_not_move_the_lanes() {
        // Lanes follow the *section* Main is in, which main.rs reads only from the service's own slides;
        // showing a library presentation gives no section, so nothing is asked of Lanes at all.
        let (l, _) = service();
        let plans = plan(&l.sections(), 0, &screens());
        let mut lanes = Lanes::default();
        lanes.reconcile(&plans);
        assert!(lanes.tick(Instant::now()).is_empty());
        assert!(lanes.has("right") && lanes.has("lobby"));
    }

    #[test]
    fn a_lane_goes_round_on_its_own_timer_and_one_slide_stays_up() {
        let t0 = Instant::now();
        let mut c = Clock::new(vec![8, 8, 20], t0);
        assert_eq!(c.tick(t0 + Duration::from_secs(7)), None);
        assert_eq!(c.tick(t0 + Duration::from_secs(8)), Some(1));
        assert_eq!(c.tick(t0 + Duration::from_secs(9)), None, "the second slide gets its full time");
        assert_eq!(c.tick(t0 + Duration::from_secs(16)), Some(2));
        assert_eq!(c.tick(t0 + Duration::from_secs(36)), Some(0), "after the last, the first again");
        let mut one = Clock::new(vec![8], t0);
        assert_eq!(one.tick(t0 + Duration::from_secs(3600)), None, "one slide stays up");
        assert_eq!(one.at(), 0);
        let mut lanes = Lanes::default();
        let (l, _) = service();
        lanes.reconcile(&plan(&l.sections(), 0, &screens()));
        lanes.begin("right", &looping(&sc("right")), vec![5, 5], t0, None);
        lanes.begin("lobby", &looping(&sc("lobby")), vec![30], t0, None);
        assert_eq!(lanes.tick(t0 + Duration::from_secs(6)), [("right".to_string(), 1)]);
    }

    #[test]
    fn a_lane_never_names_the_stage_screen() {
        let (mut l, keys) = service();
        assert!(l.lane_add(&keys[0], &sc("stage"), Entry::new("x", "file:x")).is_err());
    }

    #[test]
    fn lanes_are_stored_in_the_heading_and_old_services_load_unchanged() {
        let old = r#"{"id":"a","name":"S","items":[{"name":"Pre-Service","src":"section:Pre-Service","kind":"loop","sid":"p"},{"name":"x","src":"file:x"}],"date":"2026-12-06"}"#;
        let l: List = serde_json::from_str(old).unwrap();
        assert!(l.sections().iter().all(|s| s.lanes.is_empty()));
        assert_eq!(serde_json::to_value(&l).unwrap(), serde_json::from_str::<serde_json::Value>(old).unwrap(), "saved as it was");
        // A lane is a field of the heading: a version without lanes keeps it as it is.
        let (with, keys) = service();
        let text = serde_json::to_string(&with).unwrap();
        let back: List = serde_json::from_str(&text).unwrap();
        assert_eq!(back, with);
        assert_eq!(back.lane(&keys[0], "screen:lobby").map(|x| (x.keep, x.summary())), Some((true, "QR code (kept)".to_string())));
        assert_eq!(back.lane(&keys[0], "screen:right").map(|x| x.summary()), Some("2 items".to_string()));
        assert_eq!(back.lane(&keys[2], "screen:stream").map(|x| x.summary()), Some("Blank".to_string()));
        // A lane from a newer version with fields this one doesn't know is kept too.
        let newer: Lane = serde_json::from_str(r#"{"screen":"lobby","mode":"items","fancy":1}"#).unwrap();
        assert_eq!(serde_json::to_value(&newer).unwrap()["fancy"], 1);
    }

    #[test]
    fn a_lane_can_stop_on_its_last_slide_or_play_in_a_mixed_order() {
        let t0 = Instant::now();
        let mut lane = Lane::new(&sc("right"));
        // Loop off: the timer never moves it; the operator does, by clicking tiles.
        lane.at_end = AtEnd::Stay;
        let mut c = Clock::for_lane(&lane, vec![5, 5, 5], t0);
        assert_eq!(c.tick(t0 + Duration::from_secs(600)), None, "it stays on the tile until another is clicked");
        c.go(2, t0);
        assert_eq!((c.at(), c.tick(t0 + Duration::from_secs(600))), (2, None));
        // Loop on starts over.
        lane.at_end = AtEnd::Loop;
        let mut c = Clock::for_lane(&lane, vec![5, 5], t0);
        assert_eq!(c.tick(t0 + Duration::from_secs(5)), Some(1));
        assert_eq!(c.tick(t0 + Duration::from_secs(10)), Some(0));
        // Shuffle plays every slide once per round, in some order.
        lane.shuffle = true;
        let mut c = Clock::for_lane(&lane, vec![1; 8], t0);
        let mut seen = vec![c.at()];
        for s in 1..8 {
            seen.push(c.tick(t0 + Duration::from_secs(s)).unwrap());
        }
        seen.sort();
        assert_eq!(seen, (0..8).collect::<Vec<_>>());
        // A lane written before these options (no fields) loops in order, as before.
        let old: Lane = serde_json::from_str(r#"{"screen":"right","mode":"items"}"#).unwrap();
        assert!(!old.shuffle && old.at_end == AtEnd::Loop);
        assert!(serde_json::to_value(&old).unwrap().get("shuffle").is_none(), "unchanged lanes write no new fields");
        // Loop off is stored as at_end 1; Loop on leaves the field out.
        let mut lane = Lane::new("screen:right");
        assert_eq!(serde_json::to_value(&lane).unwrap()["at_end"], 1);
        lane.at_end = AtEnd::Loop;
        assert!(serde_json::to_value(&lane).unwrap().get("at_end").is_none());
    }

    #[test]
    fn a_slides_time_is_its_items_own_or_the_lanes() {
        let mut lane = Lane::new(&sc("right"));
        lane.every = 10;
        let mut slow = Entry::new("Slow", "file:s");
        slow.extra.insert("loop_secs".into(), 30.into());
        lane.items = vec![Entry::new("Fast", "file:f"), slow];
        let slide = |item: usize, src: &str| crate::deck::Slide { group: String::new(), text: String::new(), notes: String::new(), uuid: String::new(), group_color: None, scene: None, media: None, item, transition: None, effect: None, source: src.into(), team_item_id: None, service_item: None };
        let slides = [slide(0, "file:f"), slide(1, "file:s"), slide(1, "file:s")];
        let none = |_: &crate::deck::Slide| None;
        assert_eq!(slide_secs(&lane, &slides, &["Fast".into(), "Slow".into()], none), [10, 30, 30]);
        // "Videos: play to end": a 45-second video keeps its slide up for the video; "Use timer": the times above.
        let video = |s: &crate::deck::Slide| (s.source == "file:f").then_some(45);
        assert_eq!(slide_secs(&lane, &slides, &["Fast".into(), "Slow".into()], video), [45, 30, 30]);
        lane.videos_timed = true;
        assert_eq!(slide_secs(&lane, &slides, &["Fast".into(), "Slow".into()], video), [10, 30, 30]);
    }
}
