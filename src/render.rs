//! CPU renderer.
//!
//! Output is built in layers: black, then the media layer, then the slide layer.
//! The slide layer is rendered once per slide/size into a transparent [`Image`]
//! and composited over each media frame, so video playback only pays for
//! scaling the frame plus one blend pass.

use crate::media::ScaleMode;
use crate::rtf::{Align, Rgba, Script};
use crate::scene::{FitMode, Gradient, GradientKind, Paint, Rect, Scene, TextBox, VAlign};
use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Line height as a multiple of font size ("single" spacing).
const LINE_HEIGHT: f32 = 1.17;
/// Superscript/subscript size relative to the surrounding text.
const SCRIPT_SCALE: f32 = 0.6;
/// Glyph metadata tags, used to shift the baseline when drawing.
const TAG_SUPER: usize = 1;
const TAG_SUB: usize = 2;

/// Pixel rectangle in output coordinates (floating point, exclusive max).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PxRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl PxRect {
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> PxRect {
        PxRect { x0: x, y0: y, x1: x + w, y1: y + h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
    pub fn intersect(&self, o: &PxRect) -> PxRect {
        PxRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
}

/// Where a `src_w`×`src_h` picture goes inside `area` for a scale mode.
pub fn fit_rect(src_w: f32, src_h: f32, area: PxRect, mode: ScaleMode) -> PxRect {
    if mode == ScaleMode::Stretch || src_w <= 0.0 || src_h <= 0.0 {
        return area;
    }
    let sx = area.w() / src_w;
    let sy = area.h() / src_h;
    let s = if mode == ScaleMode::Fill { sx.max(sy) } else { sx.min(sy) };
    let (w, h) = (src_w * s, src_h * s);
    let cx = (area.x0 + area.x1) / 2.0;
    let cy = (area.y0 + area.y1) / 2.0;
    PxRect { x0: cx - w / 2.0, y0: cy - h / 2.0, x1: cx + w / 2.0, y1: cy + h / 2.0 }
}

/// Premultiplied 0xAARRGGBB image.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

#[inline]
fn pack(a: u32, r: u32, g: u32, b: u32) -> u32 {
    a << 24 | r << 16 | g << 8 | b
}

/// src over dst, both premultiplied.
#[inline]
fn over(src: u32, dst: u32) -> u32 {
    let sa = src >> 24;
    if sa == 255 {
        return src;
    }
    if sa == 0 {
        return dst;
    }
    let d = scale_px(dst, 255 - sa);
    // Per-channel add; premultiplied src + scaled dst can't exceed 255 except by rounding.
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let c = ((src >> sh & 0xff) + (d >> sh & 0xff)).min(255);
        out |= c << sh;
    }
    out
}

/// Multiplies all four premultiplied channels by k/255.
#[inline]
/// `a` and `b` (premultiplied) mixed: `k`/255 of the way to `b`.
fn mix(a: u32, b: u32, k: u32) -> u32 {
    if k == 0 {
        return a;
    }
    if k >= 255 {
        return b;
    }
    let (sa, sb) = (scale_px(a, 255 - k), scale_px(b, k));
    let mut out = 0;
    for sh in [0, 8, 16, 24] {
        let c = ((sa >> sh) & 0xff) + ((sb >> sh) & 0xff);
        out |= c.min(255) << sh;
    }
    out
}

/// How one slide gives way to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transition {
    /// At once.
    Cut,
    /// The old slide fades into the new one.
    #[default]
    Dissolve,
    /// The old slide fades away completely, then the new one fades in (words never overlap).
    #[serde(rename = "fade")]
    FadeThrough,
    /// The old slide flashes to white, then the new one comes out of it.
    Flash,
    /// A soft edge sweeps left to right, showing the new slide.
    Wipe,
    /// The new slide pushes the old one off to the left.
    Push,
    /// The new slide slides up over the old one.
    SlideUp,
    /// The new slide grows in from a little smaller as the old one fades.
    Zoom,
    /// The old slide blurs away and the new one comes into focus.
    Blur,
    /// A circle opens from the middle, showing the new slide.
    Iris,
}

impl Transition {
    /// Every transition, in the order the menus list them: (transition, saved name, label).
    pub const ALL: [(Transition, &'static str, &'static str); 10] = [
        (Transition::Cut, "cut", "Cut"),
        (Transition::Dissolve, "dissolve", "Dissolve"),
        (Transition::FadeThrough, "fade", "Fade Through"),
        (Transition::Flash, "flash", "Flash"),
        (Transition::Wipe, "wipe", "Soft Wipe"),
        (Transition::Push, "push", "Push"),
        (Transition::SlideUp, "slideup", "Slide Up"),
        (Transition::Zoom, "zoom", "Zoom"),
        (Transition::Blur, "blur", "Blur"),
        (Transition::Iris, "iris", "Iris"),
    ];

    pub fn from_name(s: &str) -> Option<Transition> {
        Self::ALL.iter().find(|(_, n, _)| *n == s).map(|(t, _, _)| *t)
    }
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(t, _, _)| *t == self).map(|(_, n, _)| *n).unwrap_or("dissolve")
    }
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(t, _, _)| *t == self).map(|(_, _, l)| *l).unwrap_or("Dissolve")
    }
    /// Its place in `ALL` (the menus' order).
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|(t, _, _)| *t == self).unwrap_or(1)
    }
}

/// Reads a saved transition, taking one this version doesn't know (from a newer Church Show) as
/// Dissolve instead of refusing the whole file.
pub fn lenient_transition<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Transition>, D::Error> {
    let v: Option<String> = serde::Deserialize::deserialize(d)?;
    Ok(v.map(|n| Transition::from_name(&n).unwrap_or_default()))
}

/// Like `lenient_transition`, for a value that's always there.
pub fn lenient_transition_or_default<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Transition, D::Error> {
    Ok(lenient_transition(d)?.unwrap_or_default())
}

/// Eases in and out (0 → 1).
/// Eases in and out: slow at the start and end, quicker in the middle (smoothstep).
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn scale_px(p: u32, k: u32) -> u32 {
    let rb = ((p & 0x00ff00ff) * k + 0x00800080) >> 8 & 0x00ff00ff;
    let ag = ((p >> 8 & 0x00ff00ff) * k + 0x00800080) >> 8 & 0x00ff00ff;
    rb | ag << 8
}

fn premul(c: Rgba, opacity: f32) -> u32 {
    let a = (c.3 * opacity).clamp(0.0, 1.0);
    let u = |v: f32| (v.clamp(0.0, 1.0) * a * 255.0).round() as u32;
    pack((a * 255.0).round() as u32, u(c.0), u(c.1), u(c.2))
}

impl Image {
    /// Transparent image.
    pub fn new(width: u32, height: u32) -> Image {
        Image { width, height, pixels: vec![0; (width * height) as usize] }
    }

    /// Half the size, each pixel the average of the four it covers (premultiplied ARGB).
    pub fn halved(&self) -> Image {
        let (w, h) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let (sw, sh) = (self.width as usize, self.height as usize);
        let mut out = Vec::with_capacity((w * h) as usize);
        for y in 0..h as usize {
            let (y0, y1) = ((2 * y).min(sh - 1), (2 * y + 1).min(sh - 1));
            for x in 0..w as usize {
                let (x0, x1) = ((2 * x).min(sw - 1), (2 * x + 1).min(sw - 1));
                let px = [self.pixels[y0 * sw + x0], self.pixels[y0 * sw + x1], self.pixels[y1 * sw + x0], self.pixels[y1 * sw + x1]];
                let ch = |shift: u32| (px.iter().map(|p| (p >> shift) & 0xff).sum::<u32>() + 2) / 4;
                out.push(ch(24) << 24 | ch(16) << 16 | ch(8) << 8 | ch(0));
            }
        }
        Image { width: w, height: h, pixels: out }
    }

