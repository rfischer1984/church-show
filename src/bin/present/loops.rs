//! How a Loop section goes round on Main: which slide comes next and when. A section with Countdown on
//! that isn't a Loop has a plan too, for its countdown and what happens at the service's start time.
//! The show carries it out (apploops.rs), so it doesn't matter what the workspace has open.

use crate::deck::Slide;
use crate::oplist::{List, LoopOpts, SectionKind};
use std::time::{Duration, Instant};

/// How long before a video's end it counts as played.
const VIDEO_END: f64 = 0.4;

/// What the section Main is in asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    service: String,
    section: String,
    /// A Loop section: its slides go round. Otherwise the clicker moves them.
    advance: bool,
    /// The section's slides in order, each with how long it stays up in seconds (None: skipped).
    slides: Vec<(usize, Option<u32>)>,
    /// The first slide of the section after it.
    after: Option<usize>,
    opts: LoopOpts,
    /// The loop's own time, for slides without one.
    every: u32,
    /// When the service starts (Unix seconds).
    start: Option<i64>,
    countdown: bool,
}

impl Plan {
    /// The plan of the section slide `at` is in, if it's a Loop or shows a countdown.
    pub fn of(list: &List, slides: &[Slide], at: usize) -> Option<Plan> {
        let entries = crate::oplist::entries_for_slides(&list.items, slides.iter().map(|s| (s.source.as_str(), s.item)));
        let key = entries.get(at)?.as_ref()?.0.clone();
        let s = list.section(&key).filter(|s| s.kind == SectionKind::Loop || s.countdown)?;
        let mut own = Vec::new();
        let mut after = None;
        for (i, (e, slide)) in entries.iter().zip(slides).enumerate() {
            let Some((k, _, entry)) = e else { continue };
            if *k == key {
                // Video-style trivia times itself: a loop waits for each question and answer.
                let secs = crate::deck::trivia_secs(slide).or(entry.loop_secs()).unwrap_or(s.every);
                own.push((i, (!entry.loop_skip()).then_some(secs)));
            } else if !own.is_empty() && after.is_none() {
                after = Some(i);
            }
        }
        Some(Plan {
            service: list.id.clone(),
            section: key,
            advance: s.kind == SectionKind::Loop,
            slides: own,
            after,
            opts: s.opts,
            every: s.every,
            start: list.start(),
            countdown: s.countdown,
        })
    }

    /// The countdown it asks for: the service's start, and where on the screen.
    pub fn countdown(&self) -> Option<(i64, u8)> {
        self.start.filter(|_| self.countdown).map(|t| (t, self.opts.countdown_at))
    }

    /// How long slide `i` stays up.
    fn time_of(&self, i: usize) -> Duration {
        let own = self.slides.iter().find(|s| s.0 == i).and_then(|s| s.1);
        Duration::from_secs(own.unwrap_or(self.every).into())
    }

    /// The slide after `shown` (the first after the last). None: it stays on this one.
    fn next(&self, shown: usize, roll: usize) -> Option<usize> {
        let round: Vec<usize> = self.slides.iter().filter(|s| s.1.is_some()).map(|s| s.0).collect();
        if self.opts.shuffle && round.len() > 1 {
            let others: Vec<usize> = round.into_iter().filter(|i| *i != shown).collect();
            return Some(others[roll % others.len()]);
        }
        let first = *round.first()?;
        let Some(at) = round.iter().position(|i| *i == shown) else { return Some(first) };
        match (round.get(at + 1), self.opts.at_end) {
            (Some(n), _) => Some(*n),
            (None, 1) => None,
            (None, 2) => self.after,
            (None, _) => Some(first),
        }
    }
}

/// Main as a tick finds it.
#[derive(Clone, Copy, Debug)]
pub struct Main {
    /// The slide it's on.
    pub at: usize,
    /// Taken off the air by hand (Black, or cleared with nothing left up).
    pub held: bool,
    /// The slide times itself and goes on by itself (video-style trivia).
    pub self_timed: bool,
    /// The video that's up: seconds in, and its length (None: it's still opening).
    pub video: Option<(f64, Option<f64>)>,
}

/// The section going round.
pub struct Loop {
    plan: Plan,
    shown: usize,
    /// When the next slide is due (None: it stays on this one).
    due: Option<Instant>,
    /// Seconds left of the video at the last tick, until it has played once.
    video_left: Option<f64>,
    video_played: bool,
}

impl Loop {
    pub fn new(plan: Plan, at: usize, now: Instant) -> Loop {
        let mut run = Loop { plan, shown: at, due: None, video_left: None, video_played: false };
        run.show(at, now);
        run
    }

    /// Slide `at` is up: its full time starts now.
    fn show(&mut self, at: usize, now: Instant) {
        self.shown = at;
        self.due = Some(now + self.plan.time_of(at));
        self.video_left = None;
        self.video_played = false;
    }

