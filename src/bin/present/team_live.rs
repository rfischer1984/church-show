//! A synced service save updates the rest of a service while keeping the item on screen.
//! These overlays are playback-only. The edit and sync paths use the new service.

use crate::deck::{PersonalDocument, PresentationRevision, Slide};
use crate::oplist::{Entry, Lane, List, entries_for_slides};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryScope {
    Team,
    Personal,
}

impl LibraryScope {
    pub(crate) fn item_id(self, entry: &Entry) -> Option<&str> {
        match self {
            Self::Team => entry.team_item_id(),
            Self::Personal => entry
                .extra
                .get("planner_item_id")
                .and_then(serde_json::Value::as_str)
                .or_else(|| entry.team_item_id()),
        }
    }

    fn changed(self) -> crate::Ev {
        match self {
            Self::Team => crate::Ev::TeamChanged,
            Self::Personal => crate::Ev::PersonalLibraryChanged,
        }
    }
}

#[derive(Clone, Debug)]
struct Pin {
    scope: LibraryScope,
    service: String,
    section: String,
    heading: Option<Entry>,
    lane: Option<Lane>,
    item: Entry,
    position: usize,
    document: Option<Arc<PersonalDocument>>,
}

impl Pin {
    fn matches(&self, entry: &Entry) -> bool {
        if let Some(id) = self.scope.item_id(&self.item) {
            return self.scope.item_id(entry) == Some(id);
        }
        entry.src == self.item.src && entry.name == self.item.name
    }

    fn same_item(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.service == other.service
            && self.lane.as_ref().map(|lane| &lane.lane)
                == other.lane.as_ref().map(|lane| &lane.lane)
            && self.matches(&other.item)
            && (self.scope.item_id(&self.item).is_some()
                || (self.section == other.section && self.position == other.position))
    }
}

type Marker = (String, usize, String, Option<LibraryScope>, Option<String>);

#[derive(Default)]
struct Playback {
    markers: Vec<Marker>,
    pins: Vec<Pin>,
    /// The operator changed what is up: nothing holds it until the screens have the new version.
    own_change: bool,
}

static PLAYBACK: Mutex<Playback> = Mutex::new(Playback {
    markers: Vec::new(),
    pins: Vec::new(),
    own_change: false,
});

/// Today's projections keep what the presenter already showed until Apply or the next item.
pub(crate) fn project(list: &mut List, scope: LibraryScope) {
    let pins = active_pins();
    for pin in &pins {
        if pin.scope == scope && pin.service == list.id {
            hold(list, pin);
        }
    }
}

fn active_pins() -> Vec<Pin> {
    PLAYBACK
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .pins
        .clone()
}

pub(crate) fn held_document(
    list: &List,
    lane: Option<(&str, &str)>,
    position: usize,
    entry: &Entry,
) -> Option<Arc<PersonalDocument>> {
    let playback = PLAYBACK.lock().unwrap_or_else(|err| err.into_inner());
    playback.pins.iter().find_map(|pin| {
        let on_lane = pin
            .lane
            .as_ref()
            .map(|lane| (pin.section.as_str(), lane.lane.as_str()));
        if pin.scope != LibraryScope::Personal
            || pin.service != list.id
            || on_lane != lane
            || !pin.matches(entry)
        {
            return None;
        }
        if pin.scope.item_id(&pin.item).is_none() {
            let found = if let Some((section, screen)) = lane {
                matching_position(&list.lane(section, screen)?.items, pin)?
            } else {
                let section = list.section(&pin.section)?;
                section.items.start + matching_position(&list.items[section.items.clone()], pin)?
            };
            if position != found {
                return None;
            }
        }
        pin.document.clone()
    })
}

fn hold(list: &mut List, pin: &Pin) {
    if !entry_differs(list, pin) {
        return;
    }
    let wanted_lane = pin.lane.as_ref().map(|lane| lane.lane.as_str());
    for section in list.sections() {
        let key = section.key();
        for lane in section.lanes.iter().filter(|lane| {
            (key != pin.section || Some(lane.lane.as_str()) != wanted_lane)
                && pin.scope.item_id(&pin.item).is_some()
                && lane.items.iter().any(|item| pin.matches(item))
        }) {
            let _ = list.edit_lane(&key, &lane.lane, |lane| {
                lane.items.retain(|item| !pin.matches(item));
                Ok(())
            });
        }
    }
    let at = if pin.scope.item_id(&pin.item).is_some() {
        list.items.iter().position(|item| pin.matches(item))
    } else if wanted_lane.is_none() {
        list.section(&pin.section).and_then(|section| {
            matching_position(&list.items[section.items.clone()], pin)
                .map(|at| section.items.start + at)
        })
    } else {
        None
    };
    if let Some(at) = at {
        if wanted_lane.is_none()
            && list
                .section(&pin.section)
                .is_some_and(|section| section.items.contains(&at))
        {
            list.items[at] = pin.item.clone();
            return;
        }
        list.items.remove(at);
    }
    keep_section(list, pin);
    if let Some(old_lane) = &pin.lane {
        let _ = list.edit_lane(&pin.section, &old_lane.lane, |lane| {
            if lane.mode != crate::oplist::LaneMode::Items {
                *lane = old_lane.clone();
                lane.items.clear();
            }
            restore_entry(&mut lane.items, pin, pin.position);
            Ok(())
        });
    } else {
        let at = list.section(&pin.section).map_or_else(
            || {
                if pin.section == "-" {
                    0
                } else {
                    list.items.len()
                }
            },
            |section| (section.items.start + pin.position).min(section.items.end),
        );
        list.items.insert(at, pin.item.clone());
    }
}

fn keep_section(list: &mut List, pin: &Pin) {
    if list.section(&pin.section).is_none()
        && let Some(old) = &pin.heading
    {
        let mut heading = old.clone();
        heading.extra.remove("lanes");
        list.items.push(heading);
    }
}