    pub fn filled(width: u32, height: u32, argb: u32) -> Image {
        Image { width, height, pixels: vec![argb; (width * height) as usize] }
    }

    /// From straight (non-premultiplied) RGBA8 bytes.
    pub fn from_rgba8(width: u32, height: u32, rgba: &[u8]) -> Image {
        let pixels = rgba
            .as_chunks::<4>().0.iter()
            .map(|p| {
                let a = p[3] as u32;
                let m = |c: u8| (c as u32 * a + 127) / 255;
                pack(a, m(p[0]), m(p[1]), m(p[2]))
            })
            .collect();
        Image { width, height, pixels }
    }

    pub fn load(path: &Path) -> anyhow::Result<Image> {
        let img = image::ImageReader::open(path)?.with_guessed_format()?.decode()?.into_rgba8();
        Ok(Image::from_rgba8(img.width(), img.height(), img.as_raw()))
    }

    fn bounds(&self) -> PxRect {
        PxRect { x0: 0.0, y0: 0.0, x1: self.width as f32, y1: self.height as f32 }
    }

    fn px_range(&self, r: &PxRect) -> (usize, usize, usize, usize) {
        let r = r.intersect(&self.bounds());
        let c = |v: f32, max: u32| (v.round().max(0.0) as usize).min(max as usize);
        (c(r.x0, self.width), c(r.y0, self.height), c(r.x1, self.width), c(r.y1, self.height))
    }

    #[inline]
    fn blend(&mut self, x: i32, y: i32, src: u32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let i = y as usize * self.width as usize + x as usize;
        self.pixels[i] = over(src, self.pixels[i]);
    }

    /// Paints `paint` into `area`, clipped to `clip`.
    pub fn fill(&mut self, area: PxRect, clip: PxRect, paint: &Paint, opacity: f32, images: &mut ImageCache) {
        match paint {
            Paint::Color(c) => {
                let p = premul(*c, opacity);
                let (x0, y0, x1, y1) = self.px_range(&area.intersect(&clip));
                let w = self.width as usize;
                for y in y0..y1 {
                    for d in &mut self.pixels[y * w..][x0..x1] {
                        *d = over(p, *d);
                    }
                }
            }
            Paint::Gradient(g) => self.fill_gradient(area, clip, g, opacity),
            Paint::Image { path, scale } => {
                if let Some(img) = images.get(path) {
                    let dst = fit_rect(img.width as f32, img.height as f32, area, *scale);
                    self.draw_image(&img, dst, area.intersect(&clip), opacity);
                }
            }
        }
    }