    /// Its plan, if slide `at` of service `id` is in this section.
    pub fn plan_for(&self, id: &str, at: usize) -> Option<Plan> {
        (self.plan.service == id && self.plan.slides.iter().any(|s| s.0 == at)).then(|| self.plan.clone())
    }

    /// The service changed (`edited`: its slides were loaded again), or Main moved. An edit that leaves this slide's time and the Loop Options
    /// alone doesn't start its time again. Another section, or a changed setting, does.
    pub fn follow(&mut self, plan: Plan, at: usize, edited: bool, now: Instant) {
        let old = std::mem::replace(&mut self.plan, plan);
        let new = &self.plan;
        let same = (&old.service, &old.section, old.advance, &old.opts, old.every, old.start)
            == (&new.service, &new.section, new.advance, &new.opts, new.every, new.start)
            && old.time_of(self.shown) == new.time_of(at);
        if !same {
            self.show(at, now);
        } else if edited || old.slides != new.slides {
            // The slide that's up may have another place now.
            self.shown = at;
            // It may have been waiting on the last slide, which isn't the last any more.
            self.due.get_or_insert(now + self.plan.time_of(at));
        }
    }

    /// The slide Main goes to now, if it's time. `clock` is the time of day (Unix seconds), `roll` any number (picks the slide when shuffling).
    pub fn tick(&mut self, now: Instant, clock: i64, main: Main, roll: usize) -> Option<usize> {
        // Picked by hand.
        if main.at != self.shown {
            self.show(main.at, now);
        }
        // The video was playing and is opened again (the slide was clicked): it plays from its beginning.
        if self.video_left.is_some() && matches!(main.video, Some((_, None))) {
            self.show(main.at, now);
        }
        // It waits, or the next slide would come up on its own. What's due at the start time waits too.
        if main.held {
            self.show(main.at, now);
            return None;
        }
        if self.plan.opts.at_start == 1
            && self.plan.start.is_some_and(|t| clock >= t)
            && let Some(to) = self.plan.after
        {
            return Some(to);
        }
        if !self.plan.advance || main.self_timed || self.video_playing(now, main.video) || self.due.is_none_or(|t| now < t) {
            return None;
        }
        let Some(to) = self.plan.next(self.shown, roll) else {
            self.due = None;
            return None;
        };
        let moves = to != self.shown;
        self.show(to, now);
        moves.then_some(to)
    }

