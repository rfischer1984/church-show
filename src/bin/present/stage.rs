//! Native stage display window: what performers see on a confidence monitor —
//! clock, video time remaining, current slide text (auto-sized), next slide
//! text, and speaker notes. The same view is served to browsers at /stage.

use churchshow::render::{Image, PxRect, Renderer};
use churchshow::rtf::{Align, Rgba};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

const WHITE: Rgba = Rgba(1.0, 1.0, 1.0, 1.0);
const NEXT: Rgba = Rgba(1.0, 0.85, 0.29, 1.0);
const DIM: Rgba = Rgba(0.54, 0.54, 0.57, 1.0);
const NOTES: Rgba = Rgba(0.71, 0.84, 1.0, 1.0);
const RED: Rgba = Rgba(1.0, 0.3, 0.28, 1.0);
const RULE: Rgba = Rgba(0.2, 0.2, 0.2, 1.0);

pub struct StageView {
    pub current: String,
    pub next: String,
    pub notes: String,
    pub info: String,
    /// Video time remaining, e.g. "-1:23".
    pub timer: Option<String>,
    /// A stage message, large across the top (only the Stage screen ever shows one).
    pub message: Option<String>,
}

impl StageView {
    /// Words and timers protect the service; the idle clock and status label do not.
    pub fn has_content(&self) -> bool {
        [&self.current, &self.next, &self.notes].iter().any(|s| !s.trim().is_empty())
            || self.timer.as_deref().is_some_and(|s| !s.trim().is_empty())
            || self.message.as_deref().is_some_and(|s| !s.trim().is_empty())
    }
}

pub struct Stage {
    pub window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    pub front: Front,
}

/// Whether the stage window is in front of the workspace. A click on the Stage button brings the workspace to the front
/// first, so what counts is how it was just before the click.
#[derive(Default)]
pub struct Front {
    /// When the workspace came in front of it (none: the stage window is in front).
    behind_since: Option<Instant>,
}

impl Front {
    pub fn stage_focused(&mut self) {
        self.behind_since = None;
    }

    pub fn workspace_focused(&mut self, now: Instant) {
        self.behind_since.get_or_insert(now);
    }

    /// It was in front until this click.
    pub fn was_in_front(&self, now: Instant) -> bool {
        self.behind_since.is_none_or(|t| now.duration_since(t) < Duration::from_secs(1))
    }
}

/// Whether the stage window is minimized, or its middle is behind the workspace. `button`: "stage_button:x,y,w,h",
/// the workspace's place in pixels.
pub fn hidden_behind(window: &Window, button: &str) -> bool {
    if window.is_minimized() == Some(true) {
        return true;
    }
    let n: Vec<i64> = button.trim_start_matches("stage_button:").split(',').filter_map(|x| x.parse().ok()).collect();
    let (&[x, y, w, h], Ok(at)) = (n.as_slice(), window.outer_position()) else { return false };
    let size = window.outer_size();
    let middle = (at.x as i64 + size.width as i64 / 2, at.y as i64 + size.height as i64 / 2);
    (x..x + w).contains(&middle.0) && (y..y + h).contains(&middle.1)
}

impl Stage {
    pub fn new(el: &ActiveEventLoop, fullscreen_on: Option<usize>) -> Stage {
        let mut attrs = Window::default_attributes().with_window_icon(crate::web::app_icon())
            .with_title("Church Show Stage")
            .with_inner_size(winit::dpi::LogicalSize::new(800.0, 450.0));
        let monitor = fullscreen_on.and_then(|n| el.available_monitors().nth(n).or_else(|| el.primary_monitor()));
        if let Some(m) = monitor.clone() {
            attrs = crate::cover::attrs(attrs, m);
        }
        let window = Rc::new(el.create_window(attrs).expect("create stage window"));
        if monitor.is_some() {
            crate::cover::made(&window);
        }
        window.set_cursor_visible(fullscreen_on.is_none());
        let ctx = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface = softbuffer::Surface::new(&ctx, window.clone()).expect("softbuffer surface");
        Stage { window, surface, front: Front::default() }
    }

    pub fn paint(&mut self, v: &StageView, r: &mut Renderer) -> Option<Image> {
        let size = self.window.inner_size();
        let (nw, nh) = (NonZeroU32::new(size.width)?, NonZeroU32::new(size.height)?);
        let img = render(v, r, size.width, size.height);
        if self.surface.resize(nw, nh).is_ok()
            && let Ok(mut buf) = self.surface.buffer_mut() {
                img.copy_to_0rgb(&mut buf);
                let _ = buf.present();
            }
        Some(img)
    }
}