    fn fill_gradient(&mut self, area: PxRect, clip: PxRect, g: &Gradient, opacity: f32) {
        if g.stops.is_empty() {
            return;
        }
        let (x0, y0, x1, y1) = self.px_range(&area.intersect(&clip));
        let (cx, cy) = ((area.x0 + area.x1) / 2.0, (area.y0 + area.y1) / 2.0);
        // Cocoa angles: counter-clockwise from +x, with y up.
        let (dx, dy) = (g.angle.to_radians().cos(), -g.angle.to_radians().sin());
        let half_extent = (area.w() * dx.abs() + area.h() * dy.abs()) / 2.0;
        let radius = (area.w().powi(2) + area.h().powi(2)).sqrt() / 2.0;
        let color_at = |t: f32| -> Rgba {
            let t = t.clamp(0.0, 1.0);
            let s = &g.stops;
            if t <= s[0].0 {
                return s[0].1;
            }
            for w in s.windows(2) {
                let ((p0, c0), (p1, c1)) = (w[0], w[1]);
                if t <= p1 {
                    let k = if p1 > p0 { (t - p0) / (p1 - p0) } else { 1.0 };
                    let l = |a: f32, b: f32| a + (b - a) * k;
                    return Rgba(l(c0.0, c1.0), l(c0.1, c1.1), l(c0.2, c1.2), l(c0.3, c1.3));
                }
            }
            s[s.len() - 1].1
        };
        let w = self.width as usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let t = match g.kind {
                    GradientKind::Linear => {
                        if half_extent > 0.0 { (px * dx + py * dy) / (2.0 * half_extent) + 0.5 } else { 0.0 }
                    }
                    GradientKind::Radial => (px * px + py * py).sqrt() / radius.max(1.0),
                };
                let i = y * w + x;
                self.pixels[i] = over(premul(color_at(t), opacity), self.pixels[i]);
            }
        }
    }

    /// Draws `src` scaled into `dst` (bilinear), clipped to `clip`.
    pub fn draw_image(&mut self, src: &Image, dst: PxRect, clip: PxRect, opacity: f32) {
        if src.width == 0 || src.height == 0 || dst.w() <= 0.0 || dst.h() <= 0.0 {
            return;
        }
        // Shrinking to less than half: averaged down in halves first, so every source pixel
        // counts (the blend below samples only four, which loses detail and looks grainy).
        // Only for small pictures (thumbnails and previews): live output frames keep the fast
        // path, so a 4K picture on a 1080p screen doesn't cost a full averaging every frame.
        let small_target = dst.w() <= 1000.0 && dst.h() <= 1000.0;
        let shrink = |i: &Image| small_target && ((i.width > 1 && i.width as f32 >= 2.0 * dst.w()) || (i.height > 1 && i.height as f32 >= 2.0 * dst.h()));
        if shrink(src) {
            let mut small = src.halved();
            while shrink(&small) {
                small = small.halved();
            }
            return self.draw_image(&small, dst, clip, opacity);
        }
        let (x0, y0, x1, y1) = self.px_range(&dst.intersect(&clip));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        let (sw, sh) = (src.width as usize, src.height as usize);
        let fx = sw as f32 / dst.w();
        let fy = sh as f32 / dst.h();
        // Precompute x source indices + weights (8-bit fixed point).
        let xs: Vec<(usize, usize, u32)> = (x0..x1)
            .map(|x| {
                let u = ((x as f32 + 0.5 - dst.x0) * fx - 0.5).clamp(0.0, (sw - 1) as f32);
                let i = u.floor() as usize;
                (i, (i + 1).min(sw - 1), ((u - i as f32) * 256.0) as u32)
            })
            .collect();
        let lerp = |a: u32, b: u32, w: u32| -> u32 {
            let iw = 256 - w;
            let rb = ((a & 0x00ff00ff) * iw + (b & 0x00ff00ff) * w) >> 8 & 0x00ff00ff;
            let ag = ((a >> 8 & 0x00ff00ff) * iw + (b >> 8 & 0x00ff00ff) * w) >> 8 & 0x00ff00ff;
            rb | ag << 8
        };
        let width = self.width as usize;
        // Rows are independent: big pictures (video frames) are drawn on several cores.
        par_rows(&mut self.pixels, width, y0, y1, |first, band| {
            for (r, row) in band.chunks_mut(width).enumerate() {
                let y = first + r;
                let v = ((y as f32 + 0.5 - dst.y0) * fy - 0.5).clamp(0.0, (sh - 1) as f32);
                let j = v.floor() as usize;
                let j1 = (j + 1).min(sh - 1);
                let wy = ((v - j as f32) * 256.0) as u32;
                let (r0, r1) = (&src.pixels[j * sw..][..sw], &src.pixels[j1 * sw..][..sw]);
                for (d, &(i, i1, wx)) in row[x0..x1].iter_mut().zip(&xs) {
                    let top = lerp(r0[i], r0[i1], wx);
                    let bot = lerp(r1[i], r1[i1], wx);
                    let mut p = lerp(top, bot, wy);
                    if k != 255 {
                        p = scale_px(p, k);
                    }
                    *d = over(p, *d);
                }
            }
        });
    }

    /// Solid rectangle (output pixels).
    pub fn fill_color(&mut self, r: PxRect, c: Rgba) {
        let p = premul(c, 1.0);
        let (x0, y0, x1, y1) = self.px_range(&r);
        let w = self.width as usize;
        for y in y0..y1 {
            for d in &mut self.pixels[y * w..][x0..x1] {
                *d = over(p, *d);
            }
        }
    }

    /// Composites `top` (same size) over this image at `opacity` (0–1).
    pub fn draw_over_opacity(&mut self, top: &Image, opacity: f32) {
        let k = (opacity.clamp(0.0, 1.0) * 255.0).round() as u32;
        if k == 0 {
            return;
        }
        if k == 255 {
            return self.draw_over(top);
        }
        par_zip(&mut self.pixels, &top.pixels, |dst, src| {
            for (d, &s) in dst.iter_mut().zip(src) {
                if s >> 24 != 0 {
                    *d = over(scale_px(s, k), *d);
                }
            }
        });
    }

    /// Draws the change from slide layer `old` to `new` (either may be missing:
    /// nothing there) over this image, `t` of the way through (0 → 1). The two
    /// layers are mixed first and composited once, so words on both slides don't dim.
    pub fn draw_transition(&mut self, old: Option<&Image>, new: Option<&Image>, kind: Transition, t: f32) {
        let t = t.clamp(0.0, 1.0);
        let (w, n) = (self.width as usize, self.pixels.len());
        let (old, new) = (old.filter(|i| i.pixels.len() == n), new.filter(|i| i.pixels.len() == n));
        if t >= 1.0 || kind == Transition::Cut {
            if let Some(new) = new {
                self.draw_over(new);
            }
            return;
        }
        let empty: [u32; 0] = [];
        let (a, b) = (old.map_or(&empty[..], |i| &i.pixels[..]), new.map_or(&empty[..], |i| &i.pixels[..]));
        let at = |s: &[u32], i: usize| if s.is_empty() { 0 } else { s[i] };
        let k = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        // The wipe's soft edge: 64 px at 1920 wide, moving left to right.
        let feather = (w as f32 * 64.0 / 1920.0).max(8.0);
        let edge = t * (w as f32 + feather);
        let rows = self.height as usize;
        let (wf, hf) = (w as f32, rows as f32);
        let e = smooth(t);
        // Push and Slide Up: how far the new slide has come in (whole pixels, so nothing smears).
        let push = (e * wf).round() as usize;
        let rise = (e * hf).round() as usize;
        // Iris: the circle's radius reaches the corners at the end.
        let reach = (wf * wf + hf * hf).sqrt() / 2.0;
        let radius = e * (reach + feather);
        // Zoom: the new slide grows from 85 %, the old one from 100 % to 108 %.
        let (zn, zo) = (0.85 + 0.15 * e, 1.0 + 0.08 * e);
        // Blur: strongest halfway, up to 14 px at 1920 wide.
        let spread = ((std::f32::consts::PI * t).sin() * wf * 14.0 / 1920.0).round() as isize;
        let (cx, cy) = (wf / 2.0, hf / 2.0);
        let sample = |s: &[u32], x: f32, y: f32| -> u32 {
            if x < 0.0 || y < 0.0 || x >= wf || y >= hf {
                return 0;
            }
            at(s, y as usize * w + x as usize)
        };
        let blurred = |s: &[u32], x: usize, y: usize| -> u32 {
            if spread <= 0 || s.is_empty() {
                return at(s, y * w + x);
            }
            // Five taps across and five down, averaged (premultiplied, so edges stay clean).
            let mut sum = [0u32; 4];
            let mut taps = 0u32;
            for (dx, dy) in [(0, 0), (-2, 0), (-1, 0), (1, 0), (2, 0), (0, -2), (0, -1), (0, 1), (0, 2)] {
                let (sx, sy) = (x as isize + dx * spread / 2, y as isize + dy * spread / 2);
                if sx < 0 || sy < 0 || sx >= w as isize || sy >= rows as isize {
                    continue;
                }
                let p = s[sy as usize * w + sx as usize];
                for (c, v) in sum.iter_mut().enumerate() {
                    *v += (p >> (c * 8)) & 0xff;
                }
                taps += 1;
            }
            let taps = taps.max(1);
            sum.iter().enumerate().fold(0, |out, (c, v)| out | ((v / taps).min(255) << (c * 8)))
        };
        let threads = draw_threads().min(rows.max(1));
        let per_rows = rows.div_ceil(threads.max(1)).max(1);
        let chunk = per_rows * w;
        let job = |start: usize, dst: &mut [u32]| {
            for (j, d) in dst.iter_mut().enumerate() {
                let i = start + j;
                let (o, nw) = (at(a, i), at(b, i));
                let px = match kind {
                    Transition::Dissolve => mix(o, nw, k(e)),
                    Transition::FadeThrough => {
                        // Each half eases on its own, so the old slide settles out and the new one settles in.
                        if t < 0.5 { scale_px(o, k(1.0 - smooth(2.0 * t))) } else { scale_px(nw, k(smooth(2.0 * t - 1.0))) }
                    }
                    Transition::Wipe => {
                        let x = (i % w) as f32;
                        mix(o, nw, k((edge - x) / feather))
                    }
                    Transition::Flash => {
                        const WHITE: u32 = 0xffff_ffff;
                        if t < 0.5 { mix(o, WHITE, k(2.0 * t)) } else { mix(WHITE, nw, k(2.0 * t - 1.0)) }
                    }
                    Transition::Push => {
                        let (x, y) = (i % w, i / w);
                        if x + push < w { at(a, y * w + x + push) } else { at(b, y * w + x + push - w) }
                    }
                    Transition::SlideUp => {
                        let y = i / w;
                        if y + rise >= rows { at(b, i - (rows - rise) * w) } else { o }
                    }
                    Transition::Zoom => {
                        let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                        let old = sample(a, cx + (x - cx) / zo, cy + (y - cy) / zo);
                        let new = sample(b, cx + (x - cx) / zn, cy + (y - cy) / zn);
                        mix(old, new, k(e))
                    }
                    Transition::Blur => {
                        let (x, y) = (i % w, i / w);
                        mix(blurred(a, x, y), blurred(b, x, y), k(e))
                    }
                    Transition::Iris => {
                        let (dx, dy) = ((i % w) as f32 - cx, (i / w) as f32 - cy);
                        mix(o, nw, k((radius - (dx * dx + dy * dy).sqrt()) / feather))
                    }
                    Transition::Cut => nw,
                };
                if px >> 24 != 0 {
                    *d = over(px, *d);
                }
            }
        };
        if threads <= 1 || n < par_min() {
            return job(0, &mut self.pixels);
        }
        std::thread::scope(|sc| {
            for (c, dst) in self.pixels.chunks_mut(chunk).enumerate() {
                let job = &job;
                sc.spawn(move || job(c * chunk, dst));
            }
        });
    }

    /// Composites `top` (same size) over this image.
    pub fn draw_over(&mut self, top: &Image) {
        par_zip(&mut self.pixels, &top.pixels, |dst, src| {
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = over(s, *d);
            }
        });
    }

    /// 0x00RRGGBB over black, as window surfaces expect.
    pub fn copy_to_0rgb(&self, out: &mut [u32]) {
        for (o, &p) in out.iter_mut().zip(&self.pixels) {
            *o = p & 0x00ff_ffff;
        }
    }

    /// Encodes as an 8-bit RGB PNG (over black).
    pub fn write_png(&self, path: &Path) -> anyhow::Result<()> {
        std::fs::write(path, self.png_bytes()?)?;
        Ok(())
    }

    /// PNG-encoded bytes (8-bit RGB, over black).
    pub fn png_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.encode_png(&mut out)?;
        Ok(out)
    }

    /// PNG with transparency (un-premultiplied RGBA).
    pub fn png_bytes_rgba(&self) -> anyhow::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, self.width, self.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast); // previews are short-lived: speed over size
        let mut w = enc.write_header()?;
        let data: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|&p| {
                let a = p >> 24;
                let un = |c: u32| if a == 0 { 0 } else { ((c * 255 + a / 2) / a).min(255) as u8 };
                [un((p >> 16) & 0xff), un((p >> 8) & 0xff), un(p & 0xff), a as u8]
            })
            .collect();
        w.write_image_data(&data)?;
        drop(w);
        Ok(out)
    }

    fn encode_png<W: std::io::Write>(&self, file: W) -> anyhow::Result<()> {
        let mut enc = png::Encoder::new(file, self.width, self.height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast); // previews are short-lived: speed over size
        let mut w = enc.write_header()?;
        let data: Vec<u8> = self.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        w.write_image_data(&data)?;
        Ok(())
    }
}