    /// A video plays to its end first (once, if it repeats), and the next slide is due then.
    fn video_playing(&mut self, now: Instant, video: Option<(f64, Option<f64>)>) -> bool {
        let Some((pos, len)) = video.and_then(|(pos, len)| Some((pos, len?))).filter(|_| !self.plan.opts.videos_timed && !self.video_played) else { return false };
        let left = len - pos;
        // It was about to end and is at its beginning again.
        let repeated = self.video_left.is_some_and(|before| before < 1.0 && left > before);
        self.video_left = Some(left);
        if left <= VIDEO_END || repeated {
            self.video_played = true;
            return false;
        }
        self.due = Some(now + Duration::from_secs_f64(VIDEO_END));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oplist::{section_of_kind, Entry};

    const START: i64 = 1_000_000;
    const NOWHERE: [usize; 0] = [];

    /// Welcome (slides 0 to 2) then Worship (slide 3), `every` 10 seconds.
    fn service() -> List {
        let mut l = List { id: "s".into(), name: "S".into(), date: Some("2026-12-06".into()), time: Some("10:00".into()), ..Default::default() };
        let mut welcome = section_of_kind("Welcome", SectionKind::Loop);
        welcome.extra.insert("every".into(), 10.into());
        l.items.push(welcome);
        for n in ["a", "b", "c"] {
            l.items.push(Entry::new(n, &format!("file:{n}")));
        }
        l.items.push(section_of_kind("Worship", SectionKind::Worship));
        l.items.push(Entry::new("song", "file:song"));
        l
    }

    fn slides(l: &List) -> Vec<Slide> {
        l.items.iter().filter(|e| !e.is_section()).enumerate().map(|(item, e)| Slide {
            group: String::new(), text: String::new(), notes: String::new(), uuid: e.name.clone(), group_color: None, scene: None, media: None,
            item, transition: None, effect: None, source: e.src.clone(), team_item_id: None, service_item: None,
        }).collect()
    }

    fn set(l: &mut List, item: usize, field: &str, value: impl Into<serde_json::Value>) {
        l.items[item].extra.insert(field.into(), value.into());
    }

    /// A show on a clock of its own: `run` lets seconds pass and collects the slides Main goes to.
    struct Show {
        run: Loop,
        main: Main,
        now: Instant,
        clock: i64,
        roll: usize,
    }

    impl Show {
        fn new(l: &List, at: usize) -> Show {
            let mut plan = Plan::of(l, &slides(l), at).expect("a loop");
            plan.start = Some(START);
            let now = Instant::now();
            Show { run: Loop::new(plan, at, now), main: Main { at, held: false, self_timed: false, video: None }, now, clock: START - 3600, roll: 0 }
        }
        fn run(&mut self, secs: f64) -> Vec<usize> {
            let mut went = Vec::new();
            for _ in 0..(secs * 10.0).round() as usize {
                self.now += Duration::from_millis(100);
                if let Some((pos, Some(len))) = &mut self.main.video {
                    *pos = (*pos + 0.1).min(*len);
                }
                self.roll += 1;
                if let Some(to) = self.run.tick(self.now, self.clock, self.main, self.roll) {
                    self.main.at = to;
                    self.main.video = None;
                    went.push(to);
                }
            }
            went
        }
        fn edit(&mut self, l: &List, at: usize) {
            let mut plan = Plan::of(l, &slides(l), at).unwrap();
            plan.start = Some(START);
            self.main.at = at;
            self.run.follow(plan, at, true, self.now);
        }
    }

    #[test]
    fn a_loop_shows_each_slide_for_its_time_and_starts_over() {
        let mut s = Show::new(&service(), 0);
        assert_eq!(s.run(9.0), NOWHERE);
        assert_eq!(s.run(22.0), [1, 2, 0]);
    }

    #[test]
    fn an_item_can_have_its_own_time_or_be_skipped() {
        let mut l = service();
        set(&mut l, 1, "loop_secs", 3);
        set(&mut l, 2, "loop_skip", true);
        let mut s = Show::new(&l, 0);
        assert_eq!(s.run(3.5), [2]);
        assert_eq!(s.run(9.0), NOWHERE);
        assert_eq!(s.run(1.0), [0]);
    }

    #[test]
    fn a_skipped_slide_picked_by_hand_leads_back_to_the_first() {
        let mut l = service();
        set(&mut l, 2, "loop_skip", true);
        assert_eq!(Show::new(&l, 1).run(10.5), [0]);
    }

    #[test]
    fn after_the_last_slide_it_can_stay_or_go_on() {
        let mut l = service();
        set(&mut l, 0, "at_end", 1);
        assert_eq!(Show::new(&l, 1).run(7300.0), [2]);
        set(&mut l, 0, "at_end", 2);
        let mut s = Show::new(&l, 2);
        assert_eq!(s.run(10.5), [3]);
    }

    #[test]
    fn shuffle_never_repeats_the_slide_that_is_up() {
        let mut l = service();
        set(&mut l, 0, "shuffle", true);
        let went = Show::new(&l, 0).run(1000.0);
        assert!(went.len() > 90);
        assert!(went.iter().all(|i| *i < 3));
        assert!(went.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn a_slide_picked_by_hand_gets_its_full_time() {
        let mut s = Show::new(&service(), 0);
        s.run(8.0);
        s.main.at = 2;
        assert_eq!(s.run(9.0), NOWHERE);
        assert_eq!(s.run(1.5), [0]);
    }

    #[test]
    fn it_waits_while_the_screen_is_black_or_cleared() {
        let mut s = Show::new(&service(), 0);
        s.main.held = true;
        assert_eq!(s.run(60.0), NOWHERE);
        s.main.held = false;
        assert_eq!(s.run(9.0), NOWHERE);
        assert_eq!(s.run(1.5), [1]);
    }

    #[test]
    fn at_the_start_time_it_goes_on_to_the_next_section() {
        let mut l = service();
        let mut stays = Show::new(&l, 0);
        stays.clock = START;
        assert_eq!(stays.run(1.0), NOWHERE, "Keep looping");
        set(&mut l, 0, "at_start", 1);
        let mut s = Show::new(&l, 0);
        assert_eq!(s.run(1.0), NOWHERE);
        s.clock = START;
        assert_eq!(s.run(0.1), [3]);
    }

    #[test]
    fn a_black_screen_at_the_start_time_stays_black_until_it_is_brought_back() {
        let mut l = service();
        set(&mut l, 0, "at_start", 1);
        let mut s = Show::new(&l, 0);
        s.main.held = true;
        s.clock = START;
        assert_eq!(s.run(120.0), NOWHERE);
        s.main.held = false;
        assert_eq!(s.run(0.1), [3]);
    }

    #[test]
    fn with_no_section_after_it_the_loop_keeps_going_at_the_start_time() {
        let mut l = service();
        l.items.truncate(4);
        set(&mut l, 0, "at_start", 1);
        let mut s = Show::new(&l, 0);
        s.clock = START;
        assert_eq!(s.run(10.5), [1]);
    }

    #[test]
    fn a_countdown_section_that_is_not_a_loop_leaves_the_slides_to_the_clicker() {
        let mut l = service();
        l.items[0] = section_of_kind("Welcome", SectionKind::Other);
        assert!(Plan::of(&l, &slides(&l), 0).is_none());
        set(&mut l, 0, "countdown", true);
        set(&mut l, 0, "at_start", 1);
        let mut s = Show::new(&l, 0);
        assert_eq!(s.run.plan.countdown(), Some((START, 0)));
        assert_eq!(s.run(60.0), NOWHERE);
        s.clock = START;
        assert_eq!(s.run(0.1), [3]);
    }

    #[test]
    fn a_video_plays_to_its_end_whatever_the_loop_time() {
        let mut s = Show::new(&service(), 0);
        s.main.video = Some((0.0, Some(25.0)));
        assert_eq!(s.run(24.0), NOWHERE);
        assert_eq!(s.run(1.5), [1]);
        let mut short = Show::new(&service(), 0);
        short.main.video = Some((0.0, Some(5.0)));
        assert_eq!(short.run(5.5), [1]);
    }

    #[test]
    fn videos_can_use_the_loop_time() {
        let mut l = service();
        set(&mut l, 0, "videos", "timer");
        let mut s = Show::new(&l, 0);
        s.main.video = Some((0.0, Some(25.0)));
        assert_eq!(s.run(10.5), [1]);
    }

    #[test]
    fn a_repeating_video_plays_once() {
        let mut s = Show::new(&service(), 0);
        s.main.video = Some((0.0, Some(25.0)));
        s.run(24.5);
        s.main.video = Some((0.0, Some(25.0)));
        assert_eq!(s.run(0.6), [1]);
    }

    #[test]
    fn a_video_opened_again_is_not_taken_for_a_finished_one() {
        let mut s = Show::new(&service(), 0);
        s.main.video = Some((0.0, Some(25.0)));
        assert_eq!(s.run(5.0), NOWHERE);
        // Opening it held everything up for longer than a finished video is waited for.
        s.now += Duration::from_millis(600);
        s.main.video = Some((0.0, None));
        assert_eq!(s.run(1.0), NOWHERE);
        s.main.video = Some((0.0, Some(25.0)));
        assert_eq!(s.run(24.0), NOWHERE);
        assert_eq!(s.run(1.5), [1], "it played to its end");
    }

    #[test]
    fn a_video_that_never_opens_does_not_stop_the_loop() {
        let mut s = Show::new(&service(), 0);
        s.main.video = Some((0.0, None));
        assert_eq!(s.run(10.5), [1]);
    }

    #[test]
    fn a_paused_video_is_waited_for() {
        let mut s = Show::new(&service(), 0);
        for _ in 0..600 {
            s.main.video = Some((3.0, Some(25.0)));
            assert_eq!(s.run(0.1), NOWHERE);
        }
    }

    #[test]
    fn trivia_that_times_itself_is_waited_for() {
        let mut s = Show::new(&service(), 0);
        s.main.self_timed = true;
        assert_eq!(s.run(30.0), NOWHERE);
        s.main.self_timed = false;
        assert_eq!(s.run(0.1), [1]);
    }

    #[test]
    fn an_edit_elsewhere_does_not_start_the_slides_time_again() {
        let mut l = service();
        let mut s = Show::new(&l, 1);
        s.run(8.0);
        l.items.insert(1, Entry::new("new", "file:new"));
        s.edit(&l, 2);
        assert_eq!(s.run(2.5), [3]);
        assert_eq!(s.run(20.0), [0, 1], "the item added takes its turn");
    }

    #[test]
    fn moving_the_slide_that_is_up_does_not_start_its_time_again() {
        let mut l = service();
        let mut s = Show::new(&l, 0);
        s.run(8.0);
        l.items.swap(1, 2);
        s.edit(&l, 1);
        assert_eq!(s.run(2.5), [2]);
    }

    #[test]
    fn a_changed_setting_starts_the_slides_time_again() {
        let mut l = service();
        let mut s = Show::new(&l, 0);
        s.run(8.0);
        set(&mut l, 0, "every", 4);
        s.edit(&l, 0);
        assert_eq!(s.run(3.5), NOWHERE);
        assert_eq!(s.run(1.0), [1]);
    }

    #[test]
    fn an_item_added_after_the_last_slide_wakes_a_loop_that_stayed_on_it() {
        let mut l = service();
        set(&mut l, 0, "at_end", 1);
        let mut s = Show::new(&l, 2);
        assert_eq!(s.run(60.0), NOWHERE);
        l.items.insert(4, Entry::new("new", "file:new"));
        s.edit(&l, 2);
        assert_eq!(s.run(10.5), [3]);
    }
}