fn matching_position(items: &[Entry], pin: &Pin) -> Option<usize> {
    if pin.scope.item_id(&pin.item).is_some() {
        return items.iter().position(|item| pin.matches(item));
    }
    if items
        .get(pin.position)
        .is_some_and(|item| pin.matches(item))
    {
        return Some(pin.position);
    }
    let mut matches = items
        .iter()
        .enumerate()
        .filter(|(_, item)| pin.matches(item));
    let (at, _) = matches.next()?;
    matches.next().is_none().then_some(at)
}

fn restore_entry(items: &mut Vec<Entry>, pin: &Pin, position: usize) {
    if let Some(at) = matching_position(items, pin) {
        items[at] = pin.item.clone();
    } else {
        items.insert(position.min(items.len()), pin.item.clone());
    }
}

fn entry_differs(list: &List, pin: &Pin) -> bool {
    if let Some(old_lane) = &pin.lane {
        return list
            .lane(&pin.section, &old_lane.lane)
            .is_none_or(|lane| {
                lane.mode != crate::oplist::LaneMode::Items
                    || matching_position(&lane.items, pin)
                        .is_none_or(|at| lane.items[at] != pin.item)
            });
    }
    list.section(&pin.section).is_none_or(|section| {
        let items = &list.items[section.items];
        matching_position(items, pin).is_none_or(|at| items[at] != pin.item)
    })
}

fn differs(list: &List, pin: &Pin) -> bool {
    entry_differs(list, pin)
        || pin.document.as_ref().is_some_and(|held| {
            pin.item
                .src
                .strip_prefix("file:")
                .and_then(|path| PresentationRevision::at(Path::new(path)))
                != Some(held.revision)
        })
}

#[derive(Default)]
struct Libraries {
    team: Vec<List>,
    personal: Option<Vec<List>>,
}

impl Libraries {
    fn for_pins(pins: &[Pin]) -> Self {
        let team = if pins.iter().any(|pin| pin.scope == LibraryScope::Team) {
            crate::teams::lists()
        } else {
            Vec::new()
        };
        let personal = if pins.iter().any(|pin| pin.scope == LibraryScope::Personal) {
            crate::oplist::read_personal_checked().ok()
        } else {
            None
        };
        Self { team, personal }
    }

    fn changed(&self, pin: &Pin) -> bool {
        match pin.scope {
            LibraryScope::Team => self
                .team
                .iter()
                .find(|list| list.id == pin.service)
                .is_some_and(|list| differs(list, pin)),
            LibraryScope::Personal => self.personal.as_ref().is_some_and(|lists| {
                lists
                    .iter()
                    .find(|list| list.id == pin.service)
                    .is_none_or(|list| differs(list, pin))
            }),
        }
    }
}

pub(crate) fn pending_change() -> Option<String> {
    let pins = active_pins();
    let lists = Libraries::for_pins(&pins);
    pins.into_iter()
        .find(|pin| lists.changed(pin))
        .map(|pin| pin.service)
}

/// Only the screens whose active item is held for Apply are affected.
pub(crate) fn pending_screens(service: &str) -> Vec<String> {
    let pins = active_pins();
    let lists = Libraries::for_pins(&pins);
    pins.iter().filter(|pin| pin.service == service && lists.changed(pin))
        .map(|pin| pin.lane.as_ref().map_or_else(|| "main".to_string(), |lane| lane.lane.clone()))
        .collect()
}

/// The operator changed `service` on this computer: what they changed on a screen goes out at once,
/// without waiting for Apply (only changes from elsewhere wait).
pub(crate) fn release_own_change(service: &str) {
    let pins = active_pins();
    if !pins.iter().any(|pin| pin.service == service) {
        return;
    }
    let lists = Libraries::for_pins(&pins);
    let mut playback = PLAYBACK.lock().unwrap_or_else(|err| err.into_inner());
    if release_service(&mut playback.pins, &lists, service) {
        // The markers stay until the screens are refreshed: without them the old version would be held again first.
        playback.own_change = true;
    }
}

/// Drops the pins of `service` whose item changed; true if any went.
fn release_service(pins: &mut Vec<Pin>, lists: &Libraries, service: &str) -> bool {
    let before = pins.len();
    pins.retain(|pin| pin.service != service || !lists.changed(pin));
    pins.len() != before
}

fn take_changed_pins() -> Vec<Pin> {
    release_changed_pins(&Libraries::for_pins(&active_pins()))
}

fn release_changed_pins(lists: &Libraries) -> Vec<Pin> {
    let mut playback = PLAYBACK.lock().unwrap_or_else(|err| err.into_inner());
    let mut changed = Vec::new();
    playback.pins.retain(|pin| {
        if lists.changed(pin) {
            changed.push(pin.clone());
            false
        } else {
            true
        }
    });
    if !changed.is_empty() {
        playback.markers.clear();
    }
    changed
}

/// The effective lane includes the versions of its personal presentation files. A
/// held item keeps its old version until Apply or the lane advances to another item.
pub(crate) fn personal_lane_versions(
    list: &List,
    section: &str,
    lane: &Lane,
) -> Vec<Option<PresentationRevision>> {
    lane.items
        .iter()
        .enumerate()
        .map(|(position, entry)| {
            let path = Path::new(entry.src.strip_prefix("file:")?);
            if !churchshow::doc::is_native_path(path) || !crate::teams::can_read_file(path) {
                return None;
            }
            held_document(list, Some((section, &lane.lane)), position, entry)
                .map(|held| held.revision)
                .or_else(|| PresentationRevision::at(path))
        })
        .collect()
}

fn from_source(src: &str, shown: usize, slides: &[Slide]) -> Option<Pin> {
    let lane_key = if let Some(src) = src.strip_prefix("lane:") {
        Some(src.split_once('#')?.1.split_once('@')?)
    } else {
        src.strip_prefix("op:")?;
        None
    };
    let slide = slides.get(shown)?;
    let selected = slide.service_item.as_ref()?;
    let list = &selected.list;
    let scope = selected.scope;
    if scope == LibraryScope::Team && slide.team_item_id.is_none() {
        return None;
    }
    let position = selected.position;
    if let Some((section, screen)) = lane_key {
        let heading = list
            .section(section)?
            .at
            .and_then(|at| list.items.get(at).cloned());
        let lane = list.lane(section, screen)?;
        Some(Pin {
            scope,
            document: selected.document.clone(),
            service: list.id.clone(),
            section: section.into(),
            heading,
            item: lane.items.get(position)?.clone(),
            lane: Some(lane),
            position,
        })
    } else {
        let section = list
            .sections()
            .into_iter()
            .find(|section| section.items.contains(&position))?;
        let heading = section.at.and_then(|at| list.items.get(at).cloned());
        Some(Pin {
            scope,
            document: selected.document.clone(),
            service: list.id.clone(),
            section: section.key(),
            heading,
            item: list.items.get(position)?.clone(),
            lane: None,
            position: position - section.items.start,
        })
    }
}