/// Below this many pixels, splitting work across cores costs more than it saves.
/// (Adjustable so tests can compare the one-core and many-core results.)
static PAR_MIN_PIXELS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(150_000);
fn par_min() -> usize {
    PAR_MIN_PIXELS.load(std::sync::atomic::Ordering::Relaxed)
}

/// How many cores to draw with (at most 8: beyond that, memory bandwidth is the limit).
fn draw_threads() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        let auto = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
        // OPENPRESENTER_DRAW_THREADS=1 draws on one core (for troubleshooting / comparisons).
        std::env::var("OPENPRESENTER_DRAW_THREADS").ok().and_then(|v| v.parse().ok()).map_or(auto, |n: usize| n.clamp(1, 16))
    })
}

/// Runs `f(first_row, rows)` over horizontal bands of `pixels` (rows `y0..y1` of an
/// image `width` wide), on several cores when the area is big enough. Bands don't
/// overlap, so each core writes only its own rows.
fn par_rows<F: Fn(usize, &mut [u32]) + Sync>(pixels: &mut [u32], width: usize, y0: usize, y1: usize, f: F) {
    let rows = y1.saturating_sub(y0);
    let n = draw_threads().min(rows.max(1));
    let area = &mut pixels[y0 * width..y1 * width];
    if n <= 1 || rows * width < par_min() {
        return f(y0, area);
    }
    let per = rows.div_ceil(n);
    std::thread::scope(|sc| {
        for (b, band) in area.chunks_mut(per * width).enumerate() {
            let f = &f;
            sc.spawn(move || f(y0 + b * per, band));
        }
    });
}

/// Same as `par_rows` for a whole image paired with a same-size source.
fn par_zip<F: Fn(&mut [u32], &[u32]) + Sync>(dst: &mut [u32], src: &[u32], f: F) {
    let n = draw_threads();
    if n <= 1 || dst.len() < par_min() {
        return f(dst, src);
    }
    let per = dst.len().div_ceil(n);
    std::thread::scope(|sc| {
        for (d, s) in dst.chunks_mut(per).zip(src.chunks(per)) {
            let f = &f;
            sc.spawn(move || f(d, s));
        }
    });
}

/// Decoded still images (and video poster frames), by path. Failed loads are
/// remembered (and reported once). A clone shares the same pictures (and one memory budget),
/// so renderers on several threads don't each decode and keep their own copy.
#[derive(Default, Clone)]
pub struct ImageCache {
    store: Arc<std::sync::Mutex<Store>>,
}

#[derive(Default)]
struct Store {
    images: HashMap<PathBuf, Cached>,
    posters: HashMap<PosterKey, Cached>,
    clock: u64,
    /// Pictures being read now: a thread that wants one waits for that read instead of reading it again.
    loading_images: HashMap<PathBuf, Loading>,
    loading_posters: HashMap<PosterKey, Loading>,
}

type PosterKey = (PathBuf, u64, u32);
type Loading = Arc<std::sync::OnceLock<Option<Arc<Image>>>>;

/// A cached picture (or a remembered failure) and when it was last used.
struct Cached {
    img: Option<Arc<Image>>,
    used: u64,
}

/// Pictures beyond this much memory are dropped, least recently used first
/// (anything still on screen keeps its own reference).
const CACHE_BUDGET: usize = 384 << 20;
/// No screen shows more than 4K, so bigger pictures are stored at this size.
const MAX_W: u32 = 3840;
const MAX_H: u32 = 2160;

fn bytes(c: &Cached) -> usize {
    c.img.as_ref().map_or(0, |i| i.pixels.len() * 4)
}

/// `img` shrunk to fit within 4K (unchanged if it already does).
fn fit_4k(img: Image) -> Image {
    if img.width <= MAX_W && img.height <= MAX_H {
        return img;
    }
    let k = (MAX_W as f32 / img.width as f32).min(MAX_H as f32 / img.height as f32);
    let (w, h) = (((img.width as f32 * k).round() as u32).max(1), ((img.height as f32 * k).round() as u32).max(1));
    let mut out = Image::new(w, h);
    let r = PxRect::new(0.0, 0.0, w as f32, h as f32);
    out.draw_image(&img, r, r, 1.0);
    out
}

impl Store {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Drops least recently used pictures until the cache fits its budget.
    fn trim(&mut self) {
        let mut total: usize = self.images.values().map(bytes).sum::<usize>() + self.posters.values().map(bytes).sum::<usize>();
        if total <= CACHE_BUDGET {
            return;
        }
        let mut ages: Vec<(u64, bool, usize)> = Vec::new(); // (used, is_poster, index into keys)
        let ik: Vec<PathBuf> = self.images.keys().cloned().collect();
        let pk: Vec<(PathBuf, u64, u32)> = self.posters.keys().cloned().collect();
        ages.extend(ik.iter().enumerate().filter(|(_, k)| bytes(&self.images[*k]) > 0).map(|(i, k)| (self.images[k].used, false, i)));
        ages.extend(pk.iter().enumerate().filter(|(_, k)| bytes(&self.posters[*k]) > 0).map(|(i, k)| (self.posters[k].used, true, i)));
        ages.sort_unstable();
        for (_, poster, i) in ages {
            if total <= CACHE_BUDGET {
                break;
            }
            let c = if poster { self.posters.remove(&pk[i]) } else { self.images.remove(&ik[i]) };
            total -= c.as_ref().map_or(0, bytes);
        }
    }

}