/// Draws the stage layout at any size (also used for snapshots/tests).
pub fn render(v: &StageView, r: &mut Renderer, width: u32, height: u32) -> Image {
    let (w, h) = (width as f32, height as f32);
    let mut img = Image::filled(width, height, 0xff00_0000);
    let pad = (w * 0.03).max(8.0);
    let top_h = h * 0.08;
    let small = top_h * 0.75;

    // Top row: clock · info · timer.
    let clock = chrono::Local::now().format("%-I:%M:%S %p").to_string();
    r.draw_label(&mut img, PxRect::new(pad, h * 0.02, w * 0.3, top_h), &clock, small, WHITE, true, Align::Left);
    r.draw_label(&mut img, PxRect::new(w * 0.3, h * 0.02 + small * 0.3, w * 0.4, top_h), &v.info, small * 0.45, DIM, false, Align::Center);
    if let Some(t) = &v.timer {
        r.draw_label(&mut img, PxRect::new(w * 0.7, h * 0.02, w * 0.3 - pad, top_h), t, small, RED, true, Align::Right);
    }

    // Layout below the top row: current (big), next, notes.
    let notes_h = if v.notes.is_empty() { 0.0 } else { h * 0.12 };
    let next_h = h * 0.22;
    let mut cur_top = h * 0.02 + top_h + h * 0.02;
    if let Some(m) = v.message.as_deref().filter(|m| !m.trim().is_empty()) {
        let bh = h * 0.26;
        img.fill_color(PxRect::new(0.0, 0.0, w, bh), Rgba(1.0, 0.76, 0.12, 1.0));
        centered(&mut img, r, PxRect::new(pad, h * 0.02, w - 2.0 * pad, bh - h * 0.04), m, h * 0.18, Rgba(0.04, 0.06, 0.1, 1.0), true);
        cur_top = bh + h * 0.02;
    }
    let cur = PxRect::new(pad, cur_top, w - 2.0 * pad, 0.0);
    let cur = PxRect { y1: h - pad - notes_h - next_h - h * 0.02, ..cur };
    let next = PxRect::new(pad, cur.y1 + h * 0.02, w - 2.0 * pad, next_h);
    img.fill_color(PxRect::new(pad, next.y0 - h * 0.01, w - 2.0 * pad, 2.0f32.max(h * 0.002)), RULE);

    centered(&mut img, r, cur, &v.current, h * 0.16, WHITE, true);
    r.draw_label(&mut img, PxRect::new(next.x0, next.y0, w * 0.2, h * 0.03), "NEXT", h * 0.02, DIM, true, Align::Left);
    centered(&mut img, r, PxRect { y0: next.y0 + h * 0.03, ..next }, &v.next, h * 0.08, NEXT, false);
    if !v.notes.is_empty() {
        let notes = PxRect::new(pad, h - pad - notes_h, w - 2.0 * pad, notes_h);
        r.draw_text(&mut img, notes, &v.notes, h * 0.03, NOTES, false, Align::Left);
    }
    img
}

/// Auto-sized text, centered in `rect`.
fn centered(img: &mut Image, r: &mut Renderer, rect: PxRect, text: &str, max: f32, color: Rgba, bold: bool) {
    if text.is_empty() || rect.h() <= 0.0 {
        return;
    }
    let size = r.fit_text_size(text, rect.w(), rect.h(), max, 10.0, bold);
    let th = r.measure_text(text, size, rect.w(), bold).min(rect.h());
    let y = rect.y0 + (rect.h() - th) / 2.0;
    r.draw_text(img, PxRect { y0: y, ..rect }, text, size, color, bold, Align::Center);
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_stage_button_closes_a_stage_window_you_could_see_and_raises_a_hidden_one() {
        use std::time::{Duration, Instant};
        let (t, s) = (Instant::now(), Duration::from_secs);
        let mut f = super::Front::default();
        assert!(f.was_in_front(t), "just opened");
        // The click itself brings the workspace forward.
        f.workspace_focused(t + s(60));
        assert!(f.was_in_front(t + s(60) + Duration::from_millis(80)), "seen until the click");
        assert!(!f.was_in_front(t + s(70)), "behind the workspace for a while");
        // Back to the workspace from another app: it was behind all along.
        f.workspace_focused(t + s(90));
        assert!(!f.was_in_front(t + s(90)));
        f.stage_focused();
        assert!(f.was_in_front(t + s(95)));
    }

    use super::*;

    fn view(message: Option<&str>) -> Image {
        let mut r = Renderer::new();
        let v = StageView { current: "Amazing grace".into(), next: "how sweet the sound".into(), notes: "".into(), info: "Song".into(), timer: None, message: message.map(str::to_string) };
        render(&v, &mut r, 640, 360)
    }

    #[test]
    fn next_words_and_notes_count_even_when_current_is_empty() {
        let mut v = StageView { current: String::new(), next: String::new(), notes: String::new(), info: "CLEAR".into(), timer: None, message: None };
        assert!(!v.has_content(), "an idle clock and status do not block an update");
        v.next = "How sweet the sound".into();
        assert!(v.has_content(), "NEXT remains visible when Main is cleared or black");
        v.next.clear();
        v.notes = "Repeat the chorus".into();
        assert!(v.has_content());
        v.notes.clear();
        v.timer = Some("Service starts in 1:00".into());
        assert!(v.has_content());
        v.timer = None;
        v.message = Some("Wrap up".into());
        assert!(v.has_content());
    }

    #[test]
    fn a_stage_message_is_drawn_large_across_the_top_and_only_when_there_is_one() {
        let (plain, with) = (view(None), view(Some("Wrap up")));
        // The banner color fills the top of the picture, and the plain one doesn't have it.
        let top = |i: &Image| i.pixels[(10 * i.width + 320) as usize];
        assert_ne!(top(&plain), top(&with));
        // (The clock at the top changes by the second, so only the lower half is compared.)
        let half = (plain.width * plain.height / 2) as usize;
        assert_eq!(view(Some("   ")).pixels[half..], plain.pixels[half..], "a blank message shows nothing");
    }
}
