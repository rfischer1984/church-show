//! Carries Loop sections out on Main (the rules are in loops.rs).

use super::*;
use loops::{Loop, Main, Plan};

impl App {
    /// The section Main is in runs its loop and its countdown, only while presenting.
    /// `edited`: the live deck was loaded again.
    pub(crate) fn loop_update(&mut self, edited: bool) {
        let live = self.src.strip_prefix("op:").filter(|_| self.output.is_some());
        let plan = live.and_then(|id| match oplist::running_list(id) {
            Ok(list) => Plan::of(&list?.0, &self.raw_slides, self.index),
            Err(e) => {
                eprintln!("warning: can't check the running loop: {e}");
                // The one going round stays, if Main is still in its section.
                self.looping.as_ref().and_then(|run| run.plan_for(id, self.index))
            }
        });
        let (until, at) = plan.as_ref().and_then(Plan::countdown).map_or((None, 0), |(t, at)| (Some(t), at));
        // A countdown item on Main: the time left fills the screen.
        let item = live.filter(|_| self.raw_slides.get(self.index).is_some_and(|s| s.source.starts_with("countdown:")));
        let (until, at) = match item {
            Some(id) => (oplist::find(id).and_then(|l| l.start()).or(Some(0)), countdown::ITEM),
            None => (until, at),
        };
        countdown::set(until, at);
        let now = Instant::now();
        self.looping = match (plan, self.looping.take()) {
            (Some(p), Some(mut run)) => {
                run.follow(p, self.index, edited, now);
                Some(run)
            }
            (Some(p), None) => Some(Loop::new(p, self.index, now)),
            (None, _) => None,
        };
    }

    /// Moves Main on when the slide's time is up. True if it did.
    pub(crate) fn loop_tick(&mut self) -> bool {
        let main = Main {
            at: self.index,
            held: self.held(),
            self_timed: self.trivia.as_ref().is_some_and(|t| t.index == self.index),
            video: self.video_timing().and_then(|(pos, len)| Some((pos, len?))),
        };
        let Some(run) = &mut self.looping else { return false };
        let clock = chrono::Local::now();
        // Clocks count in microseconds at best: the last digits of the nanoseconds never change.
        let roll = clock.timestamp_subsec_micros() as usize;
        let Some(step) = run.tick(Instant::now(), clock.timestamp(), main, roll) else { return false };
        self.go(step.to);
        if step.started_over {
            self.loop_started_over();
        }
        self.publish();
        true
    }
}