fn revoked_source(src: &str, slides: &[Slide]) -> bool {
    if let Some(path) = crate::deck::source_path(src) {
        return !crate::teams::can_read_file(&path);
    }
    slides
        .iter()
        .filter_map(|slide| slide.service_item.as_ref())
        .any(|item| {
            item.scope == LibraryScope::Team && crate::teams::team_of(&item.list.id).is_none()
        })
}

impl crate::App {
    /// Snapshot the current item only when the operator or an automatic lane changes slides.
    pub(crate) fn track_service_playback(&self) {
        let mut shown = Vec::new();
        if self.output.is_some() {
            let main_shown = self.shown.filter(|_| !self.slide_cleared);
            if let Some(index) = main_shown {
                shown.push((self.src.as_str(), index, self.raw_slides.as_slice()));
            }
            if main_shown != Some(self.index)
                && self.media.is_some()
                && self
                    .raw_slides
                    .get(self.index)
                    .is_some_and(|slide| slide.media.is_some())
            {
                shown.push((self.src.as_str(), self.index, self.raw_slides.as_slice()));
            }
            for channel in self.channels.iter().filter(|c| c.src.starts_with("lane:")) {
                let channel_shown = channel.shown.filter(|_| !channel.cleared);
                if let Some(index) = channel_shown {
                    shown.push((channel.src.as_str(), index, channel.slides.as_slice()));
                }
                if channel_shown != Some(channel.index) && channel.playing_media_cue() {
                    shown.push((
                        channel.src.as_str(),
                        channel.index,
                        channel.slides.as_slice(),
                    ));
                }
            }
        }
        let markers: Vec<Marker> = shown
            .iter()
            .filter_map(|(src, index, slides)| {
                let slide = slides.get(*index)?;
                Some((
                    (*src).to_string(),
                    *index,
                    slide.uuid.clone(),
                    slide.service_item.as_ref().map(|item| item.scope),
                    slide.team_item_id.clone(),
                ))
            })
            .collect();
        if PLAYBACK
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .markers
            == markers
        {
            return;
        }
        let old_pins = active_pins();
        let lists = Libraries::for_pins(&old_pins);
        let pins: Vec<_> = shown
            .into_iter()
            .filter_map(|(src, index, slides)| from_source(src, index, slides))
            .collect();
        let released = [LibraryScope::Team, LibraryScope::Personal]
            .into_iter()
            .filter(|scope| {
                old_pins.iter().any(|old| {
                    old.scope == *scope
                        && !pins.iter().any(|new| old.same_item(new))
                        && lists.changed(old)
                })
            })
            .collect::<Vec<_>>();
        {
            let mut playback = PLAYBACK.lock().unwrap_or_else(|err| err.into_inner());
            playback.markers = markers;
            playback.pins = pins;
        }
        for scope in released {
            let _ = self.proxy.send_event(scope.changed());
        }
    }

    fn clear_revoked_team_output(&mut self) {
        #[cfg(any(target_os = "macos", windows))]
        if self
            .audio_path
            .as_deref()
            .is_some_and(|path| !crate::teams::can_read_file(path))
        {
            self.stop_audio();
        }
        let main_revoked = revoked_source(&self.src, &self.raw_slides);
        let media_revoked = |layer: &crate::MediaLayer| {
            layer
                .r
                .path
                .as_deref()
                .is_some_and(|p| !crate::teams::can_read_file(p))
        };
        let revoked_media = self.media.as_ref().is_some_and(media_revoked)
            || self.media_hidden.as_ref().is_some_and(media_revoked);
        let mut revoked_channels = Vec::new();
        for channel in &mut self.channels {
            if revoked_source(&channel.src, &channel.slides) {
                self.lanes.forget(&channel.id);
                channel.discard_content();
                channel.show_main();
                revoked_channels.push(channel.id.clone());
            }
        }
        if !main_revoked && !revoked_media && revoked_channels.is_empty() {
            return;
        }
        {
            let mut playback = PLAYBACK.lock().unwrap_or_else(|err| err.into_inner());
            playback.pins.retain(|pin| {
                pin.scope != LibraryScope::Team || crate::teams::team_of(&pin.service).is_some()
            });
            playback.markers.clear();
        }
        if main_revoked {
            self.src.clear();
            self.title.clear();
            self.main_src = (String::new(), 0);
            self.raw_slides.clear();
            self.slides.clear();
            self.items.clear();
            self.index = 0;
            self.shown = None;
            self.slide_cleared = true;
            self.slide_layer = None;
            self.slide_prev = None;
            self.slide_fade = None;
            self.trivia = None;
            #[cfg(any(target_os = "macos", windows))]
            {
                self.trivia_sound = None;
            }
            self.deck_gen += 1;
            self.update_remote_slides();
            self.compute_routes();
        }
        if main_revoked || revoked_media {
            self.media = None;
            self.media_hidden = None;
            self.media_prev = None;
            self.media_fade = None;
        }
        self.composed = None;
        self.main_hold = None;
        self.last_main_frame = None;
        self.last_stage_frame = None;
        self.last_synced.0 = u64::MAX;
        if let Some(ui) = &self.ui {
            let blank = churchshow::render::Image::filled(640, 360, 0xff00_0000);
            if main_revoked || revoked_media {
                ui.set_preview(&blank);
            }
            // Not Main's: its preview is the one just blanked. A picture put here for it would never be replaced.
            for id in revoked_channels.iter().filter(|id| *id != crate::MAIN_SCREEN) {
                ui.set_channel_preview(id, &blank);
            }
        }
        self.forget_main_lane_preview();
        self.redraw_all();
    }