impl ImageCache {
    fn lock(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The picture for `key`: cached, or read once by `load` (read without holding the cache, so other
    /// pictures aren't held up). `keep` says whether the result is remembered.
    fn fetch<K: std::hash::Hash + Eq + Clone>(
        &self,
        key: K,
        maps: fn(&mut Store) -> (&mut HashMap<K, Cached>, &mut HashMap<K, Loading>),
        load: impl FnOnce() -> Option<Arc<Image>>,
        keep: impl FnOnce(&Option<Arc<Image>>) -> bool,
    ) -> Option<Arc<Image>> {
        let cell = {
            let mut st = self.lock();
            let now = st.tick();
            let (done, loading) = maps(&mut st);
            if let Some(c) = done.get_mut(&key) {
                c.used = now;
                return c.img.clone();
            }
            loading.entry(key.clone()).or_default().clone()
        };
        let mut first = false;
        let img = cell.get_or_init(|| {
            first = true;
            load()
        }).clone();
        if first {
            let keep = keep(&img);
            let mut st = self.lock();
            let now = st.tick();
            let (done, loading) = maps(&mut st);
            loading.remove(&key);
            if keep {
                done.insert(key, Cached { img: img.clone(), used: now });
                st.trim();
            }
        }
        img
    }

    /// A frame from a video at `at` seconds, at most `max_dim` px on its longest side.
    /// None for cloud placeholders (grabbing a frame would download the whole file),
    /// unsupported platforms, or unreadable files.
    pub fn poster(&mut self, path: &Path, at: f64, max_dim: u32) -> Option<Arc<Image>> {
        let load = || {
            if crate::media::is_online_only(path) {
                return None;
            }
            #[cfg(any(target_os = "macos", windows))]
            {
                match crate::video::poster_frame(path, at, max_dim) {
                    Ok(i) => Some(Arc::new(i)),
                    Err(e) => {
                        warn_once(path, &format!("no thumbnail for {}: {e}", path.display()));
                        None
                    }
                }
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            None
        };
        // Online-only and missing files aren't cached, so a thumbnail appears once they're
        // downloaded (or synced from another computer).
        let keep = |img: &Option<Arc<Image>>| img.is_some() || (path.is_file() && !crate::media::is_online_only(path));
        self.fetch((path.to_path_buf(), at.to_bits(), max_dim), |st| (&mut st.posters, &mut st.loading_posters), load, keep)
    }

    pub fn get(&mut self, path: &Path) -> Option<Arc<Image>> {
        let load = || match Image::load(path) {
            Ok(i) => Some(Arc::new(fit_4k(i))),
            Err(e) => {
                warn_once(path, &format!("can't load image {}: {e}", path.display()));
                None
            }
        };
        // A missing file may still arrive (library sync): it's tried again next time.
        let keep = |img: &Option<Arc<Image>>| img.is_some() || path.is_file();
        self.fetch(path.to_path_buf(), |st| (&mut st.images, &mut st.loading_images), load, keep)
    }
}

/// Drawn letter shapes kept for reuse beyond this much memory are let go (they're quick to draw
/// again). cosmic-text keeps every shape at every size otherwise, which grew for as long as the app ran.
const GLYPH_BUDGET: usize = 32 << 20;

/// A missing picture is tried again each time (it may still arrive), but logged once.
fn warn_once(path: &Path, msg: &str) {
    static SEEN: std::sync::Mutex<Option<std::collections::HashSet<PathBuf>>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.get_or_insert_with(Default::default).insert(path.to_path_buf()) {
        eprintln!("warning: {msg}");
    }
}

#[derive(Clone)]
struct ResolvedFont {
    family: Option<String>,
    weight: Weight,
    italic: bool,
}

/// The rectangle (in output pixels) a slide of the given size occupies, letterboxed, and its scale.
/// What `Renderer::words_fit` found on one slide.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordsFit {
    /// Some words run past the bottom of their box.
    pub cut_off: bool,
    /// The smallest letters on a 1080p screen, in pixels.
    pub smallest_px: f32,
}

pub fn slide_area(scene_w: f32, scene_h: f32, width: u32, height: u32) -> (PxRect, f32) {
    let scale = (width as f32 / scene_w).min(height as f32 / scene_h);
    let ox = (width as f32 - scene_w * scale) / 2.0;
    let oy = (height as f32 - scene_h * scale) / 2.0;
    (PxRect { x0: ox, y0: oy, x1: ox + scene_w * scale, y1: oy + scene_h * scale }, scale)
}

pub struct Renderer {
    fonts: FontSystem,
    cache: SwashCache,
    /// How many letter shapes were kept when `trim_glyphs` last measured them.
    glyphs_checked: usize,
    resolved: HashMap<String, ResolvedFont>,
    pub images: ImageCache,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    /// Loads system fonts (takes a moment on first call).
    pub fn new() -> Renderer {
        Renderer::with_images(ImageCache::default())
    }

    /// A renderer of its own (fonts and letter shapes) that shares `images` with others.
    pub fn with_images(images: ImageCache) -> Renderer {
        Renderer { fonts: FontSystem::new(), cache: SwashCache::new(), glyphs_checked: 0, resolved: HashMap::new(), images }
    }

    /// Lets go of the kept letter shapes once they pass `GLYPH_BUDGET`.
    /// They're measured again only after 512 more are kept, so most drawing skips the count.
    fn trim_glyphs(&mut self) {
        let c = &mut self.cache.image_cache;
        if c.len() < self.glyphs_checked + 512 {
            return;
        }
        self.glyphs_checked = c.len();
        if c.values().flatten().map(|g| g.data.len()).sum::<usize>() > GLYPH_BUDGET {
            c.clear();
            self.cache.outline_command_cache.clear();
            self.glyphs_checked = 0;
        }
    }

    /// Installed font families, sorted (for font pickers).
    pub fn font_families(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .fonts
            .db()
            .faces()
            .filter_map(|f| f.families.first().map(|(n, _)| n.clone()))
            .filter(|n| !n.starts_with('.'))
            .collect();
        v.sort_by_key(|n| n.to_lowercase());
        v.dedup();
        v
    }

    /// Whether a font name (family or PostScript name) is available.
    pub fn has_font(&mut self, name: &str) -> bool {
        self.resolve(name).family.is_some()
    }

    /// The installed family a font name is drawn with, if there is one.
    pub fn font_face(&mut self, name: &str) -> Option<String> {
        self.resolve(name).family
    }

    /// Maps an RTF font name (usually a PostScript name like `ArialMT`) to an installed family.
    fn resolve(&mut self, name: &str) -> ResolvedFont {
        if let Some(r) = self.resolved.get(name) {
            return r.clone();
        }
        let db = self.fonts.db();
        let by_ps = |n: &str| db.faces().find(|f| f.post_script_name.eq_ignore_ascii_case(n));
        let by_family =
            |n: &str| db.faces().find(|f| f.families.iter().any(|(fam, _)| fam.eq_ignore_ascii_case(n)));
        let base = name.split('-').next().unwrap_or(name);
        let stripped = base.trim_end_matches("PSMT").trim_end_matches("MT");
        // Church Show's usual font comes with a Mac. Windows has its look-alike.
        let twin = if base.replace(' ', "").to_ascii_lowercase().starts_with("helvetica") { "Arial" } else { stripped };
        let face = by_ps(name).or_else(|| by_family(name)).or_else(|| by_family(base)).or_else(|| by_family(stripped)).or_else(|| by_family(twin));
        let r = match face {
            Some(f) => ResolvedFont {
                family: f.families.first().map(|(n, _)| n.clone()),
                weight: Weight(f.weight.0),
                italic: f.style != cosmic_text::fontdb::Style::Normal,
            },
            None => ResolvedFont { family: None, weight: Weight::NORMAL, italic: false },
        };
        self.resolved.insert(name.to_string(), r.clone());
        r
    }

    /// Lays out a text box at `scale` (slide → pixels), with fonts additionally
    /// multiplied by `font_k` (1.0 normally; fit modes change it).
    fn layout(&mut self, tb: &TextBox, scale: f32, font_k: f32) -> (Buffer, f32) {
        let fs = scale * font_k;
        // Resolve fonts first so span attrs can borrow the family names.
        let mut resolved = Vec::new();
        for p in &tb.paragraphs {
            for r in &p.runs {
                resolved.push(self.resolve(&r.style.font));
            }
        }
        let first_size = tb.paragraphs.iter().flat_map(|p| &p.runs).map(|r| r.style.size).next().unwrap_or(24.0);
        let base = Metrics::new(first_size * fs, first_size * fs * LINE_HEIGHT);
        let mut buf = Buffer::new(&mut self.fonts, base);
        buf.set_size(Some(tb.text_rect.w * scale), None);

        let mut spans: Vec<(&str, Attrs)> = Vec::new();
        let mut k = 0;
        for (pi, p) in tb.paragraphs.iter().enumerate() {
            if pi > 0 {
                spans.push(("\n", Attrs::new()));
            }
            for r in &p.runs {
                let f = &resolved[k];
                k += 1;
                let s = &r.style;
                let (size, tag) = match s.script {
                    Script::Normal => (s.size * fs, 0),
                    Script::Super => (s.size * fs * SCRIPT_SCALE, TAG_SUPER),
                    Script::Sub => (s.size * fs * SCRIPT_SCALE, TAG_SUB),
                };
                let mut a = Attrs::new()
                    .metadata(tag)
                    .color(to_color(s.color))
                    .metrics(Metrics::new(size, size * LINE_HEIGHT))
                    .weight(if s.bold { Weight(f.weight.0.max(700)) } else { f.weight })
                    .style(if s.italic || f.italic { Style::Italic } else { Style::Normal });
                if let Some(fam) = &f.family {
                    a = a.family(Family::Name(fam));
                }
                spans.push((r.text.as_str(), a));
            }
        }
        buf.set_rich_text(spans, &Attrs::new(), Shaping::Advanced, None);
        for (line, p) in buf.lines.iter_mut().zip(&tb.paragraphs) {
            line.set_align(Some(match p.align {
                Align::Left => cosmic_text::Align::Left,
                Align::Center => cosmic_text::Align::Center,
                Align::Right => cosmic_text::Align::Right,
                Align::Justify => cosmic_text::Align::Justified,
            }));
        }
        buf.shape_until_scroll(&mut self.fonts, false);
        let height = buf.layout_runs().map(|r| r.line_top + r.line_height).fold(0.0, f32::max);
        (buf, height)
    }

    /// The slide layer alone, on a transparent image (for compositing over media).
    /// A text box's words laid out as the screens draw them: shrunk or grown by its fit mode.
    /// Returns the layout and its height in pixels.
    fn fitted(&mut self, tb: &TextBox, scale: f32) -> (Buffer, f32) {
        let box_h = tb.text_rect.h * scale;
        let (mut buf, mut text_h) = self.layout(tb, scale, 1.0);
        if tb.fit == FitMode::ShrinkToFit {
            let mut k = 1.0;
            for _ in 0..30 {
                if text_h <= box_h {
                    break;
                }
                k *= 0.93;
                (buf, text_h) = self.layout(tb, scale, k);
            }
        }
        if tb.fit == FitMode::Fill && text_h > 0.0 {
            // Largest size whose wrapped text still fits the box height.
            let (mut lo, mut hi) = (0.05f32, 12.0f32);
            let box_w = tb.text_rect.w * scale + 0.5;
            for _ in 0..16 {
                let mid = (lo + hi) / 2.0;
                let (b, h) = self.layout(tb, scale, mid);
                // Must fit both ways: a long word can't wrap, so it may be too wide.
                let w = b.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
                if h <= box_h && w <= box_w { lo = mid } else { hi = mid }
            }
            (buf, text_h) = self.layout(tb, scale, lo);
        }
        (buf, text_h)
    }

    /// How a slide's words fit on a 1080p screen, laid out as the screens draw them:
    /// whether any words run past their box, and the smallest letter size in pixels.
    /// None when the slide has no words.
    pub fn words_fit(&mut self, scene: &Scene) -> Option<WordsFit> {
        let (_, scale) = slide_area(scene.width, scene.height, 1920, 1080);
        let mut out: Option<WordsFit> = None;
        for tb in scene.boxes.iter().filter(|tb| !tb.paragraphs.is_empty()) {
            let (buf, text_h) = self.fitted(tb, scale);
            let smallest = buf.layout_runs().flat_map(|r| r.glyphs.iter().map(|g| g.font_size)).fold(f32::INFINITY, f32::min);
            if !smallest.is_finite() {
                continue;
            }
            let cut_off = text_h > tb.text_rect.h * scale + 1.0;
            let f = out.get_or_insert(WordsFit { cut_off: false, smallest_px: f32::INFINITY });
            f.cut_off |= cut_off;
            f.smallest_px = f.smallest_px.min(smallest);
        }
        out
    }

    pub fn render_slide(&mut self, scene: &Scene, width: u32, height: u32) -> Image {
        self.trim_glyphs();
        let mut img = Image::new(width, height);
        let (area, scale) = slide_area(scene.width, scene.height, width, height);
        let to_px = |r: Rect| PxRect {
            x0: area.x0 + r.x * scale,
            y0: area.y0 + r.y * scale,
            x1: area.x0 + (r.x + r.w) * scale,
            y1: area.y0 + (r.y + r.h) * scale,
        };

        if let Some(bg) = &scene.background {
            img.fill(area, area, bg, 1.0, &mut self.images);
        }
        for tb in &scene.boxes {
            if let Some(fill) = &tb.fill {
                img.fill(to_px(tb.bounds), area, fill, tb.opacity, &mut self.images);
            }
            if tb.paragraphs.is_empty() {
                continue;
            }
            let box_h = tb.text_rect.h * scale;
            let (buf, text_h) = self.fitted(tb, scale);
            let tr = to_px(tb.text_rect);
            let dy = match tb.valign {
                VAlign::Top => 0.0,
                VAlign::Middle => (box_h - text_h) / 2.0,
                VAlign::Bottom => box_h - text_h,
            };
            let (bx, by) = (tr.x0.round() as i32, (tr.y0 + dy).round() as i32);
            let opacity = tb.opacity;
            let white = Color::rgb(255, 255, 255);
            for run in buf.layout_runs() {
                for glyph in run.glyphs {
                    // cosmic-text has no baseline shift, so raise/lower script glyphs here.
                    let shift = match glyph.metadata {
                        TAG_SUPER => -glyph.font_size * 0.6,
                        TAG_SUB => glyph.font_size * 0.3,
                        _ => 0.0,
                    };
                    let pg = glyph.physical((0.0, run.line_y + shift), 1.0);
                    let color = glyph.color_opt.unwrap_or(white);
                    self.cache.with_pixels(&mut self.fonts, pg.cache_key, color, |x, y, c| {
                        let a = c.a() as f32 / 255.0 * opacity;
                        let col = Rgba(c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0);
                        img.blend(bx + pg.x + x, by + pg.y + y, premul(col, a));
                    });
                }
            }
        }
        img
    }

    /// UI text: wraps to `rect`'s width, clips to `rect`. Returns the laid-out height.
    pub fn draw_text(&mut self, img: &mut Image, rect: PxRect, text: &str, size: f32, color: Rgba, bold: bool, align: Align) -> f32 {
        if rect.w() <= 0.0 || rect.h() <= 0.0 || text.is_empty() {
            return 0.0;
        }
        self.trim_glyphs();
        let mut buf = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.25));
        buf.set_size(Some(rect.w()), None);
        let attrs = Attrs::new()
            .family(Family::SansSerif)
            .weight(if bold { Weight::BOLD } else { Weight::NORMAL })
            .color(to_color(color));
        buf.set_rich_text([(text, attrs.clone())], &attrs, Shaping::Advanced, None);
        for line in buf.lines.iter_mut() {
            line.set_align(Some(match align {
                Align::Left => cosmic_text::Align::Left,
                Align::Center => cosmic_text::Align::Center,
                Align::Right => cosmic_text::Align::Right,
                Align::Justify => cosmic_text::Align::Justified,
            }));
        }
        buf.shape_until_scroll(&mut self.fonts, false);
        let (bx, by) = (rect.x0.round() as i32, rect.y0.round() as i32);
        let clip = rect;
        let mut height: f32 = 0.0;
        for run in buf.layout_runs() {
            height = height.max(run.line_top + run.line_height);
            for glyph in run.glyphs {
                let pg = glyph.physical((0.0, run.line_y), 1.0);
                let c = glyph.color_opt.unwrap_or(to_color(color));
                self.cache.with_pixels(&mut self.fonts, pg.cache_key, c, |x, y, c| {
                    let (px, py) = (bx + pg.x + x, by + pg.y + y);
                    if !clip.contains(px as f32, py as f32) {
                        return;
                    }
                    let col = Rgba(c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0);
                    img.blend(px, py, premul(col, c.a() as f32 / 255.0));
                });
            }
        }
        height
    }

