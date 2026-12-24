//! Tells vMix what to show as the running section changes (the rules are in vmix.rs).

use super::*;
use crate::vmix::{self, SectionRef};

/// What was last sent for the running section.
#[derive(Default)]
pub(crate) struct Follow {
    sig: Option<(String, Option<(vmix::Shows, bool)>, bool)>,
    section: Option<SectionRef>,
    /// The last plan put Church Show's picture over the camera (not a vMix acknowledgement).
    overlay: bool,
}

impl App {
    /// The running section (and whether a Bible verse is on Main) is looked at again: when it
    /// changed, vMix is told what to show, and a question may be asked at the bottom.
    pub(crate) fn vmix_follow(&mut self, list: &oplist::List, section: &oplist::Section) {
        let cfg = vmix::read();
        // OBS is only a placeholder: no switching and no questions.
        if cfg.software != vmix::Software::Vmix {
            return;
        }
        let verse = self.src.starts_with("scripture:")
            || oplist::entries_for_slides(&list.items, self.raw_slides.iter().map(|s| (s.source.as_str(), s.item))).get(self.index).and_then(|e| e.as_ref()).is_some_and(|e| e.2.src.starts_with("scripture:"));
        let row = vmix::row_for_section(&cfg, &section.name, list.vmix_of(&section.key()));
        let sig = (section.key(), row, verse);
        if self.vmix.sig.as_ref() == Some(&sig) {
            return;
        }
        let h = vmix::handle();
        let now = SectionRef { key: section.key(), is_message: section.kind == oplist::SectionKind::Message || section.name.trim().eq_ignore_ascii_case("message") };
        if self.vmix.section.as_ref().is_none_or(|s| s.key != now.key) {
            let s = h.get();
            if let Some(n) = vmix::nudge(self.vmix.section.as_ref(), &now, s.state.streaming, s.reachable) {
                h.set_nudge(Some(n));
            } else {
                h.set_nudge(None);
            }
            self.vmix.section = Some(now);
        }
        self.vmix.sig = Some(sig);
        self.vmix.send(h, &cfg, row, verse);
    }

    /// Nothing is running any more (Stop presenting, another service or a playlist): Church Show's
    /// picture comes off the camera if it put it there, and the next section that runs is told to vMix afresh.
    pub(crate) fn vmix_reset(&mut self) {
        self.vmix.reset(vmix::handle(), &vmix::read());
    }
}

impl Follow {
    fn reset(&mut self, h: &vmix::Handle, cfg: &vmix::Config) {
        self.send(h, cfg, None, false);
        h.set_nudge(None);
        self.sig = None;
        self.section = None;
    }

    /// Tells vMix what `row` asks (None: only takes Church Show's picture off the camera, if it is up).
    fn send(&mut self, h: &vmix::Handle, cfg: &vmix::Config, row: Option<(vmix::Shows, bool)>, verse: bool) {
        let (calls, overlay) = vmix::plan_section(cfg, row, verse, self.overlay);
        self.overlay = overlay;
        // An empty plan cancels obsolete section work; the worker retains required overlay removal.
        h.send(vmix::Cmd::Apply(calls));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vmix::{Cmd, Nudge, Shows, Vmix};
    use vmix::tests::{cfg, fake, wait_for};

    #[test]
    fn stopped_or_unmapped_sections_cancel_an_offline_switch() {
        for stop in [true, false] {
            let f = fake();
            *f.drop_state.lock().unwrap() = 1000;
            let h = vmix::spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
            let mut follow = Follow::default();
            follow.send(&h, &cfg(f.port), Some((Shows::Hold, false)), false);
            wait_for("the offline section request", || *f.state_reads.lock().unwrap() > 0);
            if stop {
                follow.reset(&h, &cfg(f.port));
            } else {
                follow.send(&h, &cfg(f.port), None, false);
            }
            *f.drop_state.lock().unwrap() = 0;
            let before = *f.state_reads.lock().unwrap();
            h.send(Cmd::Config(cfg(f.port)));
            // A manual command still works, and two successful polls bracket pending section work.
            h.send(Cmd::StartRecording);
            wait_for("reconnecting", || h.get().reachable && *f.state_reads.lock().unwrap() >= before + 2);
            assert_eq!(*f.calls.lock().unwrap(), vec!["StartRecording"], "stop={stop}");
        }
    }

    #[test]
    fn stopping_clears_both_section_questions() {
        let f = fake();
        let h = vmix::spawn(cfg(f.port), |c| Box::new(Vmix::new(c)));
        let mut follow = Follow::default();
        for question in [Nudge::GoLive, Nudge::Stop] {
            h.set_nudge(Some(question));
            follow.reset(&h, &cfg(f.port));
            assert!(h.get().nudge.is_none());
        }
    }
}