    /// A scoped sync refreshes that library. Apply releases every changed active item.
    pub(crate) fn service_playback_changed(&mut self, changed: Option<LibraryScope>) {
        self.track_service_playback();
        if changed != Some(LibraryScope::Personal) {
            self.clear_revoked_team_output();
        }
        let pins = if changed.is_none() {
            take_changed_pins()
        } else {
            Vec::new()
        };
        if let Some(ui) = &self.ui {
            ui.invalidate_team_lists();
        }
        let current = self
            .raw_slides
            .iter()
            .find_map(|slide| slide.service_item.clone());
        if self.src.starts_with("op:")
            && let Some(current) = current
            && changed.is_none_or(|changed| changed == current.scope)
        {
            let id = &current.list.id;
            let pin = pins
                .iter()
                .find(|pin| pin.scope == current.scope && pin.service == *id && pin.lane.is_none());
            if let Ok((title, items, mut fresh)) =
                crate::deck::load(&self.src)
                && !fresh.is_empty()
                && fresh[0]
                    .service_item
                    .as_ref()
                    .is_some_and(|item| item.scope == current.scope && item.list.id == *id)
            {
                let settings = self.settings.lock().unwrap().clone();
                if settings.ignore_backgrounds {
                    crate::deck::strip_backgrounds(&mut fresh);
                }
                let next =
                    crate::follow_slide(&self.raw_slides, self.index, &fresh).or_else(|| {
                        let pin = pin?;
                        let list = crate::oplist::find_playback(id)?;
                        entries_for_slides(
                            &list.items,
                            fresh
                                .iter()
                                .map(|slide| (slide.source.as_str(), slide.item)),
                        )
                        .iter()
                        .position(|entry| {
                            entry.as_ref().is_some_and(|(_, _, item)| pin.matches(item))
                        })
                    });
                let next = next.map(|next| same_picture(&self.raw_slides, self.index, &fresh, next));
                // Undo took the live picture or video out of its group: it stays up until another slide is chosen.
                let undone = next.and_then(|next| self.undone_picture(&fresh, next));
                // The picture or video that is up is this item's.
                let live = self.raw_slides.get(self.index);
                let its_media = live
                    .and_then(|slide| slide.media.as_ref())
                    .and_then(|media| media.path.as_ref())
                    .is_some_and(|path| self.media.as_ref().is_some_and(|layer| layer.r.path.as_ref() == Some(path)));
                let media_gone = its_media && next.is_none_or(|index| fresh[index].media.is_none());
                // Edit made the picture a slide with words: that slide is what's shown now.
                let got_words = its_media
                    && live.is_some_and(|slide| slide.scene.is_none())
                    && next.is_some_and(|index| fresh[index].scene.as_ref().is_some_and(|scene| !scene.boxes.is_empty()));
                // Only what's around the live picture or video changed (its item became a group, or got another one).
                let goes_on = next.filter(|&index| its_media && live.is_some_and(|live| only_picture(live) && only_picture(&fresh[index]) && visual(live) == visual(&fresh[index])));
                // The live slide got another picture or video (a new background, or its item was replaced), or lost it.
                let changed_at = next.or_else(|| replaced_in_place(&self.raw_slides, self.index, &fresh));
                let new_picture = live.zip(changed_at).is_some_and(|(live, index)| {
                    let playing = self.media.as_ref().and_then(|layer| layer.r.path.as_deref());
                    picture_changed(live, &fresh[index], playing, self.visible_slide().is_some())
                });
                if let Some(place) = undone {
                    self.keep_undone_picture((title, items, fresh), place);
                } else if let Some(next) = goes_on {
                    // (Clear all before it was clicked doesn't count: it is up.)
                    let cleared = self.place_cleared();
                    self.slide_cleared = cleared;
                    self.swap_deck((title, items, fresh), next, (!cleared).then_some(next));
                } else if new_picture && pin.is_none() && !got_words {
                    let src = self.src.clone();
                    let cleared = self.slide_cleared;
                    let index = changed_at.unwrap_or(self.index);
                    let gone = visual(&fresh[index]).is_none();
                    // Read again in place: only the picture fades, the words stay where they are.
                    self.reloading = true;
                    self.open_src_with_black(&src, index, true);
                    self.reloading = false;
                    if gone {
                        self.begin_media_fade(self.default_transition);
                        self.media = None;
                        self.media_hidden = None;
                    }
                    if cleared {
                        self.slide_cleared = true;
                        self.shown = None;
                    }
                } else if pin.is_some() || got_words {
                    let src = self.src.clone();
                    let cleared = self.slide_cleared;
                    if media_gone {
                        self.media = None;
                        self.media_hidden = None;
                        self.media_prev = None;
                        self.media_fade = None;
                    }
                    self.open_src_with_black(&src, next.unwrap_or(self.index), true);
                    // (A picture item has no slide up, so its words weren't cleared.)
                    if cleared && !got_words {
                        self.slide_cleared = true;
                        self.shown = None;
                    }
                } else {
                    let next = next.unwrap_or_else(|| self.index.min(fresh.len() - 1));
                    let shown = self.shown.and_then(|shown| crate::follow_slide(&self.raw_slides, shown, &fresh));
                    self.swap_deck((title, items, fresh), next, shown);
                }
            } else if pin.is_some() || self.shown.is_none() {
                self.clear_gone();
                self.items.clear();
                self.raw_slides.clear();
                self.slides.clear();
                self.index = 0;
                self.shown = None;
                self.deck_gen += 1;
                self.update_remote_slides();
            }
        }
        {
            // The operator's change is up now: from here on it's held against changes from elsewhere.
            let mut playback = PLAYBACK.lock().unwrap_or_else(|err| err.into_inner());
            if std::mem::take(&mut playback.own_change) {
                playback.markers.clear();
            }
        }
        self.lane_recheck = true;
        self.extras_changed();
        self.publish();
    }
}

