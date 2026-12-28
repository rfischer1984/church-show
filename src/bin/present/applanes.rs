//! Carries lanes and alerts out on the screens (the rules are in lanes.rs and alerts.rs).

use super::*;
use lanes::Action;
use std::fmt::Write as _;

impl App {
    /// Works out what each screen's lane should be for the section that runs, and changes the
    /// screens that differ, only when Main moved or something changed. Lanes play whether or not the show is
    /// presenting: the preview shows what each screen has, and Present puts the same on the screens.
    pub(crate) fn lanes_update(&mut self) {
        let presenting = self.output.is_some();
        let last = self.lane_sig.take();
        let unchanged = last.as_ref().is_some_and(|s| s.0 == self.src && s.1 == self.deck_gen && s.2 == self.index && s.3 == presenting);
        if unchanged && !self.lane_recheck {
            self.lane_sig = last;
            return;
        }
        // Main went to another slide (or presenting started), not just a new version of the same deck.
        let main_moved = !last.as_ref().is_some_and(|s| s.0 == self.src && s.2 == self.index && s.3 == presenting);
        self.lane_sig = Some((self.src.clone(), self.deck_gen, self.index, presenting));
        self.lane_recheck = false;
        self.loop_update(last.as_ref().is_some_and(|s| s.0 == self.src && s.1 != self.deck_gen));
        let live = self.src.strip_prefix("op:").map(str::to_string);
        // Opening another service or a playlist ends the lanes; showing a library presentation, Scripture
        // or media (anything outside the service) leaves them alone.
        if live.is_some() && self.lanes.service != live {
            self.end_lanes();
        }
        // The running section follows Main when Main moves to a slide of the service.
        if main_moved && let Some(at) = live.and_then(|id| self.main_section(id)) {
            self.lane_section = Some(at);
        }
        let Some((id, key)) = self.lane_section.clone() else { return };
        let (list, scope) = match oplist::running_service(&id) {
            Ok(Some(list)) => list,
            Ok(None) => {
                self.end_lanes();
                return;
            }
            Err(e) => {
                eprintln!("warning: can't check the running service: {e}");
                return;
            }
        };
        let sections = list.sections();
        let Some(at) = sections.iter().position(|s| s.key() == key) else {
            self.end_lanes();
            return;
        };
        self.lanes.service = Some(id);
        self.vmix_follow(&list, &sections[at]);
        // This computer's screens that are showing (the main screen too, when it is in a lane), with their lanes.
        let here: Vec<oplist::Screen> = self.settings.lock().unwrap().screens_here().into_iter().filter(|s| self.channels.iter().any(|c| c.id == s.id)).collect();
        self.lane_plans = lanes::plan(&sections, at, &here);
        if scope == team_live::LibraryScope::Personal {
            for plan in self.lane_plans.values_mut() {
                if let Some(lane) = list.lane(&plan.section_key, &plan.lane_key) {
                    let versions = team_live::personal_lane_versions(&list, &plan.section_key, &lane);
                    let _ = write!(plan.fingerprint, "|{versions:?}");
                }
            }
        }
        let actions = self.lanes.reconcile(&self.lane_plans.clone());
        self.carry_out(actions, &list);
    }

    /// The lane in force on screen `id` in the running section, for the lane tabs: where it comes from ("service#section")
    /// and whether it plays or was stopped. Null when the screen has none.
    pub(crate) fn lane_now(&self, id: &str) -> serde_json::Value {
        match (self.lane_plans.get(id), &self.lanes.service) {
            (Some(p), Some(service)) => serde_json::json!({ "from": format!("{service}#{}", p.section_key), "playing": self.lanes.has(id) }),
            _ => serde_json::Value::Null,
        }
    }

    /// The service section Main's slide is in: (service id, section key).
    fn main_section(&self, id: String) -> Option<(String, String)> {
        let list = oplist::find_playback(&id).filter(oplist::List::is_service)?;
        let entries = oplist::entries_for_slides(&list.items, self.raw_slides.iter().map(|s| (s.source.as_str(), s.item)));
        let key = entries.get(self.index)?.as_ref()?.0.clone();
        Some((id, key))
    }

