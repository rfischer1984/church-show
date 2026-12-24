//! The undo history: the last few changes, each with what undoes it and what does it again.
//! A new change forgets what could have been redone.

/// How many changes are kept.
pub(super) const LIMIT: usize = 50;

/// One change: what to say, how to take it back, how to do it again.
pub(super) struct Entry<T> {
    pub label: String,
    /// The presentation (its file) the change was made to, so all its changes can be dropped
    /// together when the file turns out to have changed since.
    pub key: Option<String>,
    pub undo: T,
    pub redo: T,
}

pub(super) struct History<T> {
    undo: Vec<Entry<T>>,
    redo: Vec<Entry<T>>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        History { undo: Vec::new(), redo: Vec::new() }
    }
}

impl<T: Clone> History<T> {
    /// A change was made: it can be undone, and nothing can be redone any more.
    pub fn push(&mut self, e: Entry<T>) {
        self.redo.clear();
        self.undo.push(e);
        if self.undo.len() > LIMIT {
            self.undo.remove(0);
        }
    }

    /// The newest change moves to the redo side. Returns its label and what takes it back.
    pub fn undo(&mut self) -> Option<(String, T)> {
        let e = self.undo.pop()?;
        let out = (e.label.clone(), e.undo.clone());
        self.redo.push(e);
        Some(out)
    }

    /// The newest undone change moves back. Returns its label and what does it again.
    pub fn redo(&mut self) -> Option<(String, T)> {
        let e = self.redo.pop()?;
        let out = (e.label.clone(), e.redo.clone());
        self.undo.push(e);
        Some(out)
    }

    /// A change failed to apply. Leave it on the same side so it can be retried.
    pub fn retry(&mut self, undo: bool) {
        let (from, to) = if undo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        if let Some(entry) = from.pop() {
            to.push(entry);
        }
    }

    /// Drops every change made to this presentation, on both sides.
    pub fn forget(&mut self, key: &str) {
        self.undo.retain(|e| e.key.as_deref() != Some(key));
        self.redo.retain(|e| e.key.as_deref() != Some(key));
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(n: &str) -> Entry<String> {
        Entry { label: n.into(), key: None, undo: format!("undo {n}"), redo: format!("redo {n}") }
    }

    #[test]
    fn forgetting_a_presentation_drops_all_its_changes_and_only_those() {
        let k = |n: &str, key: &str| Entry { key: Some(key.into()), ..e(n) };
        let mut h = History::default();
        h.push(k("a1", "A"));
        h.push(k("b1", "B"));
        h.push(k("a2", "A"));
        h.undo();
        assert!(h.can_redo());
        h.forget("A");
        assert!(!h.can_redo());
        assert_eq!(h.undo().map(|x| x.0), Some("b1".into()));
        assert_eq!(h.undo(), None);
    }

    #[test]
    fn undo_goes_back_one_change_at_a_time_and_redo_forward() {
        let mut h = History::default();
        h.push(e("a"));
        h.push(e("b"));
        assert_eq!(h.undo(), Some(("b".into(), "undo b".into())));
        assert_eq!(h.undo(), Some(("a".into(), "undo a".into())));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo(), Some(("a".into(), "redo a".into())));
        assert_eq!(h.redo(), Some(("b".into(), "redo b".into())));
        assert_eq!(h.redo(), None);
        // After redoing both, undo starts from the newest again.
        assert_eq!(h.undo().map(|x| x.0), Some("b".into()));
    }

    #[test]
    fn failed_steps_stay_on_the_same_side() {
        let mut h = History::default();
        h.push(e("a"));
        assert_eq!(h.undo(), Some(("a".into(), "undo a".into())));
        h.retry(true);
        assert!(!h.can_redo());
        assert_eq!(h.undo(), Some(("a".into(), "undo a".into())));
        assert_eq!(h.redo(), Some(("a".into(), "redo a".into())));
        h.retry(false);
        assert!(!h.can_undo());
        assert_eq!(h.redo(), Some(("a".into(), "redo a".into())));
    }

    #[test]
    fn a_new_change_clears_redo() {
        let mut h = History::default();
        h.push(e("a"));
        h.push(e("b"));
        h.undo();
        assert!(h.can_redo());
        h.push(e("c"));
        assert!(!h.can_redo());
        assert_eq!(h.undo().map(|x| x.0), Some("c".into()));
        assert_eq!(h.undo().map(|x| x.0), Some("a".into()));
    }

    #[test]
    fn only_the_newest_changes_are_kept() {
        let mut h = History::default();
        for i in 0..LIMIT + 5 {
            h.push(e(&i.to_string()));
        }
        let mut n = 0;
        let mut last = String::new();
        while let Some((l, _)) = h.undo() {
            n += 1;
            last = l;
        }
        assert_eq!(n, LIMIT);
        assert_eq!(last, "5");
    }
}