impl crate::App {
    /// The live deck's new version, with the show on slide `index` and `shown` on the slide layer. Only Next, the
    /// preview and the words that are up change: the picture or video goes on, and nothing fades.
    pub(crate) fn swap_deck(&mut self, (title, items, raw): crate::deck::Loaded, index: usize, shown: Option<usize>) {
        self.title = title;
        self.items = items;
        self.slides = raw.clone();
        self.raw_slides = raw;
        self.index = index;
        self.deck_gen += 1;
        self.load_item_choices();
        let look = self.settings.lock().unwrap().look_for(crate::MAIN_SCREEN);
        crate::deck::apply_look(&mut self.slides, &look);
        // A group that is one picture again has no slide of its own to draw.
        self.shown = shown.filter(|i| self.slides[*i].scene.is_some());
        // The slide that is up is drawn again: its words may have changed.
        self.slide_layer = None;
        self.composed = None;
        self.update_remote_slides();
        self.compute_routes();
        self.redraw_all();
    }

    /// Where the show goes on if the change being read is an Undo that took the live picture or video away
    /// (see `picture_taken_out`; `next` is where `follow_slide` would go).
    pub(crate) fn undone_picture(&self, fresh: &[crate::deck::Slide], next: usize) -> Option<Place> {
        let playing = self.media.as_ref().and_then(|layer| layer.r.path.as_deref());
        picture_taken_out(&self.raw_slides, self.index, fresh, next, playing).filter(|_| self.undoing)
    }

    /// What is on the screens stays, like a picture from the library, and the show goes on at `place`.
    pub(crate) fn keep_undone_picture(&mut self, deck: crate::deck::Loaded, place: Place) {
        self.swap_deck(deck, place.index, None);
        // Next shows the slide that took its place, not the one after it.
        self.slide_cleared = place.next_is_here;
    }
}

/// Where the show goes on after the live slide was taken out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    index: usize,
    /// The slide at `index` hasn't been shown: it came after the one taken out.
    next_is_here: bool,
}

/// The live slide `index` of `old`, a picture or video by itself that is `playing`, isn't in its item any more, and
/// `follow_slide` would put another one (`next`) in its place.
fn picture_taken_out(old: &[crate::deck::Slide], index: usize, fresh: &[crate::deck::Slide], next: usize, playing: Option<&Path>) -> Option<Place> {
    let live = old.get(index)?;
    let path = visual(live).filter(|path| playing == Some(*path))?;
    if live.uuid.is_empty() || !live.text.trim().is_empty() || visual(&fresh[next]) == Some(path) {
        return None;
    }
    let slides_of = |deck: &[crate::deck::Slide], item: usize| deck.iter().filter(|slide| slide.item == item).count();
    let left = slides_of(fresh, fresh[next].item);
    if left >= slides_of(old, live.item) || fresh.iter().any(|slide| slide.uuid == live.uuid) {
        return None;
    }
    let offset = index - old.iter().position(|slide| slide.item == live.item)?;
    Some(Place { index: next, next_is_here: offset < left })
}

/// The picture or video a slide puts up (not a sound).
pub(crate) fn visual(slide: &crate::deck::Slide) -> Option<&Path> {
    slide.media.as_ref().filter(|media| media.kind != churchshow::media::MediaKind::Audio)?.path.as_deref()
}

/// A picture or video with nothing over it.
fn only_picture(slide: &crate::deck::Slide) -> bool {
    visual(slide).is_some() && slide.scene.as_ref().is_none_or(|scene| scene.boxes.is_empty())
}

/// Where a live picture or video that was an item by itself is, now that its item is a group: `next`, unless
/// another one was dropped in front of it.
fn same_picture(old: &[crate::deck::Slide], index: usize, fresh: &[crate::deck::Slide], next: usize) -> usize {
    let Some(path) = old.get(index).filter(|live| live.scene.is_none()).and_then(visual) else { return next };
    if visual(&fresh[next]) == Some(path) {
        return next;
    }
    (0..fresh.len()).find(|&i| fresh[i].item == fresh[next].item && visual(&fresh[i]) == Some(path)).unwrap_or(next)
}

/// Whether what's behind the slide that is up has to change on the screens: `live` is the slide as it went
/// up, `fresh` the same slide now, `playing` the picture or video up, `words_up` whether its words are up.
/// A picture put up since (from the Library), or taken down with Clear, is left alone.
fn picture_changed(live: &crate::deck::Slide, fresh: &crate::deck::Slide, playing: Option<&Path>, words_up: bool) -> bool {
    let (was, now) = (visual(live), visual(fresh));
    was != now
        && match was {
            Some(was) => playing == Some(was),
            None => words_up,
        }
}

/// Where the live slide is now when its item was swapped for another one in the same place (nothing was
/// added, removed or moved: every other item is still where it was).
fn replaced_in_place(old: &[crate::deck::Slide], index: usize, fresh: &[crate::deck::Slide]) -> Option<usize> {
    let item = old.get(index)?.item;
    let sources = |deck: &[crate::deck::Slide]| -> Vec<(usize, String)> {
        let mut all: Vec<(usize, String)> = deck.iter().filter(|slide| slide.item != item).map(|slide| (slide.item, slide.source.clone())).collect();
        all.dedup();
        all
    };
    (sources(old) == sources(fresh)).then(|| fresh.iter().position(|slide| slide.item == item)).flatten()
}

/// Where the live slide is when its item has another source now, as a picture that became a group or a song that got
/// its own copy in the service (a personal service has no ids to find its items by): the same picture and words in
/// the item in that place, else the slide at the same place in it.
pub(crate) fn follow_replaced(old: &[crate::deck::Slide], index: usize, fresh: &[crate::deck::Slide]) -> Option<usize> {
    let first = replaced_in_place(old, index, fresh)?;
    let live = &old[index];
    let count = fresh[first..].iter().take_while(|slide| slide.item == fresh[first].item).count();
    let offset = index - old.iter().position(|slide| slide.item == live.item)?;
    let there = first + offset.min(count - 1);
    let same = |i: &usize| visual(&fresh[*i]) == visual(live) && fresh[*i].text == live.text;
    Some(std::iter::once(there).chain(first..first + count).find(same).unwrap_or(there))
}

#[cfg(test)]
mod tests {
    use super::*;
    use churchshow::doc::Doc;

