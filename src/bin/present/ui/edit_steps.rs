//! Undo and Redo in Edit: the presentation before each change.

use churchshow::doc::Doc;
use std::time::{Duration, Instant};

/// How many changes Edit can take back.
const KEPT: usize = 100;
/// Typing, or dragging a slider, is one change until it stops for this long.
const PAUSE: Duration = Duration::from_millis(1500);

struct Step {
    doc: Doc,
    /// The slide that changed.
    cue: String,
}

#[derive(Default)]
pub(super) struct Steps {
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// The last change (what, slide, box) and when: more of the same right after it belongs to it.
    last: Option<(String, String, usize, Instant)>,
}

impl Steps {
    /// `what` was done to box `element` of slide `cue`; the presentation was `before`.
    pub(super) fn changed(&mut self, what: &str, cue: &str, element: usize, before: Doc) {
        self.changed_at(what, cue, element, before, Instant::now());
    }

    fn changed_at(&mut self, what: &str, cue: &str, element: usize, before: Doc, now: Instant) {
        let goes_on = matches!(what, "text" | "notes" | "look" | "frame" | "fill" | "background")
            && self.last.as_ref().is_some_and(|(w, c, e, at)| w == what && c == cue && *e == element && now.duration_since(*at) < PAUSE);
        self.last = Some((what.into(), cue.into(), element, now));
        self.redo.clear();
        if goes_on {
            return;
        }
        if self.undo.len() == KEPT {
            self.undo.remove(0);
        }
        self.undo.push(Step { doc: before, cue: cue.into() });
    }

    /// Takes the last change back (or, with `redo`, does it again). Returns the slide it was on.
    pub(super) fn go(&mut self, doc: &mut Doc, redo: bool) -> Option<String> {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let step = from.pop()?;
        self.last = None;
        to.push(Step { doc: std::mem::replace(doc, step.doc), cue: step.cue.clone() });
        Some(step.cue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Doc {
        Doc::new(name)
    }

    #[test]
    fn undo_takes_back_one_change_at_a_time_and_redo_does_it_again() {
        let mut steps = Steps::default();
        let mut doc = named("one");
        steps.changed("addtext", "s1", 0, std::mem::replace(&mut doc, named("two")));
        steps.changed("addtext", "s2", 0, std::mem::replace(&mut doc, named("three")));
        assert_eq!((steps.go(&mut doc, false).as_deref(), doc.name.as_str()), (Some("s2"), "two"));
        assert_eq!((steps.go(&mut doc, false).as_deref(), doc.name.as_str()), (Some("s1"), "one"));
        assert_eq!(steps.go(&mut doc, false), None, "nothing left");
        assert_eq!(doc.name, "one");
        steps.go(&mut doc, true);
        assert_eq!((steps.go(&mut doc, true).as_deref(), doc.name.as_str()), (Some("s2"), "three"));
        steps.go(&mut doc, false);
        steps.changed("addtext", "s1", 0, std::mem::replace(&mut doc, named("four")));
        assert_eq!(steps.go(&mut doc, true), None, "a new change ends Redo");
    }

    #[test]
    fn typing_is_one_change_until_it_pauses_or_moves_to_another_box() {
        let mut steps = Steps::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        steps.changed_at("text", "s", 0, named(""), t);
        steps.changed_at("text", "s", 0, named("H"), at(200));
        steps.changed_at("text", "s", 0, named("He"), at(1600));
        assert_eq!(steps.undo.len(), 1);
        steps.changed_at("text", "s", 1, named("Hel"), at(1700));
        steps.changed_at("text", "s", 1, named("Hello"), at(9000));
        assert_eq!(steps.undo.len(), 3);
        steps.changed_at("addtext", "s", 1, named("a"), at(9001));
        steps.changed_at("addtext", "s", 1, named("b"), at(9002));
        assert_eq!(steps.undo.len(), 5, "two boxes added are two changes");
    }
}