    /// Presenting started with service `id` open: unless Main's deck is a service or playlist
    /// (which decides), the service's lanes start with its first section.
    pub(crate) fn service_live(&mut self, id: String) {
        if self.src.starts_with("op:") || self.lane_section.as_ref().is_some_and(|(l, _)| *l == id) {
            return;
        }
        let Some(first) = oplist::find_playback(&id).filter(oplist::List::is_service).and_then(|l| l.sections().first().map(oplist::Section::key)) else { return };
        self.lane_section = Some((id, first));
        self.lane_recheck = true;
    }

    /// The operator starts a section's lanes by hand (a section with nothing of its own on Main).
    pub(crate) fn lane_section_pick(&mut self, list: String, key: String) {
        let other = self.src.strip_prefix("op:").is_some_and(|s| s != list);
        if other {
            return;
        }
        self.lane_section = Some((list, key));
        self.lane_recheck = true;
    }

    /// The operator clicked a tile of a lane: the lane plays on its screens (in the preview when not presenting) from that
    /// slide of the item. A section that isn't running becomes the running one first.
    pub(crate) fn lane_play(&mut self, list: String, key: String, lane: String, item: usize, slide: usize) {
        if self.lane_section.as_ref().is_none_or(|(l, k)| *l != list || *k != key) {
            self.lane_section_pick(list.clone(), key.clone());
        }
        // Another service is presenting: its lanes aren't this one's.
        if self.lane_section.as_ref().is_none_or(|(l, k)| *l != list || *k != key) {
            return;
        }
        let Some(origin) = oplist::find_playback(&list).and_then(|l| l.sections().iter().position(|s| s.key() == key)) else { return };
        // Screens where this lane wasn't playing yet: it opens on its first tile, which mustn't leave its
        // picture or video behind the tile clicked.
        let fresh: Vec<String> = self.channels.iter()
            .filter(|c| self.lane_plans.get(&c.id).is_some_and(|p| p.lane_key == lane) && self.lanes.running(&c.id).is_none())
            .map(|c| c.id.clone())
            .collect();
        self.lanes.start(&lane, origin, &self.lane_plans);
        self.lane_recheck = true;
        self.lanes_update();
        // The tile's slide (slides carry the place of the lane item they come from); the item's first if it has fewer now.
        let first = self.channels.iter().find(|c| self.lane_plans.get(&c.id).is_some_and(|p| p.lane_key == lane)).and_then(|c| {
            let mut own = c.slides.iter().enumerate().filter(|(_, s)| s.service_item.as_ref().is_some_and(|it| it.position == item)).map(|(i, _)| i);
            let first = own.next()?;
            Some(slide.checked_sub(1).and_then(|n| own.nth(n)).unwrap_or(first))
        });
        if let Some(slide) = first {
            for (screen, at) in self.lanes.jump(&lane, slide, Instant::now()) {
                // The same tile again brings back its slide after a Clear slide (or its media after Clear media).
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == screen) && (c.index != at || !c.slide_up() || fresh.contains(&screen)) {
                    if fresh.contains(&screen) {
                        c.clear_cue_media();
                    }
                    c.advance(at, &mut self.renderer);
                }
            }
        }
        self.extras_changed();
    }

    /// Clear slide or Clear media on a lane's tab: the words (or the picture or video) come off that lane's screens
    /// and the lane keeps going; pressed again, they come back. Main and other lanes don't change.
    pub(crate) fn lane_clear(&mut self, lane: &str, media: bool) {
        let ids: Vec<String> = self.lane_plans.iter().filter(|(id, p)| p.lane_key == lane && self.lanes.has(id)).map(|(id, _)| id.clone()).collect();
        let mine = |c: &&mut channel::Channel| ids.contains(&c.id);
        if media {
            let hide = self.channels.iter_mut().filter(mine).any(|c| c.media_showing());
            for c in self.channels.iter_mut().filter(mine) {
                if hide {
                    c.cmd(Cmd::HideMedia, &mut self.renderer);
                } else if c.media_hidden() {
                    c.cmd(Cmd::ClearMedia, &mut self.renderer);
                }
            }
        } else {
            let up = self.channels.iter_mut().filter(mine).any(|c| c.slide_up());
            for c in self.channels.iter_mut().filter(mine) {
                c.set_slide_cleared(up);
            }
        }
        if ids.iter().any(|id| id == MAIN_SCREEN) {
            self.redraw_main();
        }
        self.extras_changed();
    }

    /// Show Main or Clear on a lane's tab: the lane stops on all its screens (and stays stopped for its section).
    pub(crate) fn lane_stop(&mut self, lane: &str, clear: bool) {
        for id in self.lanes.stop(lane, &self.lane_plans) {
            if clear {
                let main = self.main_state_for(&id);
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
                    c.hold_clear(&mut self.renderer, main);
                }
                if id == MAIN_SCREEN {
                    self.redraw_main();
                }
            } else {
                self.release(&id);
            }
        }
        self.extras_changed();
    }

    /// Every lane ends and its screen shows Main again (nothing is remembered).
    fn end_lanes(&mut self) {
        let ended = self.lanes.reset();
        self.lane_plans.clear();
        self.lane_section = None;
        self.vmix_reset();
        if !ended.is_empty() {
            for id in ended {
                self.release(&id);
            }
            self.extras_changed();
        }
    }

    /// A screen was made again (Settings changed its look or mode) or added: the lane in force
    /// there is put on it afresh.
    pub(crate) fn screen_remade(&mut self, id: &str) {
        self.lanes.forget(id);
        self.lane_recheck = true;
    }

    /// What Main is doing, as screen `id` gets it (see `Channel::hold_clear`).
    pub(crate) fn main_state_for(&self, id: &str) -> channel::MainState {
        (self.deck_gen, self.follower_shown(id), self.index, self.slide_cleared, self.black)
    }

    fn carry_out(&mut self, actions: Vec<Action>, list: &oplist::List) {
        let strip = self.settings.lock().unwrap().ignore_backgrounds;
        let black = self.black;
        for a in actions {
            match a {
                Action::Start { screen, plan } => {
                    // The lane as stored, by its lane id.
                    let src = format!("lane:{}#{}@{}", list.id, plan.section_key, plan.lane_key);
                    let Some(c) = self.channels.iter_mut().find(|c| c.id == screen) else { continue };
                    let opened = list.lane(&plan.section_key, &plan.lane_key).ok_or_else(|| anyhow::anyhow!("that lane isn't there any more")).and_then(|lane| {
                        let old = (c.src == src).then_some(c.index);
                        let keep = if old.is_some() { c.refresh_service_lane(strip, &mut self.renderer)? } else { None };
                        if keep.is_none() {
                            if old.is_some() {
                                c.clear_cue_media();
                            }
                            c.open(&src, old.unwrap_or(0), &mut self.renderer, strip)?;
                        }
                        Ok((lane, keep.or(old.map(|_| c.index))))
                    });
                    match opened {
                        Ok((lane, keep)) => {
                            c.countdown_to = list.start();
                            // The lane's Countdown switch: the countdown in its corner, as on Main.
                            c.chip = lane.countdown.then_some(lane.countdown_at);
                            // Black (B) is on: the lane comes up under it.
                            c.black = black;
                            let video_secs = |s: &deck::Slide| {
                                let m = s.media.as_ref().filter(|m| m.kind == MediaKind::Video)?;
                                churchshow::video::duration(m.path.as_deref()?).map(|d| d.ceil() as u32)
                            };
                            let lyrics = c.slides.iter().any(deck::is_lyrics_qr);
                            let secs = lanes::slide_secs(&lane, &c.slides, &c.items, video_secs);
                            let first = self.lanes.begin(&screen, &lane, secs, Instant::now(), keep);
                            // A shuffled lane may open on another slide than the first.
                            if first != c.index {
                                c.advance(first, &mut self.renderer);
                            }
                            // A lyrics QR code in the lane: phones need the server.
                            if lyrics {
                                self.start_remote(false);
                            }
                        }
                        Err(e) => {
                            // Its items didn't load: the screen shows Main instead of freezing.
                            eprintln!("warning: {screen}'s lane: {e}");
                            self.lanes.fail(&screen);
                            self.release(&screen);
                        }
                    }
                }
                Action::Blank { screen } => {
                    if let Some(c) = self.channels.iter_mut().find(|c| c.id == screen) {
                        c.blank();
                    }
                }
                Action::ShowMain { screen } => self.release(&screen),
            }
        }
        self.extras_changed();
    }

    /// A screen stops following its lane and shows Main again.
    fn release(&mut self, id: &str) {
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
            c.show_main();
            c.discard_lane();
        }
        // The screens are brought up to date with Main on the next pass.
        self.last_synced.0 = u64::MAX;
        self.extras_dirty.set(true);
        if id == MAIN_SCREEN {
            // The main window draws Main again.
            self.redraw_main();
        }
    }

    /// Moves lanes with more than one slide on when their time is up.
    pub(crate) fn lanes_tick(&mut self) {
        let due = self.lanes.tick(Instant::now());
        if due.is_empty() {
            return;
        }
        for (screen, slide) in due {
            if let Some(c) = self.channels.iter_mut().find(|c| c.id == screen) {
                c.advance(slide, &mut self.renderer);
            }
        }
        self.extras_changed();
    }

    /// A screen goes back to showing Main (its lane ends for good, until a section gives it another).
    pub(crate) fn screen_main(&mut self, id: &str) {
        self.lanes.end_screen(id, &self.lane_plans);
        self.release(id);
        self.extras_changed();
    }

    /// Clearing the slide clears every screen's: screens playing a lane stop it and clear too.
    /// Clear slide reaching the lane screens: their slides come off (or back), and their pictures and videos
    /// keep playing, the same as on Main. The lanes keep going.
    pub(crate) fn lane_slides_cleared(&mut self, on: bool) {
        let mut changed = false;
        for i in 0..self.channels.len() {
            if self.lanes.has(&self.channels[i].id) {
                changed |= self.channels[i].set_slide_cleared(on);
            }
        }
        if changed {
            self.extras_changed();
        }
    }

    /// Some lane screen shows a slide now.
    pub(crate) fn lane_slide_up(&self) -> bool {
        self.channels.iter().any(|c| self.lanes.has(&c.id) && c.slide_up())
    }

    /// A screen is cleared (and its lane ends), and the others don't change. A main screen in no lane is Main itself:
    /// its slide is cleared.
    pub(crate) fn screen_clear(&mut self, id: &str) {
        if id == MAIN_SCREEN && !self.channels.iter().any(|c| c.id == MAIN_SCREEN) {
            // Video trivia counts as media: Clear on the main screen takes it down too.
            return self.cmd(if self.trivia_up() { Cmd::ClearMedia } else { Cmd::ClearSlide });
        }
        crate::timing("change");
        self.lanes.end_screen(id, &self.lane_plans);
        let main = self.main_state_for(id);
        if let Some(c) = self.channels.iter_mut().find(|c| c.id == id) {
            c.hold_clear(&mut self.renderer, main);
        }
        if id == MAIN_SCREEN {
            self.redraw_main();
        }
        self.extras_changed();
    }

    /// Puts an alert up on the screens it names (that exist).
    pub(crate) fn show_alert(&mut self, text: String, screens: Vec<String>, seconds: u32) {
        let known = self.settings.lock().unwrap().alert_screens();
        let screens = alerts::targets(&screens, &known);
        if text.trim().is_empty() || screens.is_empty() {
            return;
        }
        self.alert = Some(alerts::Live { text, screens, until: alerts::deadline(seconds) });
        self.apply_alert();
    }

    pub(crate) fn clear_alert(&mut self) {
        self.alert = None;
        self.apply_alert();
    }

    /// Each screen gets the alert if it is one of its screens, and loses it otherwise.
    fn apply_alert(&mut self) {
        let a = self.alert.clone();
        let on = |id: &str| a.as_ref().filter(|a| a.screens.iter().any(|s| s == id)).map(|a| a.text.clone());
        for c in &mut self.channels {
            c.set_alert(on(&c.id));
        }
        let main = on(MAIN_SCREEN);
        if main != self.main_alert {
            self.main_alert = main;
            self.composed = None;
        }
        self.redraw_all();
    }

    /// Alerts and stage messages with a time take themselves down.
    pub(crate) fn alerts_tick(&mut self) {
        let now = Instant::now();
        if self.alert.as_ref().is_some_and(|a| a.until.is_some_and(|u| now >= u)) {
            self.clear_alert();
        }
        if self.stage_msg.as_ref().is_some_and(|m| m.until.is_some_and(|u| now >= u)) {
            self.stage_msg = None;
            self.redraw_all();
        }
    }
}