    fn picture_slide(item: usize, source: &str, picture: Option<&str>) -> crate::deck::Slide {
        let media = picture.map(|path| churchshow::media::MediaRef {
            original: path.into(),
            path: Some(path.into()),
            kind: churchshow::media::MediaKind::Image,
            scale: churchshow::media::ScaleMode::Fit,
            end: churchshow::media::EndBehavior::Stop,
            poster_time: 0.0,
            transition: None,
        });
        crate::deck::Slide { group: String::new(), text: String::new(), notes: String::new(), uuid: String::new(), group_color: None, scene: Some(churchshow::scene::Scene::blank()), media, item, transition: None, effect: None, source: source.into(), team_item_id: None, service_item: None }
    }

    #[test]
    fn a_new_background_goes_behind_the_live_words_at_once() {
        let slide = |picture| picture_slide(0, "file:song", picture);
        let (none, blue, red) = (slide(None), slide(Some("/blue.png")), slide(Some("/red.png")));
        let up = |path: &'static str| Some(Path::new(path));
        assert!(picture_changed(&none, &blue, None, true), "a first background");
        assert!(picture_changed(&none, &blue, up("/last.png"), true), "over the last item's picture");
        assert!(picture_changed(&blue, &red, up("/blue.png"), true), "another background");
        assert!(picture_changed(&blue, &none, up("/blue.png"), true), "Undo takes it off");
        assert!(!picture_changed(&blue, &blue, up("/blue.png"), true), "a change elsewhere in the service");
        assert!(!picture_changed(&none, &none, up("/last.png"), true), "the last picture stays");
        assert!(!picture_changed(&none, &blue, None, false), "after Clear nothing comes up by itself");
        assert!(!picture_changed(&blue, &red, None, true), "the picture was cleared");
        assert!(!picture_changed(&blue, &red, up("/library.png"), true), "a Library picture was put up since");
    }

    #[test]
    fn a_live_picture_that_undo_takes_out_of_its_group_stays_up() {
        let slide = |item, id: &str, picture| crate::deck::Slide { uuid: id.into(), ..picture_slide(item, "file:group", Some(picture)) };
        let one = |picture| crate::deck::Slide { scene: None, ..picture_slide(1, "media:one", Some(picture)) };
        let words = picture_slide(0, "file:song", None);
        let up = |path: &'static str| Some(Path::new(path));
        let old = [words.clone(), slide(1, "a", "/a.png"), slide(1, "b", "/b.png")];
        // Undo makes the group its first picture again: Next goes on after it.
        let fresh = [words.clone(), one("/a.png")];
        assert_eq!(picture_taken_out(&old, 2, &fresh, 1, up("/b.png")), Some(Place { index: 1, next_is_here: false }));
        assert_eq!(picture_taken_out(&old, 1, &fresh, 1, up("/a.png")), None, "the first one is still there");
        assert_eq!(picture_taken_out(&old, 2, &fresh, 1, up("/library.png")), None, "a Library picture was put up since");
        assert_eq!(picture_taken_out(&old, 2, &fresh, 1, None), None, "cleared: nothing to keep");
        // The one that is up was dropped in front: Next shows the picture that takes its place.
        assert_eq!(picture_taken_out(&old, 1, &[words.clone(), one("/b.png")], 1, up("/a.png")), Some(Place { index: 1, next_is_here: true }));
        // Undo of a replaced picture puts the one before it back.
        let replaced = [words, slide(1, "a", "/a.png"), slide(1, "c", "/c.png")];
        assert_eq!(picture_taken_out(&old, 2, &replaced, 2, up("/b.png")), None);
    }

    #[test]
    fn a_live_video_goes_on_when_its_item_becomes_a_group() {
        let one = |path| crate::deck::Slide { scene: None, ..picture_slide(1, "media:one", Some(path)) };
        let slide = |path: &'static str| crate::deck::Slide { uuid: path.into(), scene: Some(churchshow::scene::Scene::blank()), ..picture_slide(1, "file:group", Some(path)) };
        let words = picture_slide(0, "file:song", None);
        let old = [words.clone(), one("/a.mp4")];
        let after = [words.clone(), slide("/a.mp4"), slide("/b.mp4")];
        let before = [words.clone(), slide("/b.mp4"), slide("/a.mp4")];
        assert_eq!(same_picture(&old, 1, &after, 1), 1);
        assert_eq!(same_picture(&old, 1, &before, 1), 2, "one was dropped in front of it");
        assert_eq!(same_picture(&old, 1, &[words.clone(), slide("/b.mp4")], 1), 1, "it was replaced");
        assert_eq!(same_picture(&before, 2, &[words, slide("/a.mp4"), slide("/c.mp4")], 2), 2, "in a group, the slide itself is followed");
        assert!(only_picture(&old[1]) && only_picture(&after[1]) && !only_picture(&old[0]));
    }

    #[test]
    fn a_picture_that_became_a_group_is_followed_and_back() {
        let slide = |source: &str, picture| picture_slide(1, source, Some(picture));
        let words = picture_slide(0, "file:song", None);
        let one = [words.clone(), slide("media:/a.png", "/a.png")];
        let after = [words.clone(), slide("file:group", "/a.png"), slide("file:group", "/b.png")];
        let before = [words.clone(), slide("file:group", "/b.png"), slide("file:group", "/a.png")];
        assert_eq!(follow_replaced(&one, 1, &after), Some(1));
        assert_eq!(follow_replaced(&one, 1, &before), Some(2), "one was dropped in front of it");
        assert_eq!(follow_replaced(&before, 2, &one), Some(1), "Undo");
        assert_eq!(follow_replaced(&after, 2, &one), Some(1), "the one that is up is gone: the slide in its place");
        assert_eq!(follow_replaced(&one, 1, &[words]), None, "removed");
    }