    /// Single-line UI label: shortened with "…" to fit `rect`'s width.
    pub fn draw_label(&mut self, img: &mut Image, rect: PxRect, text: &str, size: f32, color: Rgba, bold: bool, align: Align) -> f32 {
        let text = text.replace('\n', " ");
        let fits = |r: &mut Renderer, t: &str| r.text_width(t, size, bold) <= rect.w();
        let mut shown = text.clone();
        if !fits(self, &shown) {
            let chars: Vec<char> = text.chars().collect();
            let (mut lo, mut hi) = (0usize, chars.len());
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                let cand: String = chars[..mid].iter().collect::<String>().trim_end().to_string() + "…";
                if fits(self, &cand) { lo = mid } else { hi = mid - 1 }
            }
            shown = chars[..lo].iter().collect::<String>().trim_end().to_string() + "…";
        }
        let layout = if align == Align::Left { PxRect { x1: rect.x1 + size, ..rect } } else { rect };
        self.draw_text(img, layout, &shown, size, color, bold, align)
    }

    /// Height `text` takes when wrapped to `width`.
    pub fn measure_text(&mut self, text: &str, size: f32, width: f32, bold: bool) -> f32 {
        let mut buf = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.25));
        buf.set_size(Some(width), None);
        let attrs = Attrs::new().family(Family::SansSerif).weight(if bold { Weight::BOLD } else { Weight::NORMAL });
        buf.set_rich_text([(text, attrs.clone())], &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.fonts, false);
        buf.layout_runs().map(|r| r.line_top + r.line_height).fold(0.0, f32::max)
    }

    /// Largest size ≤ `max` at which `text` fits in `w`×`h` (never below `min`).
    pub fn fit_text_size(&mut self, text: &str, w: f32, h: f32, max: f32, min: f32, bold: bool) -> f32 {
        let mut size = max;
        while size > min && self.measure_text(text, size, w, bold) > h {
            size *= 0.92;
        }
        size.max(min)
    }

    /// Width of `text` on one line.
    pub fn text_width(&mut self, text: &str, size: f32, bold: bool) -> f32 {
        let mut buf = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.25));
        buf.set_wrap(cosmic_text::Wrap::None);
        buf.set_size(None, None);
        let attrs = Attrs::new().family(Family::SansSerif).weight(if bold { Weight::BOLD } else { Weight::NORMAL });
        buf.set_rich_text([(text, attrs.clone())], &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.fonts, false);
        buf.layout_runs().map(|r| r.line_w).fold(0.0, f32::max)
    }

    /// Black output with an optional media frame (scaled into the slide area) and the slide layer on top.
    pub fn compose(
        &mut self,
        width: u32,
        height: u32,
        slide_w: f32,
        slide_h: f32,
        media: Option<(&Image, ScaleMode)>,
        slide_layer: Option<&Image>,
    ) -> Image {
        let mut out = Image::filled(width, height, 0xff00_0000);
        if let Some((frame, mode)) = media {
            let (area, _) = slide_area(slide_w, slide_h, width, height);
            let dst = fit_rect(frame.width as f32, frame.height as f32, area, mode);
            out.draw_image(frame, dst, area, 1.0);
        }
        if let Some(layer) = slide_layer {
            out.draw_over(layer);
        }
        out
    }

    /// Convenience: a still frame of a slide over optional media.
    pub fn render(&mut self, scene: &Scene, width: u32, height: u32, media: Option<(&Image, ScaleMode)>) -> Image {
        let layer = self.render_slide(scene, width, height);
        self.compose(width, height, scene.width, scene.height, media, Some(&layer))
    }
}

