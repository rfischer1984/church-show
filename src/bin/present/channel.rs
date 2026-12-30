//! What an extra screen shows. Either it *follows* the main show (same slide,
//! drawn in this screen's own look — e.g. a lower third for the live stream), or
//! it has its *own* slides.
//!
//! Lighter than the main show: slides, clear/black, and media (a follower gets the
//! main show's current picture, video frames included; own slides get stills and
//! video poster frames). It crossfades between changes.

use crate::deck::{self, Slide};
use crate::Cmd;
use churchshow::media::{MediaKind, ScaleMode};
use churchshow::render::{Image, Renderer, fit_rect, slide_area};

use std::sync::Arc;
use std::time::Instant;

pub struct Channel {
    /// Output id (from Settings) this channel belongs to.
    pub id: String,
    pub name: String,
    pub src: String,
    pub title: String,
    pub items: Vec<String>,
    pub slides: Vec<Slide>,
    pub index: usize,
    pub shown: Option<usize>,
    pub cleared: bool,
    pub black: bool,
    media: Option<(Arc<Image>, ScaleMode)>,
    /// Last composed frame, and what it showed.
    frame: Option<(FrameKey, Image)>,
    /// Bumped each time a new frame is drawn (so callers can skip unchanged ones).
    pub frame_seq: u64,
    /// Frozen previous frame during a crossfade.
    prev: Option<Image>,
    fade: Option<(Instant, f32)>,
    /// How the running change looks.
    effect: churchshow::render::Transition,
    pub transition: f32,
    /// Bumped on every visible change.
    pub generation: u64,
    /// Follows the main show (true) or has its own slides.
    pub follow: bool,
    pub look: crate::settings::ScreenLook,
    /// Identifies the main deck last copied (follow mode).
    followed: (String, u64),
    /// What the media picture is (path), so new video frames don't restart the fade.
    media_key: Option<String>,
    /// The picture or video of its own slides or lane that is up (its file). None while it follows Main.
    own_media: Option<std::path::PathBuf>,
    /// Pictures/video allowed for what's showing (the look of the item it came from).
    media_allowed: bool,
    /// When the main show's change started: a fade begun for it runs on the same
    /// clock, so every screen is at the same point of the transition.
    next_start: Option<Instant>,
    /// The Media button hid the picture/video (kept, so the button can bring it back).
    media_off: bool,
    /// An alert along the bottom, over whatever shows.
    alert: Option<String>,
    /// When the service starts (Unix seconds), for a countdown item in a lane.
    pub countdown_to: Option<i64>,
    /// A lane with Countdown on: the countdown to `countdown_to` over its slides, and where
    /// (0 bottom right, 1 top right, 2 full screen in the last minute), as on Main.
    pub chip: Option<u8>,
    /// Cleared by hand while following Main: stays cleared until Main changes or Show Main.
    /// What Main was doing when it was cleared by hand.
    held: Option<MainState>,
    /// Clear hid the picture too: it comes back with Main's next slide (the slide Main was on then).
    picture_held: Option<usize>,
}

/// What Main is doing, as a following screen gets it: (deck version, slide shown, slide,
/// cleared, black).
pub type MainState = (u64, Option<usize>, usize, bool, bool);

#[derive(Clone, PartialEq)]
struct FrameKey {
    /// Seconds left on a countdown item (changes each second); 0 when none is up.
    count: i64,
    shown: Option<usize>,
    cleared: bool,
    black: bool,
    media: Option<usize>,
    w: u32,
    h: u32,
    transparent: bool,
    generation: u64,
}

impl Channel {
    pub fn new(id: &str, name: &str, transition: f32, follow: bool, look: crate::settings::ScreenLook) -> Channel {
        Channel {
            id: id.into(),
            name: name.into(),
            src: String::new(),
            title: String::new(),
            items: vec![],
            slides: vec![],
            index: 0,
            shown: None,
            cleared: false,
            black: false,
            media: None,
            frame: None,
            frame_seq: 0,
            prev: None,
            fade: None,
            effect: Default::default(),
            transition,
            generation: 0,
            follow,
            media_allowed: look.media,
            look,
            followed: (String::new(), u64::MAX),
            media_key: None,
            own_media: None,
            media_off: false,
            next_start: None,
            alert: None,
            countdown_to: None,
            chip: None,
            held: None,
            picture_held: None,
        }
    }