    #[test]
    fn a_replaced_item_is_found_in_its_place_but_a_removed_one_is_not() {
        let deck = |sources: &[&str]| sources.iter().enumerate().map(|(i, source)| picture_slide(i, source, None)).collect::<Vec<_>>();
        let old = deck(&["file:a", "media:/blue.png", "file:b"]);
        assert_eq!(replaced_in_place(&old, 1, &deck(&["file:a", "media:/red.png", "file:b"])), Some(1));
        assert_eq!(replaced_in_place(&old, 1, &deck(&["file:a", "file:b"])), None, "removed: the next item doesn't come up");
        assert_eq!(replaced_in_place(&old, 2, &deck(&["file:a", "media:/blue.png"])), None, "the last item removed");
        assert_eq!(replaced_in_place(&old, 1, &deck(&["file:a", "file:new", "media:/red.png", "file:b"])), None, "one was added too");
    }

    fn item(id: &str, path: &str) -> Entry {
        let mut entry = Entry::new(id, path);
        entry.extra.insert("team_item_id".into(), id.into());
        entry
    }

    #[test]
    fn item_identity_does_not_imply_team_revocation() {
        let list = List {
            id: "revocation-scope-fixture".into(),
            date: Some("2099-01-01".into()),
            items: vec![item("same-id", "countdown:")],
            ..Default::default()
        };
        let (_, _, personal) =
            crate::deck::load_service(list.clone(), LibraryScope::Personal, None).unwrap();
        let (_, _, team) = crate::deck::load_service(list, LibraryScope::Team, None).unwrap();
        assert_eq!(personal[0].team_item_id, team[0].team_item_id);
        assert!(!revoked_source("op:revocation-scope-fixture", &personal));
        assert!(revoked_source("op:revocation-scope-fixture", &team));
        assert!(!revoked_source(
            "lane:revocation-scope-fixture#section@lobby",
            &personal
        ));
        assert!(revoked_source(
            "lane:revocation-scope-fixture#section@lobby",
            &team
        ));
    }

    #[test]
    fn lane_recheck_detects_file_replacement_without_opening_the_document() {
        let root = std::env::temp_dir().join(format!(
            "planner-lane-revision-{}",
            churchshow::doc::new_id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("unreadable-deck.bcog");
        let next = root.join("replacement.bcog");
        std::fs::write(&path, b"invalid first deck").unwrap();
        let mut lane = Lane::new("screen:lobby");
        lane.items
            .push(item("photo", &format!("file:{}", path.display())));
        let list = List::default();

        let first = personal_lane_versions(&list, "-", &lane);
        assert!(first[0].is_some(), "a recheck does not parse the deck");
        assert_eq!(personal_lane_versions(&list, "-", &lane), first);
        #[cfg(unix)]
        {
            // Atomic replacement still counts if timestamps and length are equal.
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            std::fs::write(&next, b"invalid other deck").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&next)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(modified))
                .unwrap();
            assert_eq!(
                std::fs::metadata(&next).unwrap().len(),
                std::fs::metadata(&path).unwrap().len()
            );
        }
        #[cfg(not(unix))]
        std::fs::write(&next, b"invalid replacement deck").unwrap();
        std::fs::rename(&next, &path).unwrap();

        let replaced = personal_lane_versions(&list, "-", &lane);
        assert_ne!(replaced, first);
        std::fs::remove_file(path).unwrap();
        assert_eq!(personal_lane_versions(&list, "-", &lane), vec![None]);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn my_library_holds_overwritten_clip_on_main_and_lobby_until_release() {
        let personal_item = |id: &str, source: &str| {
            let mut entry = Entry::new(id, source);
            entry.extra.insert("planner_item_id".into(), id.into());
            entry
        };
        let fixture = churchshow::doc::new_id();
        let root = std::env::temp_dir().join(format!("planner-live-{fixture}"));
        struct Fixture {
            id: String,
            root: std::path::PathBuf,
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                PLAYBACK
                    .lock()
                    .unwrap()
                    .pins
                    .retain(|pin| pin.service != self.id);
                let _ = std::fs::remove_dir_all(&self.root);
            }
        }
        let _fixture = Fixture {
            id: fixture.clone(),
            root: root.clone(),
        };
        let path = root.join("clip.bcog");
        let next = root.join("next.bcog");
        let mut before = Doc::new("Clip");
        let mut later = Doc::new("Next");
        before
            .slides
            .push(churchshow::doc::Slide::blank(before.size));
        later
            .slides
            .push(churchshow::doc::Slide::blank(later.size));
        before.slides[0].notes = "live before sync".into();
        later.slides[0].notes = "up next".into();
        let old_media = root.join("old.mp4");
        let new_media = root.join("new.mp4");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&old_media, b"old media").unwrap();
        std::fs::write(&new_media, b"new media").unwrap();
        before.slides[0].media = Some(
            serde_json::from_value(serde_json::json!({
                "kind": "video", "path": old_media
            }))
            .unwrap(),
        );
        let mut after = before.clone();
        after.slides[0].notes = "live after sync".into();
        after.slides[0].media.as_mut().unwrap().path = new_media.display().to_string();
        before.write_to(&path).unwrap();
        later.write_to(&next).unwrap();
        let source = format!("file:{}", path.display());
        let next_source = format!("file:{}", next.display());
        let mut list = List {
            id: fixture.clone(),
            date: Some("2099-01-01".into()),
            items: vec![
                crate::oplist::section("Welcome"),
                personal_item("main-clip", &source),
                personal_item("main-next", &next_source),
            ],
            ..Default::default()
        };
        let section = list.sections()[0].key();
        let screen = "screen:lobby";
        list.lane_add(
            &section,
            screen,
            personal_item("lane-clip", &source),
        )
        .unwrap();
        list.lane_add(
            &section,
            screen,
            personal_item("lane-next", &next_source),
        )
        .unwrap();
        let lobby = Some((section.as_str(), "screen:lobby"));
        let lane_source = format!("lane:{fixture}#{section}@screen:lobby");
        let main_source = format!("op:{fixture}");
        let open = |list, lane| {
            crate::deck::load_service(list, LibraryScope::Personal, lane)
                .unwrap()
                .2
        };
        let lane_before = list.lane(&section, "screen:lobby").unwrap();
        let versions_before = personal_lane_versions(&list, &section, &lane_before);
        let on_main = open(list.clone(), None);
        let on_lobby = open(list.clone(), lobby);
        assert_eq!(on_main[0].team_item_id.as_deref(), Some("main-clip"));
        assert_eq!(on_lobby[0].team_item_id.as_deref(), Some("lane-clip"));

