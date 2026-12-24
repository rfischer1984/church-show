//! Settings pages kept in files of their own (Alerts and Stage, Services' starting sections and trivia
//! questions, Streaming): their changes wait here until Save, like every other setting, and go with
//! Don't Save. The pages show what's here, else what's saved.

use super::super::{SettingsData, Workspace};
use crate::servicesections::StartSection;
use slint::ComponentHandle;
use std::cell::RefCell;

/// Each store: what a page shows, how a page changes it, and how Save writes it.
macro_rules! stores {
    ($($field:ident: $ty:ty, read $read:expr, change $change:ident, merge $merge:expr, write $write:expr;)*) => {
        /// Each store as it was when first changed here (base) and as changed (draft).
        #[derive(Default)]
        struct Pending {
            $($field: Option<($ty, $ty)>,)*
        }

        $(
            /// What its page shows: the change waiting for Save, else what's saved.
            pub(in super::super) fn $field() -> $ty {
                PENDING.with_borrow(|p| p.$field.as_ref().map(|(_, d)| d.clone())).unwrap_or_else($read)
            }

            /// Changes it here; Save writes it.
            pub(in super::super) fn $change(ws: &Workspace, f: impl FnOnce(&mut $ty)) {
                let base = PENDING.with_borrow(|p| p.$field.as_ref().map(|(b, _)| b.clone())).unwrap_or_else($read);
                let mut v = $field();
                f(&mut v);
                PENDING.with_borrow_mut(|p| p.$field = Some((base, v)));
                changed(ws);
            }
        )*

        /// Writes the changes (Save). What couldn't be written stays here, so Save can try again.
        pub(super) fn commit() -> anyhow::Result<()> {
            $(
                if let Some((base, draft)) = PENDING.with_borrow(|p| p.$field.clone()) {
                    // What's saved now may have changed meanwhile (synced from another computer): only
                    // what changed here goes onto it.
                    let merge: fn($ty, $ty, $ty) -> $ty = $merge;
                    let write: fn($ty) -> anyhow::Result<()> = $write;
                    write(merge(base, draft, $read()))?;
                    PENDING.with_borrow_mut(|p| p.$field = None);
                }
            )*
            Ok(())
        }
    };
}

// Alerts and Streaming are kept on this computer only, so the draft is written as it is. Starting sections and
// trivia questions sync, so they're merged item by item.
stores! {
    alerts: crate::alerts::Store, read crate::alerts::read, change change_alerts, merge |_, d, _| d, write |a| crate::alerts::change(|s| *s = a);
    starts: Vec<StartSection>, read crate::servicesections::read, change change_starts,
        merge |b, d, n| merge_list(&b, &d, &n, |s| s.name.clone()), write |s| crate::servicesections::write(&s);
    trivia: crate::triviastore::Store, read crate::triviastore::read, change change_trivia,
        merge |b, d, n| crate::triviastore::Store { custom: merge_list(&b.custom, &d.custom, &n.custom, |c| c.id.clone()), recent: n.recent },
        write |t| crate::triviastore::write(&t);
    vmix: crate::vmix::Config, read crate::vmix::read, change change_vmix, merge |_, d, _| d, write |c| crate::vmix::change(|now| *now = c);
}

/// Three-way merge of a list by key: what's saved now (`now`), with what changed here between `base` and `draft`
/// laid on: entries added, changed or removed here, and the draft's order when it was changed here. Entries
/// changed elsewhere and not here stay as they are now.
fn merge_list<T: Clone + PartialEq>(base: &[T], draft: &[T], now: &[T], key: impl Fn(&T) -> String) -> Vec<T> {
    let keys = |l: &[T]| l.iter().map(&key).collect::<Vec<_>>();
    let mut out: Vec<T> = now.iter().filter(|n| {
        // Removed here: in base, not in the draft.
        let k = key(n);
        !(base.iter().any(|b| key(b) == k) && !draft.iter().any(|d| key(d) == k))
    }).cloned().collect();
    for d in draft {
        if base.contains(d) {
            continue;
        }
        match out.iter_mut().find(|o| key(o) == key(d)) {
            Some(o) => *o = d.clone(),
            None => out.push(d.clone()),
        }
    }
    if keys(base) != keys(draft) {
        let order = keys(draft);
        out.sort_by_key(|x| order.iter().position(|k| *k == key(x)).unwrap_or(usize::MAX));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::merge_list;

    #[test]
    fn a_change_from_another_computer_meanwhile_stays() {
        let key = |s: &(&str, i32)| s.0.to_string();
        let base = [("a", 1), ("b", 1), ("c", 1)];
        // Here: b changed, c removed, d added.
        let draft = [("a", 1), ("b", 2), ("d", 1)];
        // Meanwhile elsewhere: a changed, e added.
        let now = [("a", 5), ("b", 1), ("c", 1), ("e", 1)];
        assert_eq!(merge_list(&base, &draft, &now, key), [("a", 5), ("b", 2), ("d", 1), ("e", 1)]);
    }
}

thread_local! {
    static PENDING: RefCell<Pending> = RefCell::default();
}

/// Settings has a change to save (the footer's Save turns on).
fn changed(ws: &Workspace) {
    let sd = ws.global::<SettingsData>();
    sd.set_dirty(true);
    sd.set_just_saved(false);
}

/// Forgets the changes (Settings opened again, or Don't Save).
pub(super) fn clear() {
    PENDING.with_borrow_mut(|p| *p = Pending::default());
}

/// Checked before anything is written, so a bad value never leaves part of Settings saved.
pub(super) fn check() -> Result<(), String> {
    PENDING.with_borrow_mut(|p| p.vmix.as_mut().map_or(Ok(()), |(_, c)| c.validate()))
}