fn to_color(c: Rgba) -> Color {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::rgba(u(c.0), u(c.1), u(c.2), u(c.3))
}

#[cfg(test)]
mod tests {

    /// A 1080p slide with one 1600×200 words box of `lines` lines at 72 px.
    fn words_slide(lines: usize, fit: crate::scene::FitMode) -> crate::scene::Scene {
        use crate::rtf::{Paragraph, Run, Style};
        use crate::scene::{Rect, Scene, TextBox};
        let style = Style { font: "Helvetica".into(), size: 72.0, color: super::Rgba(1.0, 1.0, 1.0, 1.0), bold: false, italic: false, script: Default::default() };
        let paragraphs = (0..lines).map(|i| Paragraph { align: Default::default(), runs: vec![Run { text: format!("Line {i} of the words"), style: style.clone() }] }).collect();
        let r = Rect { x: 160.0, y: 800.0, w: 1600.0, h: 200.0 };
        Scene { width: 1920.0, height: 1080.0, background: None, boxes: vec![TextBox { bounds: r, text_rect: r, fill: None, opacity: 1.0, valign: Default::default(), fit, paragraphs, added: false }] }
    }

    #[test]
    fn words_fit_finds_cut_off_and_shrunk_words() {
        use crate::scene::FitMode;
        let mut r = super::Renderer::new();
        let one = r.words_fit(&words_slide(1, FitMode::None)).unwrap();
        assert!(!one.cut_off && (one.smallest_px - 72.0).abs() < 1.0, "{one:?}");
        let cut = r.words_fit(&words_slide(8, FitMode::None)).unwrap();
        assert!(cut.cut_off, "{cut:?}");
        let shrunk = r.words_fit(&words_slide(8, FitMode::ShrinkToFit)).unwrap();
        assert!(!shrunk.cut_off && shrunk.smallest_px < 28.0, "{shrunk:?}");
        assert_eq!(r.words_fit(&words_slide(0, FitMode::None)), None, "no words, nothing to check");
    }

    #[test]
    fn countdown_labels_stay_centered() {
        use super::*;
        let mut renderer = Renderer::new();
        for text in ["0:59", "1:11", "10:00"] {
            let mut image = Image::new(800, 160);
            renderer.draw_label(&mut image, PxRect::new(0.0, 0.0, 800.0, 150.0), text, 80.0, Rgba(1.0, 1.0, 1.0, 1.0), true, Align::Center);
            let xs: Vec<_> = image.pixels.iter().enumerate().filter(|(_, p)| **p != 0).map(|(i, _)| (i % 800) as i32).collect();
            let center = (xs.iter().min().unwrap() + xs.iter().max().unwrap()) as f32 / 2.0;
            assert!((center - 400.0).abs() < 8.0, "{text} center is {center}, expected 400");
        }
    }

    #[test]
    fn dissolve_eases_in_and_out() {
        use super::{Image, Transition};
        let (w, h) = (8u32, 2u32);
        let (black, white) = (Image::filled(w, h, 0xff00_0000), Image::filled(w, h, 0xffff_ffff));
        let at = |t: f32| {
            let mut out = Image::new(w, h);
            out.draw_transition(Some(&black), Some(&white), Transition::Dissolve, t);
            out.pixels[0] & 0xff
        };
        // A quarter of the way in, the new slide shows less than a quarter (slow start), and three quarters
        // of the way in, more than three quarters (slow finish).
        assert!(at(0.25) < 0x40, "{:x}", at(0.25));
        assert!(at(0.75) > 0xbf, "{:x}", at(0.75));
        assert!((0x7c..=0x83).contains(&at(0.5)));
    }