    /// Cleared by hand: a screen that follows Main stays clear until Main moves on from `main`,
    /// what it was doing when Clear was pressed (or Show Main).
    /// Cleared by its lane's Clear, until Main moves on (`hold_clear`).
    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    pub fn hold_clear(&mut self, renderer: &mut Renderer, main: MainState) {
        // A picture hidden before (Clear media) stays hidden.
        let picture = !self.media_off || self.picture_held.is_some();
        self.cmd(Cmd::ClearAll, renderer);
        if self.follow {
            self.held = Some(main);
            self.picture_held = picture.then_some(main.2);
        }
    }

    /// Puts an alert on this screen, or takes it down.
    pub fn set_alert(&mut self, text: Option<String>) {
        if self.alert != text {
            self.alert = text;
            self.generation += 1;
        }
    }

    pub fn alert(&self) -> Option<&str> {
        self.alert.as_deref()
    }

    /// Back to showing Main: the next pass copies Main's state (or, for a screen with its own slides, it is cleared).
    pub fn show_main(&mut self) {
        self.followed = (String::new(), u64::MAX);
        self.held = None;
        self.picture_held = None;
        self.chip = None;
        self.cleared = !self.follow;
        self.media_off = !self.follow;
        self.generation += 1;
    }

    /// Retire a lane's content so screen controls cannot bring it back after the lane ends.
    /// Main's next routed update can put back its current slide and media.
    pub fn discard_lane(&mut self) {
        if !self.src.starts_with("lane:") {
            return;
        }
        self.discard_content();
    }

    /// Drops a deck and any composited image retained for transitions.
    pub(crate) fn discard_content(&mut self) {
        self.src.clear();
        self.title.clear();
        self.items.clear();
        self.slides.clear();
        self.index = 0;
        self.shown = None;
        self.cleared = true;
        self.media = None;
        self.media_key = None;
        self.countdown_to = None;
        self.frame = None;
        self.prev = None;
        self.fade = None;
        self.generation += 1;
    }

    /// Shows nothing (a lane that says "Blank here").
    pub fn blank(&mut self) {
        self.begin_fade();
        self.cleared = true;
        self.media_off = true;
        self.chip = None;
    }

    /// Whether a countdown item or a lane's countdown is up (its clock changes every second).
    pub fn counting_down(&self) -> bool {
        self.countdown_left().is_some() || self.chip_now().is_some()
    }

    /// The lane's countdown as it shows now: its words, where, and the seconds left (not over a countdown item,
    /// or under Black).
    fn chip_now(&self) -> Option<(String, u8, i64)> {
        let at = self.chip.filter(|_| !self.black && !self.cleared && self.countdown_left().is_none())?;
        crate::countdown::left_to(self.countdown_to?).map(|(text, left)| (text, at, left))
    }

    /// A countdown item is up: seconds to the start (0 once it has come or there is none).
    fn countdown_left(&self) -> Option<i64> {
        let up = self.shown.and_then(|i| self.slides.get(i)).is_some_and(|s| s.source.starts_with("countdown:")) && !self.cleared && !self.black;
        up.then(|| self.countdown_to.map_or(0, |t| (t - chrono::Local::now().timestamp()).max(0)))
    }

    /// While another presentation is live elsewhere: new frames of the same video keep coming.
    pub fn keep_media_playing(&mut self, media: Option<(String, Arc<Image>, ScaleMode)>) {
        if let Some((key, pic, mode)) = media
            && self.media_allowed && self.media_key.as_deref() == Some(key.as_str()) {
                self.media = Some((pic, mode));
                self.generation += 1;
            }
    }

