//! Smooth wheel scrolling: a mouse wheel's notch (what Windows mice send) goes by over a few frames
//! (90 ms) instead of one 60-point jump. Trackpads send small pixel steps and pass through as they are.
//!
//! The glide moves with the window's own frames. A notch sends its first slice at once; then each frame
//! the window finishes (`drawn`) queues the next slice, which makes the window draw again, until the
//! glide is done. So every frame on screen moves the list a little, in step with the display. A timer
//! alone can't do this on Windows: its ticks came late and out of step with the screen, and a whole notch
//! often landed in one jump. A timer still runs alongside, so a glide always finishes even when no
//! frame is drawn (the list is already at its end, or the window can't report its frames).

use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition};
use std::cell::RefCell;
use std::time::{Duration, Instant};

use super::Workspace;

/// Points one notch scrolls (Slint's own step).
const NOTCH: f32 = 60.0;
/// How long a notch's glide lasts, counted from the last notch, in real time.
const GLIDE: Duration = Duration::from_millis(90);
/// A notch's first slice goes out as if this much of the glide had already passed, so the list moves
/// the moment the wheel turns.
const LEAD: Duration = Duration::from_millis(8);
/// The largest single scroll step sent (Slint's dropdowns move one entry for each step over 2 points).
const PIECE: f32 = 2.0;
/// The timer's step (the safety net when no frames come).
const TICK: Duration = Duration::from_millis(16);

#[derive(Default)]
struct Smooth {
    /// Where the pointer is (logical points): the list under it scrolls.
    at: LogicalPosition,
    /// The glide under way: points it covers, points already sent, and when it started.
    total: (f32, f32),
    sent: (f32, f32),
    began: Option<Instant>,
    /// The window it scrolls (set by the first notch).
    ws: Option<slint::Weak<Workspace>>,
    timer: Option<slint::Timer>,
}

thread_local! {
    static SMOOTH: RefCell<Smooth> = RefCell::new(Smooth::default());
}

/// The pointer moved (logical points).
pub(super) fn cursor(at: LogicalPosition) {
    SMOOTH.with(|s| s.borrow_mut().at = at);
}

/// The share of a glide done after `t` of `GLIDE`: fast at first, easing out, all of it at the end.
fn done(t: Duration) -> f32 {
    let x = (t.as_secs_f32() / GLIDE.as_secs_f32()).min(1.0);
    1.0 - (1.0 - x).powi(3)
}

/// One notch or several (lines): what's still to go plus the new notch glide over `GLIDE` from now.
pub(super) fn notch(ws: &Workspace, lines: (f32, f32)) {
    SMOOTH.with(|s| {
        let mut s = s.borrow_mut();
        let add = (lines.0 * NOTCH, lines.1 * NOTCH);
        // What's still to go of a glide under way. A glide whose time ran out without finishing (the
        // list reached its end, so nothing was drawn) has nothing left. Turning the wheel the other way
        // drops what was still going.
        let running = s.began.is_some_and(|b| b.elapsed() < GLIDE);
        let left = if running { (s.total.0 - s.sent.0, s.total.1 - s.sent.1) } else { (0.0, 0.0) };
        let keep = |left: f32, add: f32| if left * add < 0.0 { 0.0 } else { left };
        s.total = (keep(left.0, add.0) + add.0, keep(left.1, add.1) + add.1);
        s.sent = (0.0, 0.0);
        s.began = Some(Instant::now() - LEAD);
        s.ws = Some(ws.as_weak());
    });
    step(ws);
    SMOOTH.with(|s| {
        let mut s = s.borrow_mut();
        if s.timer.as_ref().is_some_and(slint::Timer::running) {
            return;
        }
        let timer = s.timer.take().unwrap_or_default();
        let weak = ws.as_weak();
        timer.start(slint::TimerMode::Repeated, TICK, move || {
            if let Some(ws) = weak.upgrade() {
                step(&ws);
            }
        });
        s.timer = Some(timer);
    });
}

/// The window finished drawing a frame: the glide's next slice goes out (and so the next frame).
pub(super) fn drawn() {
    let ws = SMOOTH.with(|s| {
        let s = s.borrow();
        s.began.and(s.ws.clone())
    });
    if let Some(weak) = ws {
        // Not while the window is still busy drawing: right after.
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ws) = weak.upgrade() {
                step(&ws);
            }
        });
    }
}

/// Sends what the glide owes by now; ends the glide once its time is up.
fn step(ws: &Workspace) {
    let step = SMOOTH.with(|s| {
        let mut s = s.borrow_mut();
        let began = s.began?;
        let t = began.elapsed();
        let k = done(t);
        let (dx, dy) = (s.total.0 * k - s.sent.0, s.total.1 * k - s.sent.1);
        s.sent = (s.sent.0 + dx, s.sent.1 + dy);
        if t >= GLIDE {
            s.total = (0.0, 0.0);
            s.sent = (0.0, 0.0);
            s.began = None;
            if let Some(t) = &s.timer {
                t.stop();
            }
        }
        Some((s.at, dx, dy))
    });
    let Some((at, dx, dy)) = step else { return };
    // In pieces of at most 2 points: a list scrolls the same, but a focused dropdown (which moves one
    // entry for each step over 2 points) isn't sent through several entries by one notch.
    if dx != 0.0 || dy != 0.0 {
        let pieces = (dx.abs().max(dy.abs()) / PIECE).ceil().max(1.0);
        for _ in 0..pieces as usize {
            ws.window().dispatch_event(WindowEvent::PointerScrolled { position: at, delta_x: dx / pieces, delta_y: dy / pieces });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn a_glide_eases_out_and_ends_on_time() {
        assert_eq!(super::done(Duration::ZERO), 0.0);
        assert_eq!(super::done(super::GLIDE), 1.0);
        assert_eq!(super::done(super::GLIDE * 3), 1.0);
        // Most of a notch goes in the first third, so it feels quick and stops instead of drifting.
        assert!(super::done(super::GLIDE / 3) > 0.65);
        let steps: Vec<f32> = (0..=9).map(|i| super::done(super::GLIDE * i / 9)).collect();
        assert!(steps.windows(3).all(|w| w[2] - w[1] <= w[1] - w[0] + 1e-6), "{steps:?}");
    }

    #[test]
    fn a_notch_moves_at_once() {
        // The first slice, sent the moment the wheel turns, is a real part of the notch.
        assert!(super::done(super::LEAD) * super::NOTCH > 10.0);
    }
}