        // The native sync worker can overwrite the same path before the window handles the event.
        after.write_to(&path).unwrap();
        later.slides[0].notes = "new next".into();
        later.write_to(&next).unwrap();
        let main_pin = from_source(&main_source, 0, &on_main).unwrap();
        let lane_pin = from_source(&lane_source, 0, &on_lobby).unwrap();
        assert_eq!(
            main_pin.document.as_ref().map(|held| &held.doc),
            Some(&before)
        );
        assert_eq!(
            lane_pin.document.as_ref().map(|held| &held.doc),
            Some(&before)
        );
        let synced = Libraries {
            personal: Some(vec![list.clone()]),
            ..Default::default()
        };
        assert!(synced.changed(&main_pin));
        assert!(synced.changed(&lane_pin));
        PLAYBACK
            .lock()
            .unwrap()
            .pins
            .extend([main_pin.clone(), lane_pin.clone()]);

        let mut held = list.clone();
        project(&mut held, LibraryScope::Personal);
        for key in [None, lobby] {
            let slides = open(held.clone(), key);
            assert_eq!(slides[0].notes, "live before sync");
            assert_eq!(slides[1].notes, "new next");
            assert_eq!(
                slides[0].media.as_ref().unwrap().path.as_ref(),
                Some(&old_media)
            );
        }
        let versions_held = personal_lane_versions(&held, &section, &lane_before);
        assert_eq!(versions_held[0], versions_before[0]);
        assert_ne!(versions_held[1], versions_before[1]);

        // Moving to another item releases Main while leaving the Lobby pin intact.
        let next_main = from_source(&main_source, 1, &open(held.clone(), None)).unwrap();
        assert!(!main_pin.same_item(&next_main));
        PLAYBACK
            .lock()
            .unwrap()
            .pins
            .retain(|pin| !main_pin.same_item(pin));
        assert_eq!(open(list.clone(), None)[0].notes, "live after sync");
        assert_eq!(open(list.clone(), lobby)[0].notes, "live before sync");

        // Apply to the remaining changed pin.
        let dropped = release_changed_pins(&synced);
        assert!(dropped.iter().any(|pin| lane_pin.same_item(pin)));
        let applied = open(list, lobby);
        assert_eq!(applied[0].notes, "live after sync");
        assert_eq!(
            applied[0].media.as_ref().unwrap().path.as_ref(),
            Some(&new_media)
        );
    }

    #[test]
    fn remote_edits_to_other_items_show_up_while_the_current_item_stays() {
        let pin = Pin {
            scope: LibraryScope::Team,
            document: None,
            service: "service".into(),
            section: "-".into(),
            heading: None,
            lane: None,
            item: item("current", "file:before.bcog"),
            position: 0,
        };
        let fresh = item("next", "file:updated.bcog");
        let changed = item("current", "file:after.bcog");
        let authoritative = List {
            items: vec![changed.clone(), fresh.clone()],
            ..Default::default()
        };
        let mut playback = authoritative.clone();
        assert!(differs(&playback, &pin));
        hold(&mut playback, &pin);
        assert_eq!(playback.items, vec![pin.item.clone(), fresh.clone()]);
        assert_eq!(authoritative.items, vec![changed, fresh]);
    }

    #[test]
    fn the_operators_own_edit_releases_only_that_services_changed_items() {
        let pin = |service: &str, id: &str| Pin {
            scope: LibraryScope::Personal,
            document: None,
            service: service.into(),
            section: "-".into(),
            heading: None,
            lane: None,
            item: item(id, "file:a.bcog"),
            position: 0,
        };
        let list = |id: &str, items: Vec<Entry>| List { id: id.into(), date: Some("2099-01-01".into()), items, ..Default::default() };
        // The live item was removed from "here" (the operator did it) and from "there" (another computer did).
        let lists = Libraries { team: Vec::new(), personal: Some(vec![list("here", Vec::new()), list("there", Vec::new()), list("same", vec![item("kept", "file:a.bcog")])]) };
        let mut pins = vec![pin("here", "gone"), pin("there", "gone"), pin("same", "kept")];
        assert!(release_service(&mut pins, &lists, "here"));
        assert_eq!(pins.iter().map(|p| p.service.as_str()).collect::<Vec<_>>(), ["there", "same"], "only the edited service lets go");
        assert!(!release_service(&mut pins, &lists, "same"), "an unchanged item stays pinned");
    }

    #[test]
    fn a_removed_live_item_keeps_its_place_until_the_operator_moves_on() {
        let pin = Pin {
            scope: LibraryScope::Team,
            document: None,
            service: "service".into(),
            section: "-".into(),
            heading: None,
            lane: None,
            item: item("current", "file:before.bcog"),
            position: 0,
        };
        let fresh = item("next", "file:updated.bcog");
        let mut playback = List {
            items: vec![fresh.clone()],
            ..Default::default()
        };
        hold(&mut playback, &pin);
        assert_eq!(playback.items, vec![pin.item, fresh]);
    }
    #[test]
    fn a_live_item_moved_to_a_lane_stays_only_in_its_original_section() {
        let heading = crate::oplist::section("Welcome");
        let kind = crate::oplist::section("Closing");
        let mut list = List {
            items: vec![heading.clone(), kind],
            ..Default::default()
        };
        let sections = list.sections();
        let screen = "screen:lobby";
        let live = item("current", "file:before.bcog");
        let changed = item("current", "file:after.bcog");
        let next = item("next", "file:next.bcog");
        list.lane_add(&sections[1].key(), screen, changed)
            .unwrap();
        list.lane_add(&sections[1].key(), screen, next.clone())
            .unwrap();
        let pin = Pin {
            scope: LibraryScope::Team,
            document: None,
            service: "service".into(),
            section: sections[0].key(),
            heading: Some(heading),
            lane: None,
            item: live.clone(),
            position: 0,
        };
        assert!(differs(&list, &pin));
        hold(&mut list, &pin);
        assert_eq!(list.items[1], live);
        assert_eq!(
            list.lane(&sections[1].key(), screen).unwrap().items,
            vec![next]
        );
    }
}