    #[test]
    fn transitions() {
        use super::{Image, Transition};
        let (w, h) = (200u32, 4u32);
        let white = Image::filled(w, h, 0xffff_ffff);
        let mut red = Image::filled(w, h, 0xffff_0000);
        // Words that are the same on both slides stay at full strength mid-dissolve.
        let mut out = Image::new(w, h);
        out.draw_transition(Some(&white), Some(&white), Transition::Dissolve, 0.5);
        assert_eq!(out.pixels[0], 0xffff_ffff);
        // Halfway through a dissolve: half of each.
        let mut out = Image::new(w, h);
        out.draw_transition(Some(&white), Some(&red), Transition::Dissolve, 0.5);
        let p = out.pixels[0];
        assert_eq!(p >> 24, 0xff);
        assert!((0x7c..=0x83).contains(&(p & 0xff)), "{p:08x}");
        // Fade through: nothing (clear) at the middle, so the words never overlap.
        let mut out = Image::new(w, h);
        out.draw_transition(Some(&white), Some(&red), Transition::FadeThrough, 0.5);
        assert!(out.pixels.iter().all(|p| *p == 0));
        // Wipe: the new slide on the left, the old one still on the right.
        let mut out = Image::new(w, h);
        out.draw_transition(Some(&white), Some(&red), Transition::Wipe, 0.5);
        assert_eq!(out.pixels[0], 0xffff_0000);
        assert_eq!(out.pixels[(w - 1) as usize], 0xffff_ffff);
        // Cut and the end: just the new slide; no old slide: the new one comes in.
        for (k, t) in [(Transition::Cut, 0.1), (Transition::Wipe, 1.0)] {
            let mut out = Image::new(w, h);
            out.draw_transition(Some(&white), Some(&red), k, t);
            assert!(out.pixels.iter().all(|p| *p == 0xffff_0000));
        }
        red.pixels.iter_mut().for_each(|p| *p = 0); // a cleared slide
        let mut out = Image::new(w, h);
        out.draw_transition(None, Some(&white), Transition::Dissolve, 0.0);
        assert!(out.pixels.iter().all(|p| *p == 0));
        // Names round-trip, and old presentations (no type) read as dissolve.
        for (t, _, _) in Transition::ALL {
            assert_eq!(Transition::from_name(t.name()), Some(t));
            assert_eq!(serde_json::to_string(&t).unwrap(), format!("\"{}\"", t.name()));
        }
        assert_eq!(Transition::default(), Transition::Dissolve);
    }

    #[test]
    fn every_transition_starts_on_the_old_slide_and_ends_on_the_new() {
        let (w, h) = (64, 36);
        let mut old = Image::new(w, h);
        old.pixels.iter_mut().for_each(|p| *p = 0xffff_0000);
        let mut new = Image::new(w, h);
        new.pixels.iter_mut().for_each(|p| *p = 0xff00_00ff);
        // Within one step per channel (scaling by 255/255 rounds down a step).
        let near = |p: u32, q: u32| (0..4).all(|c| ((p >> (c * 8)) & 0xff).abs_diff((q >> (c * 8)) & 0xff) <= 1);
        for (t, name, _) in Transition::ALL {
            if t == Transition::Cut {
                continue;
            }
            let mut out = Image::new(w, h);
            out.draw_transition(Some(&old), Some(&new), t, 0.0);
            assert!(out.pixels.iter().all(|p| near(*p, 0xffff_0000)), "{name} starts on the old slide");
            let mut out = Image::new(w, h);
            out.draw_transition(Some(&old), Some(&new), t, 1.0);
            assert!(out.pixels.iter().all(|p| *p == 0xff00_00ff), "{name} ends on the new slide");
            // Halfway, with a slide missing on either side: no panics, every pixel drawn or clear.
            for (a, b) in [(Some(&old), Some(&new)), (None, Some(&new)), (Some(&old), None)] {
                let mut out = Image::new(w, h);
                out.draw_transition(a, b, t, 0.5);
            }
        }
        let mut out = Image::new(w, h);
        out.draw_transition(Some(&old), Some(&new), Transition::Push, 0.5);
        assert_eq!(out.pixels[0], 0xffff_0000, "Push: the old slide is still on the left halfway");
        assert_eq!(out.pixels[(w - 1) as usize], 0xff00_00ff, "and the new one has come in on the right");
    }

    #[test]
    fn many_cores_draw_exactly_the_same_pixels() {
        use std::sync::atomic::Ordering;
        // Pseudo-random pictures (with see-through pixels) so every blend path is used.
        let mut seed = 0x1234_5678u32;
        let mut rnd = move || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed };
        let mut pic = |w: u32, h: u32| {
            let mut i = Image::new(w, h);
            for p in &mut i.pixels {
                let v = rnd();
                let a = if v & 3 == 0 { 0 } else { (v >> 24) | 0x40 };
                let c = |x: u32| ((x & 0xff) * a / 255) & 0xff;
                *p = a << 24 | c(v >> 16) << 16 | c(v >> 8) << 8 | c(v);
            }
            i
        };
        let (bg, src, top) = (pic(1920, 1080), pic(1280, 720), pic(1920, 1080));
        let draw = || {
            let mut a = bg.clone();
            let dst = PxRect::new(13.5, 7.25, 1700.0, 990.0);
            a.draw_image(&src, dst, PxRect::new(0.0, 0.0, 1920.0, 1080.0), 0.8);
            a.draw_over_opacity(&top, 0.37);
            a.draw_over(&top);
            a.pixels
        };
        PAR_MIN_PIXELS.store(usize::MAX, Ordering::Relaxed); // one core
        let one = draw();
        PAR_MIN_PIXELS.store(1, Ordering::Relaxed); // every core
        let many = draw();
        PAR_MIN_PIXELS.store(150_000, Ordering::Relaxed);
        assert!(one == many, "multi-core drawing changed some pixels");
    }

    #[test]
    fn big_pictures_are_stored_at_4k() {
        let small = super::fit_4k(Image::new(1920, 1080));
        assert_eq!((small.width, small.height), (1920, 1080));
        let big = super::fit_4k(Image::new(8000, 6000));
        assert_eq!((big.width, big.height), (2880, 2160));
    }

    use super::*;

    #[test]
    fn over_blends_premultiplied() {
        assert_eq!(over(0xff112233, 0xff000000), 0xff112233);
        assert_eq!(over(0x00000000, 0xff445566), 0xff445566);
        // 50% white over black ≈ mid grey, opaque.
        let p = over(0x80808080, 0xff000000);
        assert_eq!(p >> 24, 0xff);
        assert!(((p >> 16) & 0xff).abs_diff(0x80) <= 1);
    }

    #[test]
    fn fit_modes() {
        let area = PxRect { x0: 0.0, y0: 0.0, x1: 1920.0, y1: 1080.0 };
        // 4:3 picture: pillarboxed when fit, cropped when filled.
        let fit = fit_rect(800.0, 600.0, area, ScaleMode::Fit);
        assert_eq!((fit.w(), fit.h()), (1440.0, 1080.0));
        let fill = fit_rect(800.0, 600.0, area, ScaleMode::Fill);
        assert_eq!((fill.w(), fill.h()), (1920.0, 1440.0));
        assert_eq!(fit_rect(800.0, 600.0, area, ScaleMode::Stretch), area);
    }

    #[test]
    fn image_scales_opaque() {
        let src = Image::filled(2, 2, 0xffff0000);
        let mut dst = Image::filled(10, 10, 0xff000000);
        let b = dst.bounds();
        dst.draw_image(&src, b, b, 1.0);
        assert!(dst.pixels.iter().all(|&p| p == 0xffff0000));
    }

    #[test]
    fn linear_gradient_runs_left_to_right() {
        let g = Gradient {
            kind: GradientKind::Linear,
            angle: 0.0,
            stops: vec![(0.0, Rgba(0.0, 0.0, 0.0, 1.0)), (1.0, Rgba(1.0, 1.0, 1.0, 1.0))],
        };
        let mut img = Image::new(100, 1);
        let b = img.bounds();
        img.fill(b, b, &Paint::Gradient(g), 1.0, &mut ImageCache::default());
        let red = |x: usize| (img.pixels[x] >> 16) & 0xff;
        assert!(red(0) < 10 && red(99) > 245 && red(50).abs_diff(128) < 6);
    }
}
