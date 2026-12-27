//! A countdown to the service's start, shown in a corner of the audience screen and on
//! the Stage display while a section that asks for it is up, and on a screen whose lane asks for it.

use churchshow::render::{Image, PxRect, Renderer};
use churchshow::rtf::{Align, Rgba};
use std::sync::Mutex;

/// When the service starts (Unix seconds) while a countdown is up, and where it shows
/// (0 bottom right, 1 top right, 2 full screen in the last minute, `ITEM` a countdown item on Main).
static UNTIL: Mutex<Option<(i64, u8)>> = Mutex::new(None);

/// Where a countdown item shows: the whole screen, over the item's own background.
pub const ITEM: u8 = 3;

pub fn set(until: Option<i64>, at: u8) {
    *UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = until.map(|u| (u, at));
}

/// How the countdown shows now: its text, where, and the seconds left.
pub fn now() -> Option<(String, u8, i64)> {
    let (until, at) = (*UNTIL.lock().unwrap_or_else(|e| e.into_inner()))?;
    // An item stays up once the time has come (it says Welcome), and shows however far away the start is.
    if at == ITEM {
        let left = (until - chrono::Local::now().timestamp()).max(0);
        return Some((if left > 0 { format!("Service starts in {}", clock(left)) } else { "Welcome".into() }, at, left));
    }
    left_to(until).map(|(text, left)| (text, at, left))
}

/// The countdown's words and the seconds left to `until`, when it shows (only on the day: up to three hours before).
pub fn left_to(until: i64) -> Option<(String, i64)> {
    let left = until - chrono::Local::now().timestamp();
    (left > 0 && left <= 3 * 3600).then(|| (format!("Service starts in {}", clock(left)), left))
}

/// Draws the countdown over a screen's picture: a dark chip in a corner (`at` 0 bottom right, 1 top right), or the
/// whole screen in the last minute (`at` 2). Main and a lane's screen draw it the same way. Returns whether it took
/// the whole screen.
pub fn draw(renderer: &mut Renderer, out: &mut Image, text: &str, at: u8, left: i64) -> bool {
    if at == ITEM {
        draw_item(renderer, out, left);
        return false;
    }
    let (w, h) = (out.width as f32, out.height as f32);
    if at == 2 && left <= 60 {
        let full = PxRect::new(0.0, 0.0, w, h);
        out.fill_color(full, Rgba(0.0, 0.0, 0.0, 1.0));
        draw_full_screen_text(renderer, out, &clock(left), "Service starts soon");
        return true;
    }
    let size = (h * 0.035).max(12.0);
    let tw = renderer.text_width(text, size, true);
    let (px, py) = (size * 0.7, size * 0.4);
    let y = if at == 1 { h * 0.03 } else { h - size - 2.0 * py - h * 0.03 };
    let chip = PxRect::new(w - tw - 2.0 * px - h * 0.03, y, tw + 2.0 * px, size + 2.0 * py);
    out.fill_color(chip, Rgba(0.0, 0.0, 0.0, 0.66));
    renderer.draw_label(out, PxRect::new(chip.x0 + px, chip.y0 + py * 0.6, tw + 2.0, size * 1.3), text, size, Rgba(1.0, 1.0, 1.0, 1.0), true, Align::Left);
    false
}

/// A countdown item's picture: the time left to the start, then Welcome.
pub fn draw_item(renderer: &mut Renderer, out: &mut Image, left: i64) {
    let (text, sub) = if left > 0 { (clock(left), "Service starts soon") } else { ("Welcome".to_string(), "") };
    draw_full_screen_text(renderer, out, &text, sub);
}

/// The large countdown and caption, shared by Main and a lane's countdown item.
pub fn draw_full_screen_text(renderer: &mut Renderer, out: &mut Image, text: &str, caption: &str) {
    let (w, h) = (out.width as f32, out.height as f32);
    let big = h * 0.22;
    renderer.draw_label(out, PxRect::new(0.0, h * 0.30, w, big * 1.3), text, big, Rgba(1.0, 1.0, 1.0, 1.0), true, Align::Center);
    renderer.draw_label(out, PxRect::new(0.0, h * 0.30 + big * 1.35, w, h * 0.06), caption, h * 0.04, Rgba(0.75, 0.78, 0.82, 1.0), false, Align::Center);
}

/// "Service starts in 4:12" (None when there's no countdown, it's more than three hours
/// away (only on the day), or the time has come).
pub fn text() -> Option<String> {
    now().map(|n| n.0)
}

/// "4:12", or "1:04:12" an hour or more away.
pub fn clock(s: i64) -> String {
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// A service's start ("2026-12-06", "10:30") as Unix seconds, on this computer's clock.
pub fn start_of(date: &str, time: &str) -> Option<i64> {
    let d = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
    // A typed time ("10:30 AM") too, like the service's start time is shown.
    let t = chrono::NaiveTime::parse_from_str(&crate::oplist::clock(time)?, "%H:%M").ok()?;
    d.and_time(t).and_local_timezone(chrono::Local).single().map(|x| x.timestamp())
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_down_in_minutes_and_seconds() {
        assert_eq!(super::clock(252), "4:12");
        assert_eq!(super::clock(3852), "1:04:12");
        assert_eq!(super::clock(5), "0:05");
    }
}