    /// Copies the main show's state (follow mode). `raw` are the main deck's slides
    /// before the main screen's look; `deck_gen` changes whenever they do.
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        src: &str,
        deck_gen: u64,
        raw: &[Slide],
        title: &str,
        items: &[String],
        shown: Option<usize>,
        index: usize,
        cleared: bool,
        black: bool,
        media: Option<(String, Arc<Image>, ScaleMode)>,
        entrance: (churchshow::render::Transition, f32),
        started: Instant,
    ) {
        // Cleared by hand: nothing changes here until Main does.
        if self.held.is_some_and(|h| h == (deck_gen, shown, index, cleared, black)) {
            return;
        }
        self.held = None;
        self.next_start = Some(started);
        let deck_changed = self.followed != (src.to_string(), deck_gen);
        if deck_changed {
            self.followed = (src.to_string(), deck_gen);
            let mut slides = raw.to_vec();
            deck::apply_look(&mut slides, &self.look);
            self.slides = slides;
            self.src = src.into();
            self.title = title.into();
            self.items = items.to_vec();
            // (The last frame stays, so the change into the new deck can be shown.)
            self.generation += 1;
        }
        self.media_allowed = self.look.media;
        let media = media.filter(|_| self.media_allowed);
        let key = media.as_ref().map(|m| m.0.clone());
        // Main went to another slide, or put its words back (Clear slide or Black alone brings nothing new).
        let picture_back = self.picture_held.is_some_and(|i| i != index || !cleared);
        let state_changed = (self.shown, self.cleared, self.black) != (shown, cleared, black) || key != self.media_key || picture_back;
        if state_changed || (deck_changed && shown.is_some()) {
            // A slide coming in (a new one, another deck's, or back after a clear)
            // arrives the way Main shows it; clearing, black and media changes dissolve.
            let arriving = shown.is_some() && !cleared && !black && (deck_changed || shown != self.shown || self.cleared || self.black);
            if arriving { self.begin_fade_as(entrance.0, entrance.1) } else { self.begin_fade() }
            self.shown = shown.filter(|i| *i < self.slides.len());
            self.cleared = cleared;
            self.black = black;
            if key != self.media_key || picture_back {
                self.media_off = false;
                self.picture_held = None;
            }
            self.media_key = key;
            self.own_media = None;
        }
        self.next_start = None;
        self.index = index;
        // New video frames replace the picture without a fade.
        let new_pic = media.map(|(_, p, m)| (p, m));
        if new_pic.as_ref().map(|(p, _)| Arc::as_ptr(p)) != self.media.as_ref().map(|(p, _)| Arc::as_ptr(p)) {
            self.media = new_pic;
        }
    }

    fn begin_fade(&mut self) {
        self.begin_fade_as(Default::default(), self.transition);
    }

    fn begin_fade_as(&mut self, effect: churchshow::render::Transition, dur: f32) {
        self.prev = self.frame.as_ref().map(|(_, f)| f.clone());
        self.effect = effect;
        let start = self.next_start.take().unwrap_or_else(Instant::now);
        self.fade = (dur > 0.0 && effect != churchshow::render::Transition::Cut).then_some((start, dur));
        self.generation += 1;
    }

    /// Black on/off (the main Black button reaches every screen).
    pub fn set_black(&mut self, on: bool) {
        if self.black != on {
            self.begin_fade();
            self.black = on;
        }
    }

    pub fn animating(&self) -> bool {
        self.fade.is_some_and(|(t, d)| crate::fade_progress(t, d) < 1.0)
    }

    /// The last picture drawn was partway through a fade that is over now: one more is due, or a trace of the old one
    /// stays up.
    pub fn unsettled(&self) -> bool {
        !self.animating() && !self.frame_settled()
    }

    /// The last picture drawn wasn't partway through a fade.
    pub fn frame_settled(&self) -> bool {
        self.frame.as_ref().is_none_or(|(k, _)| k.generation != u64::MAX)
    }

    /// When the running fade began (for pacing frames to the screen).
    pub fn fade_start(&self) -> Option<Instant> {
        self.fade.filter(|(t, d)| crate::fade_progress(*t, *d) < 1.0).map(|(t, _)| t)
    }

    pub fn open(&mut self, src: &str, slide: usize, renderer: &mut Renderer, strip_bg: bool) -> anyhow::Result<()> {
        let (title, items, mut slides) = deck::load(src)?;
        anyhow::ensure!(!slides.is_empty(), "no slides");
        if strip_bg {
            deck::strip_backgrounds(&mut slides);
        }
        deck::apply_look(&mut slides, &deck::look_for_deck(src, &self.look));
        self.src = src.into();
        self.title = title;
        self.items = items;
        self.slides = slides;
        self.shown = None;
        self.chip = None;
        self.media_allowed = self.look.media;
        // Its own slides now: the next show change routed here reloads from the show.
        self.followed = (String::new(), u64::MAX);
        self.go(slide, renderer);
        Ok(())
    }

    /// A replaced cue must not leave its old image behind the new slide.
    pub(crate) fn clear_cue_media(&mut self) {
        self.media = None;
        self.media_key = None;
        self.own_media = None;
    }

    pub(crate) fn playing_media_cue(&self) -> bool {
        !self.media_off
            && self.media.is_some()
            && self.slides.get(self.index).is_some_and(|slide| slide.media.is_some())
    }

    /// Refresh a service lane without restarting the item that is still showing.
    pub fn refresh_service_lane(&mut self, strip_bg: bool, renderer: &mut Renderer) -> anyhow::Result<Option<usize>> {
        let (title, items, mut slides) = deck::load(&self.src)?;
        let shown = self.shown.filter(|_| !self.cleared);
        if shown.is_none() && !self.playing_media_cue() {
            return Ok(None);
        }
        let Some(next) = super::follow_slide(&self.slides, self.index, &slides) else { return Ok(None) };
        let next_shown = shown.and_then(|index| super::follow_slide(&self.slides, index, &slides));
        if strip_bg { deck::strip_backgrounds(&mut slides); }
        deck::apply_look(&mut slides, &deck::look_for_deck(&self.src, &self.look));
        let media = |slide: &Slide| slide.media.as_ref().map(|m| (m.path.clone(), m.kind, m.scale, m.poster_time));
        let changed = self.slides.get(self.index).and_then(media) != media(&slides[next]);
        self.title = title;
        self.items = items;
        self.slides = slides;
        self.shown = next_shown;
        self.index = next;
        self.generation += 1;
        if changed {
            let hidden = self.media_off;
            self.media = None;
            self.advance(next, renderer);
            self.media_off = hidden;
        }
        Ok(Some(next))
    }

    pub fn go(&mut self, i: usize, renderer: &mut Renderer) {
        if self.slides.is_empty() {
            return;
        }
        self.index = i.min(self.slides.len() - 1);
        let (effect, dur) = { let s = &self.slides[self.index]; (s.effect.unwrap_or_else(crate::settings::default_effect), s.transition.unwrap_or(self.transition)) };
        self.begin_fade_as(effect, dur);
        let s = &self.slides[self.index];
        if s.scene.is_some() {
            self.shown = Some(self.index);
            self.cleared = false;
        } else if s.media.as_ref().is_some_and(|m| m.kind != MediaKind::Audio) {
            // A picture or video item alone: it replaces the words that were up (they'd cover it), and it is
            // what this screen shows now (its name in the live pane), even on a screen that showed nothing yet.
            self.shown = Some(self.index);
            self.cleared = true;
        }
        self.black = false;
        if let Some(m) = s.media.as_ref().filter(|_| self.look.media)
            && let Some(path) = &m.path {
                let pic = match m.kind {
                    MediaKind::Image => renderer.images.get(path),
                    MediaKind::Video => renderer.images.poster(path, m.poster_time, 1920),
                    MediaKind::Audio => None,
                };
                if let Some(p) = pic {
                    self.media = Some((p, m.scale));
                    self.own_media = Some(path.clone());
                    // Its own picture now: Main's, still playing underneath, mustn't be put back over it.
                    self.media_key = None;
                    self.media_off = false;
                }
            }
    }

    /// A lane's next slide: like `go`, but Black stays on (Black reaches lane screens until it is turned off).
    pub fn advance(&mut self, i: usize, renderer: &mut Renderer) {
        let black = self.black;
        self.go(i, renderer);
        self.black = black;
    }

    /// Takes the slide off (or puts it back) and leaves any picture or video playing, like Clear slide on Main.
    /// True if anything changed.
    pub fn set_slide_cleared(&mut self, on: bool) -> bool {
        if self.shown.is_none() || self.cleared == on {
            return false;
        }
        self.begin_fade();
        self.cleared = on;
        true
    }

    /// A picture or video is up (not hidden).
    pub fn media_showing(&self) -> bool {
        self.media.is_some() && !self.media_off
    }

    /// The slide this screen is on is a picture or video by itself (no words).
    fn on_picture(&self) -> bool {
        let Some(media) = self.slides.get(self.index).filter(|s| s.scene.is_none()).and_then(|s| s.media.as_ref()) else { return false };
        // Following Main: a picture shown from the library since then took its place.
        media.kind != MediaKind::Audio
            && self.media_key.as_ref().is_none_or(|k| !self.follow || media.path.as_ref().is_some_and(|p| p.display().to_string() == *k))
    }

    /// Where this screen is, for the slide counter: a picture by itself counts, like a slide with words.
    fn place(&self) -> Option<usize> {
        if self.on_picture() && (self.shown.is_some() || self.media.is_some()) { Some(self.index) } else { self.shown }
    }

    /// The slide at `place` was cleared. Words cleared earlier don't count once a picture is up.
    fn place_cleared(&self) -> bool {
        self.cleared && (!self.on_picture() || self.media_off)
    }

    /// The slide to mark as up in the workspace.
    pub fn place_up(&self) -> Option<usize> {
        self.place().filter(|_| !self.black && !self.place_cleared())
    }

    /// A slide is up (not cleared).
    pub fn slide_up(&self) -> bool {
        self.shown.is_some() && !self.cleared
    }

    /// A picture or video is loaded but hidden (Clear media).
    pub fn media_hidden(&self) -> bool {
        self.media.is_some() && self.media_off
    }

    pub fn cmd(&mut self, c: Cmd, renderer: &mut Renderer) {
        let last = self.slides.len().saturating_sub(1);
        let showing = !self.place_cleared() && !self.black && self.shown.is_some();
        match c {
            Cmd::Next => self.go(if showing { (self.index + 1).min(last) } else { self.index }, renderer),
            Cmd::Prev => self.go(if showing { self.index.saturating_sub(1) } else { self.index }, renderer),
            Cmd::Go(i) => self.go(i, renderer),
            Cmd::GoItem(i) => {
                if let Some(s) = self.slides.iter().position(|s| s.item == i) {
                    self.go(s, renderer)
                }
            }
            Cmd::NextItem | Cmd::PrevItem => {
                let cur = self.slides.get(self.index).map(|s| s.item).unwrap_or(0);
                let t = if c == Cmd::NextItem { cur.checked_add(1) } else { cur.checked_sub(1) };
                if let Some(s) = t.and_then(|t| self.slides.iter().position(|s| s.item == t)) {
                    self.go(s, renderer)
                }
            }
            Cmd::ClearAll => {
                self.begin_fade();
                self.cleared = true;
                self.media_off = true;
                self.discard_lane();
            }
            Cmd::ClearSlide => {
                if !self.cleared {
                    self.begin_fade();
                    self.cleared = true;
                }
            }
            Cmd::ToggleClearSlide => {
                if self.shown.is_none() {
                    // Nothing up (e.g. after Clear all): bring the current slide back.
                    return self.go(self.index, renderer);
                }
                self.begin_fade();
                self.cleared = !self.cleared;
            }
            Cmd::HideMedia => {
                self.picture_held = None;
                if self.media.is_some() && !self.media_off {
                    self.begin_fade();
                    self.media_off = true;
                }
            }
            Cmd::ClearMedia => {
                // Hide / show again.
                self.picture_held = None;
                if self.media.is_some() {
                    self.begin_fade();
                    self.media_off = !self.media_off;
                }
            }
            Cmd::ToggleBlack => {
                self.begin_fade();
                self.black = !self.black;
            }
            Cmd::ClearAudio | Cmd::ToggleAudioPause | Cmd::FadeOutAudio | Cmd::TogglePause | Cmd::RestartVideo | Cmd::SeekVideo(_) | Cmd::SetVideoLevel(_) | Cmd::ToggleVideoMute => {}
        }
    }

    fn compose(&self, renderer: &mut Renderer, w: u32, h: u32, transparent: bool) -> Image {
        let mut out = if transparent { Image::new(w, h) } else { Image::filled(w, h, 0xff00_0000) };
        if self.black {
            return out;
        }
        let scene = self.shown.and_then(|i| self.slides[i].scene.as_ref());
        let (sw, sh) = scene.map_or((1920.0, 1080.0), |s| (s.width, s.height));
        let (area, _) = slide_area(sw, sh, w, h);
        let media = self.media.as_ref().filter(|_| !self.media_off && !transparent);
        if let Some((pic, mode)) = media {
            let dst = fit_rect(pic.width as f32, pic.height as f32, area, *mode);
            out.draw_image(pic, dst, area, 1.0);
        }
        if let (Some(sc), false) = (scene, self.cleared) {
            let mut sc = crate::over_media(sc, media.is_some()).into_owned();
            if transparent {
                // Text only: no slide background or box fills.
                sc.background = None;
            }
            let layer = renderer.render_slide(&sc, w, h);
            out.draw_over(&layer);
        }
        if let Some(left) = self.countdown_left() {
            crate::countdown::draw_item(renderer, &mut out, left);
        }
        if let Some((text, at, left)) = self.chip_now()
            && crate::countdown::draw(renderer, &mut out, &text, at, left) {
                return out;
            }
        if let Some(a) = &self.alert {
            crate::alerts::draw_bar(renderer, &mut out, a);
        }
        out
    }

    /// The channel's picture at w×h (cached; crossfades while animating).
    pub fn frame(&mut self, renderer: &mut Renderer, w: u32, h: u32, transparent: bool) -> &Image {
        let key = FrameKey {
            shown: self.shown,
            cleared: self.cleared,
            black: self.black,
            media: self.media.as_ref().filter(|_| !self.media_off).map(|(p, _)| Arc::as_ptr(p) as usize),
            w,
            h,
            transparent,
            // (An alert going up or down bumps the generation.)
            generation: self.generation,
            count: self.countdown_left().or_else(|| self.chip_now().map(|c| c.2)).unwrap_or(0),
        };
        let fading = self.animating();
        if fading || self.frame.as_ref().map(|(k, _)| k) != Some(&key) {
            let mut img = self.compose(renderer, w, h, transparent);
            if fading {
                let (t0, d) = self.fade.unwrap();
                let t = crate::fade_progress(t0, d);
                if let Some(prev) = self.prev.as_ref().filter(|p| p.width == w && p.height == h) {
                    // The old frame gives way to the new one, the same way as on Main.
                    let mut faded = if transparent { Image::new(w, h) } else { Image::filled(w, h, 0xff00_0000) };
                    faded.draw_transition(Some(prev), Some(&img), self.effect, t);
                    img = faded;
                }
            } else {
                self.prev = None;
                self.fade = None;
            }
            let key = if fading { FrameKey { generation: u64::MAX, ..key } } else { key };
            self.frame = Some((key, img));
            self.frame_seq += 1;
        }
        &self.frame.as_ref().unwrap().1
    }

    /// The frame `frame` last drew.
    pub fn last_frame(&self) -> Option<&Image> {
        self.frame.as_ref().map(|(_, i)| i)
    }

    pub fn state(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "src": self.src,
            "title": self.title,
            "items": self.items,
            "count": self.slides.len(),
            "index": self.index,
            "item": self.slides.get(self.index).map(|s| s.item),
            "shown": self.shown,
            "cleared": self.cleared,
            "at": self.place(),
            "at_cleared": self.place_cleared(),
            "own_name": self.place().and_then(|i| deck::own_name(&self.slides, i)),
            "black": self.black,
            "follow": self.follow,
            // Cleared by itself while Main plays on.
            "held": self.is_held(),
            "media": self.media.is_some() && !self.media_off,
            "media_name": self.own_media.as_deref().or(self.media_key.as_deref().map(std::path::Path::new)).map(crate::teams::media_name),
            "media_hidden": self.media.is_some() && self.media_off,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(id: &str) -> Channel {
        Channel::new(id, id, 0.0, true, crate::settings::ScreenLook::default())
    }

    /// Words, then two pictures by themselves.
    fn words_then_pictures() -> Channel {
        let mut c = screen("left");
        c.follow = false;
        let picture = |name: &str| {
            let mut s = deck::load(&format!("media:{name}")).unwrap().2.remove(0);
            s.item = 1;
            s
        };
        let dir = std::env::temp_dir().join(format!("churchshow-place-{}", churchshow::doc::new_id()));
        std::fs::create_dir(&dir).unwrap();
        let files: Vec<String> = ["a.png", "b.png"].iter().map(|n| {
            let p = dir.join(n);
            image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 0, 0, 255])).save(&p).unwrap();
            p.display().to_string()
        }).collect();
        let mut words = picture(&files[0]);
        words.scene = Some(churchshow::scene::Scene::blank());
        words.media = None;
        c.slides = vec![words, picture(&files[0]), picture(&files[1])];
        c
    }

    #[test]
    fn next_walks_through_pictures_and_the_counter_follows() {
        let mut r = Renderer::new();
        let mut c = words_then_pictures();
        c.go(0, &mut r);
        for want in [1, 2, 2] {
            c.cmd(Cmd::Next, &mut r);
            assert_eq!((c.index, c.place(), c.place_cleared(), c.place_up()), (want, Some(want), false, Some(want)));
        }
        c.cmd(Cmd::ClearAll, &mut r);
        assert_eq!((c.place_cleared(), c.place_up()), (true, None), "cleared by hand");
        c.cmd(Cmd::Next, &mut r);
        assert_eq!((c.index, c.place_up()), (2, Some(2)), "Next brings the cleared picture back first");
    }

    #[test]
    fn a_screen_following_main_is_on_the_picture_main_went_to() {
        let mut r = Renderer::new();
        let slides = words_then_pictures().slides;
        let path = slides[1].media.as_ref().unwrap().path.clone().unwrap();
        let pic = (path.display().to_string(), r.images.get(&path).unwrap(), Default::default());
        let mut c = screen("stream");
        let sync = |c: &mut Channel, index, media| c.sync("op:x", 1, &slides, "", &[], Some(0), index, false, false, media, Default::default(), Instant::now());
        sync(&mut c, 1, Some(pic.clone()));
        assert_eq!(c.place_up(), Some(1), "not the words shown before it");
        sync(&mut c, 2, Some(pic));
        assert_eq!(c.place_up(), Some(0), "another picture is up over the words");
    }

    #[test]
    fn a_lanes_picture_stays_up_while_mains_picture_goes_on_underneath() {
        let mut r = Renderer::new();
        let slides = words_then_pictures().slides;
        let path = |i: usize| slides[i].media.as_ref().unwrap().path.clone().unwrap();
        let main = (path(1).display().to_string(), r.images.get(&path(1)).unwrap(), ScaleMode::default());
        let mut c = screen("main");
        c.sync("media:a", 1, &slides, "", &[], None, 1, true, false, Some(main.clone()), Default::default(), Instant::now());
        // The lane plays its own picture; Main's keeps being offered on every pass.
        c.advance(2, &mut r);
        c.keep_media_playing(Some(main));
        let own = r.images.get(&path(2)).unwrap();
        assert!(Arc::ptr_eq(&c.media.as_ref().unwrap().0, &own), "the lane's picture, not Main's");
        assert_eq!(c.place_up(), Some(2));
    }

    #[test]
    fn an_alert_is_drawn_only_on_the_screen_it_was_put_on_and_comes_down() {
        let mut r = Renderer::new();
        let (mut lobby, mut stream) = (screen("lobby"), screen("stream"));
        let bottom = |c: &mut Channel, r: &mut Renderer| c.frame(r, 640, 360, false).pixels[(327 * 640 + 10) as usize];
        let plain = bottom(&mut lobby, &mut r);
        lobby.set_alert(Some("Parent of #42 please come to Children's Church".into()));
        assert_ne!(bottom(&mut lobby, &mut r), plain, "the bar is over the bottom of the lobby screen");
        assert_eq!(bottom(&mut stream, &mut r), plain, "the stream was not named, so it has no bar");
        lobby.set_alert(None);
        assert_eq!(bottom(&mut lobby, &mut r), plain);
    }

    #[test]
    fn a_blank_lane_shows_nothing_and_going_back_to_main_clears_the_block() {
        let mut c = screen("right");
        c.blank();
        assert!(c.cleared);
        c.show_main();
        assert!(!c.cleared, "a screen that follows Main is no longer blank");
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    fn pass(c: &mut Channel, index: usize) {
        c.sync("op:s", 1, &[], "S", &[], Some(index), index, false, false, None, (Default::default(), 0.0), Instant::now());
    }

    #[test]
    fn a_following_screen_cleared_by_hand_stays_clear_until_main_moves_or_show_main() {
        let mut r = Renderer::new();
        let mut c = Channel::new("lobby", "Lobby", 0.0, true, crate::settings::ScreenLook::default());
        pass(&mut c, 0);
        c.hold_clear(&mut r, at(0));
        assert!(c.cleared);
        pass(&mut c, 0);
        pass(&mut c, 0);
        assert!(c.cleared, "Main has not moved, so the screen stays clear");
        pass(&mut c, 1);
        assert!(!c.cleared, "Main moved on, so the screen follows it again");
        c.hold_clear(&mut r, at(1));
        pass(&mut c, 1);
        c.show_main();
        pass(&mut c, 1);
        assert!(!c.cleared, "Show Main brings it back at once");
    }

    fn at(i: usize) -> MainState {
        (1, Some(i), i, false, false)
    }

    #[test]
    fn a_cleared_screen_gets_one_more_picture_when_its_fade_ends() {
        let mut r = Renderer::new();
        let mut c = Channel::new("right", "Right", 0.0, true, Default::default());
        let pic = Arc::new(Image::filled(4, 4, 0xffff_0000));
        c.sync("op:s", 1, &[slide(0)], "S", &[], Some(0), 0, false, false, Some(("p.jpg".into(), pic, Default::default())), (Default::default(), 0.0), Instant::now());
        c.frame(&mut r, 16, 9, false);
        c.transition = 0.3;
        c.hold_clear(&mut r, at(0));
        c.frame(&mut r, 16, 9, false);
        assert!(c.animating() && !c.unsettled());
        std::thread::sleep(std::time::Duration::from_millis(350));
        assert!(c.unsettled(), "the fade ended after the last picture was drawn");
        assert!(c.frame(&mut r, 16, 9, false).pixels.iter().all(|p| p & 0xff_ffff == 0), "fully black");
        assert!(!c.unsettled());
    }

    #[test]
    fn a_picture_cleared_with_the_words_comes_back_with_mains_next_slide() {
        let mut r = Renderer::new();
        let pic = Arc::new(Image::filled(4, 4, 0xffff_0000));
        // Main at `index` with the same picture behind every slide; `cleared`: words off, or a picture by itself.
        let on = |c: &mut Channel, index: usize, cleared: bool| {
            c.sync("op:s", 1, &[], "S", &[], Some(index), index, cleared, false, Some(("p.jpg".into(), pic.clone(), Default::default())), (Default::default(), 0.0), Instant::now());
        };
        let screen = |r: &mut Renderer| {
            let mut c = Channel::new("right", "Right", 0.0, true, Default::default());
            on(&mut c, 0, false);
            assert!(c.media_showing());
            c.hold_clear(r, at(0));
            on(&mut c, 0, false);
            assert!(!c.media_showing(), "cleared until Main moves");
            c
        };
        let mut c = screen(&mut r);
        c.hold_clear(&mut r, at(0));
        on(&mut c, 1, false);
        assert!(c.media_showing(), "the next verse has the picture behind it, after two Clears too");

        let mut c = screen(&mut r);
        on(&mut c, 0, true);
        assert!(!c.media_showing(), "Clear slide on Main doesn't light a cleared screen");
        on(&mut c, 1, true);
        assert!(c.media_showing(), "Main went to the picture by itself");

        // Hidden with Clear media before Clear: still hidden.
        c.cmd(Cmd::HideMedia, &mut r);
        c.hold_clear(&mut r, (1, Some(1), 1, true, false));
        on(&mut c, 2, false);
        assert!(!c.media_showing() && !c.cleared);
    }

    #[test]
    fn main_moving_on_right_after_clear_is_not_swallowed() {
        let mut r = Renderer::new();
        let mut c = Channel::new("lobby", "Lobby", 0.0, true, crate::settings::ScreenLook::default());
        pass(&mut c, 0);
        // Clear was pressed while Main was on slide 0; Main moved to slide 1 before the screens' next pass.
        c.hold_clear(&mut r, at(0));
        pass(&mut c, 1);
        assert!(!c.cleared, "the screen follows Main's next slide");
    }

    fn slide(n: usize) -> Slide {
        Slide { group: String::new(), text: format!("{n}"), notes: String::new(), uuid: String::new(), group_color: None, scene: Some(churchshow::scene::Scene::blank()), media: None, item: n, transition: None, effect: None, source: "file:x".into(), team_item_id: None, service_item: None }
    }

    #[test]
    fn clearing_a_lane_leaves_nothing_for_next_to_show() {
        let mut screen = Channel::new("lobby", "Lobby", 0.0, true, Default::default());
        let mut renderer = Renderer::new();
        screen.src = "lane:service#section@lobby".into();
        screen.slides.push(slide(0));
        screen.shown = Some(0);
        screen.hold_clear(&mut renderer, at(0));
        screen.cmd(Cmd::Next, &mut renderer);
        assert!(screen.cleared && screen.shown.is_none() && screen.slides.is_empty());
    }

    #[test]
    fn ending_a_lane_discards_its_content_but_leaves_other_sources_alone() {
        let mut screen = Channel::new("lobby", "Lobby", 0.0, true, Default::default());
        screen.src = "lane:service#section@lobby".into();
        screen.slides.push(slide(0));
        screen.shown = Some(0);
        screen.media_key = Some("main-picture".into());
        screen.show_main();
        screen.discard_lane();
        screen.cmd(Cmd::Next, &mut Renderer::new());
        assert!(screen.src.is_empty() && screen.slides.is_empty());
        assert!(screen.cleared && screen.shown.is_none());
        assert!(screen.media_key.is_none());

        screen.src = "scripture:test".into();
        screen.slides.push(slide(0));
        screen.discard_lane();
        assert_eq!(screen.slides.len(), 1);
    }

    #[test]
    fn black_stays_on_a_lane_screen_while_its_lane_goes_round() {
        let mut r = Renderer::new();
        let mut c = Channel::new("right", "Right", 0.0, true, crate::settings::ScreenLook::default());
        c.slides = vec![slide(0), slide(1)];
        c.go(0, &mut r);
        c.set_black(true);
        c.advance(1, &mut r);
        assert!(c.black, "the lane's next slide comes in under Black");
        assert_eq!(c.index, 1);
        c.set_black(false);
        c.advance(0, &mut r);
        assert!(!c.black);
    }

    #[test]
    fn clear_on_a_screen_only_ever_clears() {
        let mut r = Renderer::new();
        let mut c = Channel::new("right", "Right", 0.0, false, crate::settings::ScreenLook::default());
        c.slides = vec![slide(0)];
        c.go(0, &mut r);
        c.cmd(Cmd::ClearSlide, &mut r);
        assert!(c.cleared);
        c.cmd(Cmd::ClearSlide, &mut r);
        assert!(c.cleared, "a second Clear doesn't bring the slide back");
    }
}
