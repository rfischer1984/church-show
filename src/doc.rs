//! Church Show's own presentation format, **.bcog**: gzip-compressed JSON.
//!
//! ```text
//! { "format": "bcog", "version": 1, "id", "name", "size": {"w","h"},
//!   "background": Fill?, "transition": seconds?, "groups": [{"id","name","color"}],
//!   "slides": [{ "id", "group", "label", "background": Fill?, "media": Media?,
//!                "transition", "notes", "boxes": [Box] }] }
//! Box  = { "id","name","x","y","w","h","margins":[l,t,r,b],"valign","fit",
//!          "fill": Fill?, "opacity", "style": Style, "paragraphs": [{"align","runs":[Run]}] }
//! Run  = { "text", "font","size","color","bold","italic","script" }
//! Fill = {"type":"color","color"} | {"type":"gradient","kind","angle","stops":[[pos,color]]}
//!      | {"type":"image","path","scale"}
//! ```
//! Colors are "#rrggbb" (or "#rrggbbaa").

use crate::media::{EndBehavior, MediaKind, MediaRef, ScaleMode};
use crate::rtf::{Align, Paragraph, Rgba, Run as RtfRun, Script, Style as RtfStyle};
use crate::scene::{FitMode, Gradient, GradientKind, Paint, Rect, Scene, TextBox, VAlign};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const EXT: &str = "bcog";
pub fn is_native_path(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(EXT))
}
pub const VERSION: u32 = 1;

// ------------------------------------------------------------------ model

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Doc {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub name: String,
    pub size: Size,
    #[serde(default)]
    pub background: Option<Fill>,
    #[serde(default)]
    pub transition: Option<f32>,
    /// How slides change (when a slide doesn't say): None = dissolve.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::render::lenient_transition")]
    pub effect: Option<crate::render::Transition>,
    #[serde(default)]
    pub groups: Vec<Group>,
    #[serde(default)]
    pub slides: Vec<Slide>,
    /// Fields from a newer Church Show, kept as they are (so saving or syncing here doesn't drop them).
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Slide {
    pub id: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub background: Option<Fill>,
    #[serde(default)]
    pub media: Option<Media>,
    #[serde(default)]
    pub transition: Option<f32>,
    /// How this slide comes in (None = the presentation's).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::render::lenient_transition")]
    pub effect: Option<crate::render::Transition>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub boxes: Vec<TBox>,
    /// Fields from a newer Church Show, kept as they are (so saving or syncing here doesn't drop them).
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Media {
    pub path: String,
    /// "image" | "video" | "audio"
    pub kind: String,
    /// "fit" | "fill" | "stretch"
    #[serde(default = "fit")]
    pub scale: String,
    /// "stop" | "clear" | "loop"
    #[serde(default = "stop")]
    pub end: String,
    #[serde(default)]
    pub poster: f64,
    #[serde(default)]
    pub transition: Option<f32>,
}
fn fit() -> String {
    "fit".into()
}
fn stop() -> String {
    "stop".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TBox {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// left, top, right, bottom
    #[serde(default)]
    pub margins: [f32; 4],
    /// "top" | "middle" | "bottom"
    #[serde(default = "middle")]
    pub valign: String,
    /// "none" | "shrink" | "fill"
    #[serde(default = "none")]
    pub fit: String,
    #[serde(default)]
    pub fill: Option<Fill>,
    #[serde(default = "one")]
    pub opacity: f32,
    /// Look for new text typed into the box.
    pub style: Style,
    /// Paragraph alignment for new text.
    #[serde(default = "center")]
    pub align: String,
    #[serde(default)]
    pub paragraphs: Vec<Para>,
    /// In a template: "body" (gets the words) or "reference" (gets the Bible
    /// reference); empty = decided automatically.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// Added in Edit to an item in a service: a section's, lane's or Main's template leaves it where it is, as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
}
/// Resizes a box (place, margins and text) by kx × ky; text by the smaller one.
fn scale_box(b: &mut TBox, kx: f32, ky: f32) {
    (b.x, b.y, b.w, b.h) = (b.x * kx, b.y * ky, b.w * kx, b.h * ky);
    let [l, t, r, bm] = b.margins;
    b.margins = [l * kx, t * ky, r * kx, bm * ky];
    let k = kx.min(ky);
    b.style.size *= k;
    for r in b.paragraphs.iter_mut().flat_map(|p| p.runs.iter_mut()) {
        r.style.size *= k;
    }
}
fn middle() -> String {
    "middle".into()
}
fn none() -> String {
    "none".into()
}
fn center() -> String {
    "center".into()
}
fn one() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Style {
    pub font: String,
    pub size: f32,
    pub color: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// "normal" | "super" | "sub"
    #[serde(default = "normal", skip_serializing_if = "is_normal")]
    pub script: String,
}
fn normal() -> String {
    "normal".into()
}
fn is_normal(s: &String) -> bool {
    s == "normal"
}

impl Default for Style {
    fn default() -> Self {
        Style { font: "Helvetica Neue".into(), size: 72.0, color: "#ffffff".into(), bold: false, italic: false, script: normal() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Para {
    #[serde(default = "center")]
    pub align: String,
    #[serde(default)]
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Run {
    pub text: String,
    #[serde(flatten)]
    pub style: Style,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Fill {
    Color { color: String },
    Gradient { kind: String, angle: f32, stops: Vec<(f32, String)> },
    Image { path: String, #[serde(default = "fit")] scale: String },
}

// ------------------------------------------------------------------ helpers

pub fn new_id() -> String {
    crate::edit::new_uuid()
}

pub fn hex(c: Rgba) -> String {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if c.3 < 0.999 {
        format!("#{:02x}{:02x}{:02x}{:02x}", u(c.0), u(c.1), u(c.2), u(c.3))
    } else {
        format!("#{:02x}{:02x}{:02x}", u(c.0), u(c.1), u(c.2))
    }
}

pub fn rgba(s: &str) -> Rgba {
    let h = s.trim().trim_start_matches('#');
    let v = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255) as f32 / 255.0;
    match h.len() {
        8 => Rgba(v(0), v(2), v(4), v(6)),
        6 => Rgba(v(0), v(2), v(4), 1.0),
        _ => Rgba::WHITE,
    }
}

fn align_name(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "justify",
    }
}

fn align_of(s: &str) -> Align {
    match s {
        "left" => Align::Left,
        "right" => Align::Right,
        "justify" => Align::Justify,
        _ => Align::Center,
    }
}

fn scale_of(s: &str) -> ScaleMode {
    match s {
        "fill" => ScaleMode::Fill,
        "stretch" => ScaleMode::Stretch,
        _ => ScaleMode::Fit,
    }
}

pub fn kind_name(k: MediaKind) -> &'static str {
    match k {
        MediaKind::Image => "image",
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
    }
}

pub fn kind_of(s: &str) -> MediaKind {
    match s {
        "video" => MediaKind::Video,
        "audio" => MediaKind::Audio,
        _ => MediaKind::Image,
    }
}

impl From<&RtfStyle> for Style {
    fn from(s: &RtfStyle) -> Self {
        Style {
            font: s.font.clone(),
            size: s.size,
            color: hex(s.color),
            bold: s.bold,
            italic: s.italic,
            script: match s.script {
                Script::Normal => "normal",
                Script::Super => "super",
                Script::Sub => "sub",
            }
            .into(),
        }
    }
}

impl Style {
    pub fn to_rtf(&self) -> RtfStyle {
        RtfStyle {
            font: self.font.clone(),
            size: self.size,
            color: rgba(&self.color),
            bold: self.bold,
            italic: self.italic,
            script: match self.script.as_str() {
                "super" => Script::Super,
                "sub" => Script::Sub,
                _ => Script::Normal,
            },
        }
    }
}

pub fn para_from_rtf(p: &Paragraph) -> Para {
    Para { align: align_name(p.align).into(), runs: p.runs.iter().map(|r| Run { text: r.text.clone(), style: Style::from(&r.style) }).collect() }
}

impl Para {
    pub fn to_rtf(&self) -> Paragraph {
        Paragraph { align: align_of(&self.align), runs: self.runs.iter().map(|r| RtfRun { text: r.text.clone(), style: r.style.to_rtf() }).collect() }
    }
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
    /// `text` with a space after a raised verse number (see `rtf::Paragraph::display_text`).
    pub fn display_text(&self) -> String {
        self.to_rtf().display_text()
    }
}

impl Fill {
    pub fn to_paint(&self) -> Paint {
        match self {
            Fill::Color { color } => Paint::Color(rgba(color)),
            Fill::Gradient { kind, angle, stops } => Paint::Gradient(Gradient {
                kind: if kind == "radial" { GradientKind::Radial } else { GradientKind::Linear },
                angle: *angle,
                stops: stops.iter().map(|(p, c)| (*p, rgba(c))).collect(),
            }),
            Fill::Image { path, scale } => Paint::Image { path: PathBuf::from(path), scale: scale_of(scale) },
        }
    }
    pub fn color_hex(&self) -> Option<&str> {
        match self {
            Fill::Color { color } => Some(color),
            _ => None,
        }
    }
}

impl TBox {
    pub fn text(&self) -> String {
        self.paragraphs.iter().map(|p| p.text()).collect::<Vec<_>>().join("\n")
    }

    /// `text` for showing as plain words (see `Paragraph::display_text`).
    pub fn display_text(&self) -> String {
        self.paragraphs.iter().map(|p| p.display_text()).collect::<Vec<_>>().join("\n")
    }

    fn to_scene_box(&self) -> TextBox {
        let [l, t, r, b] = self.margins;
        TextBox {
            bounds: Rect { x: self.x, y: self.y, w: self.w, h: self.h },
            text_rect: Rect { x: self.x + l, y: self.y + t, w: (self.w - l - r).max(1.0), h: (self.h - t - b).max(1.0) },
            fill: self.fill.as_ref().map(|f| f.to_paint()),
            opacity: self.opacity,
            valign: match self.valign.as_str() {
                "top" => VAlign::Top,
                "bottom" => VAlign::Bottom,
                _ => VAlign::Middle,
            },
            fit: match self.fit.as_str() {
                "shrink" => FitMode::ShrinkToFit,
                "fill" => FitMode::Fill,
                _ => FitMode::None,
            },
            paragraphs: self.paragraphs.iter().map(|p| p.to_rtf()).collect(),
            added: self.added,
        }
    }

    /// A new, empty text box.
    pub fn new(name: &str, x: f32, y: f32, w: f32, h: f32, style: Style, align: &str) -> TBox {
        TBox {
            id: new_id(),
            name: name.into(),
            x,
            y,
            w,
            h,
            margins: [0.0; 4],
            valign: "middle".into(),
            fit: "none".into(),
            fill: None,
            opacity: 1.0,
            style,
            align: align.into(),
            paragraphs: vec![],
            role: String::new(),
            added: false,
        }
    }
}

impl TBox {
    /// A picture box: filled with an image and holding no words. (A text box with an
    /// image behind its text, as some imported slides have, is still a text box.)
    pub fn is_picture(&self) -> bool {
        matches!(self.fill, Some(Fill::Image { .. })) && self.text().trim().is_empty()
    }
}

impl Slide {
    pub fn text(&self) -> String {
        self.boxes.iter().map(|b| b.text()).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// `text` for showing as plain words: a raised verse number is kept apart from the word after it.
    pub fn display_text(&self) -> String {
        self.boxes.iter().map(|b| b.display_text()).filter(|t| !t.trim().is_empty()).collect::<Vec<_>>().join("\n")
    }

    pub fn media_ref(&self) -> Option<MediaRef> {
        let m = self.media.as_ref()?;
        let path = PathBuf::from(&m.path);
        Some(MediaRef {
            path: path.exists().then_some(path),
            original: m.path.clone(),
            kind: kind_of(&m.kind),
            scale: scale_of(&m.scale),
            end: match m.end.as_str() {
                "clear" => EndBehavior::Clear,
                "loop" => EndBehavior::Loop,
                _ => EndBehavior::Stop,
            },
            poster_time: m.poster,
            transition: m.transition,
        })
    }

    pub fn blank(size: Size) -> Slide {
        let _ = size;
        Slide { id: new_id(), group: None, label: String::new(), background: None, media: None, transition: None, effect: None, notes: String::new(), boxes: vec![], extra: Default::default() }
    }
}

impl Doc {
    /// Takes the slides of `docs`, in order, with their groups. A slide keeps the look its own presentation gave it.
    pub fn join_slides(&mut self, docs: Vec<Doc>) {
        let (background, transition, effect) = (self.background.clone(), self.transition, self.effect);
        self.slides.clear();
        for d in docs {
            for g in d.groups.into_iter().filter(|g| !crate::library::is_service_clip_group(g)) {
                if !self.groups.iter().any(|x| x.id == g.id) {
                    self.groups.push(g);
                }
            }
            for mut s in d.slides {
                if d.background != background {
                    s.background = s.background.or_else(|| d.background.clone());
                }
                if d.transition != transition {
                    s.transition = s.transition.or(d.transition);
                }
                if d.effect != effect {
                    s.effect = s.effect.or(d.effect);
                }
                if self.slides.iter().any(|x| x.id == s.id) {
                    s.id = new_id();
                }
                self.slides.push(s);
            }
        }
    }

    pub fn new(name: &str) -> Doc {
        Doc {
            format: EXT.into(),
            version: VERSION,
            id: new_id(),
            name: name.into(),
            size: Size { w: 1920.0, h: 1080.0 },
            background: None,
            transition: None,
            effect: None,
            groups: vec![],
            slides: vec![],
            extra: Default::default(),
        }
    }

    pub fn group(&self, id: &Option<String>) -> Option<&Group> {
        id.as_ref().and_then(|g| self.groups.iter().find(|x| &x.id == g))
    }

    /// How a slide looks, for the renderer.
    pub fn scene(&self, s: &Slide) -> Scene {
        Scene {
            width: self.size.w,
            height: self.size.h,
            background: s.background.as_ref().or(self.background.as_ref()).map(|f| f.to_paint()),
            boxes: s.boxes.iter().map(|b| b.to_scene_box()).filter(|b| !b.paragraphs.is_empty() || b.fill.is_some()).collect(),
        }
    }

    /// Visits the paths used by this presentation, including its default background.
    pub fn try_map_media_paths(&mut self, mut map: impl FnMut(&mut String) -> anyhow::Result<()>) -> anyhow::Result<()> {
        fn visit_fill(fill: &mut Option<Fill>, map: &mut impl FnMut(&mut String) -> anyhow::Result<()>) -> anyhow::Result<()> {
            if let Some(Fill::Image { path, .. }) = fill {
                map(path)?;
            }
            Ok(())
        }
        visit_fill(&mut self.background, &mut map)?;
        for slide in &mut self.slides {
            if let Some(media) = &mut slide.media {
                map(&mut media.path)?;
            }
            visit_fill(&mut slide.background, &mut map)?;
            for shape in &mut slide.boxes {
                visit_fill(&mut shape.fill, &mut map)?;
            }
        }
        Ok(())
    }

    // -------------------------------------------------------------- files

    pub fn load(path: &Path) -> anyhow::Result<Doc> {
        Self::from_bytes(&crate::safewrite::read(path)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> anyhow::Result<Doc> {
        let json = if bytes.starts_with(&[0x1f, 0x8b]) {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(bytes).take(256 << 20).read_to_end(&mut out)?;
            out
        } else {
            bytes.to_vec()
        };
        // Links into the folders renamed from OpenPresenter point at the new names.
        let fixed = std::str::from_utf8(&json).ok().and_then(|t| match crate::platform::update_old_paths(t) {
            std::borrow::Cow::Owned(f) => Some(f.into_bytes()),
            std::borrow::Cow::Borrowed(_) => None,
        });
        let json = fixed.unwrap_or(json);
        let mut d: Doc = serde_json::from_slice(&json)?;
        // A broken or hostile slide size would make enormous pictures; fall back to 1080p.
        let ok = |v: f32| v.is_finite() && (16.0..=16384.0).contains(&v);
        if !ok(d.size.w) || !ok(d.size.h) || d.size.w / d.size.h > 16.0 || d.size.h / d.size.w > 16.0 {
            d.size = Size { w: 1920.0, h: 1080.0 };
        }
        anyhow::ensure!(d.format == EXT, "not a Church Show presentation");
        anyhow::ensure!(d.version <= VERSION, "made by a newer Church Show (format {}); please update", d.version);
        Ok(d)
    }

    pub fn to_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(&serde_json::to_vec(self)?)?;
        Ok(e.finish()?)
    }

    /// Writes atomically (temp file + rename).
    pub fn write_to(&self, path: &Path) -> anyhow::Result<()> {
        crate::safewrite::write_kept(path, &self.to_bytes()?)?;
        Ok(())
    }
}

// ------------------------------------------------------------------ editing

/// A slide as the editor sees it.
#[derive(Debug, Clone, Serialize)]
pub struct EditView {
    pub cue: String,
    pub width: f32,
    pub height: f32,
    pub background: Option<String>,
    pub group: String,
    pub group_index: usize,
    pub label: String,
    pub texts: Vec<EditText>,
    pub notes: String,
    pub media: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EditText {
    pub element: usize,
    pub name: String,
    pub text: String,
    pub frame: crate::edit::Frame,
    pub look: crate::edit::TextLook,
    pub margins: [f32; 4],
    pub fill: Option<Fill>,
    pub role: String,
}

fn look_of_box(b: &TBox) -> crate::edit::TextLook {
    let first = b.paragraphs.iter().flat_map(|p| &p.runs).find(|r| r.style.script == "normal");
    let st = first.map(|r| r.style.clone()).unwrap_or_else(|| b.style.clone());
    crate::edit::TextLook {
        font: st.font,
        size: st.size,
        color: st.color.chars().take(7).collect(),
        bold: st.bold,
        italic: st.italic,
        align: b.paragraphs.first().map(|p| p.align.clone()).unwrap_or_else(|| b.align.clone()),
        valign: b.valign.clone(),
        autosize: b.fit == "fill",
    }
}

impl Doc {
    fn slide_mut(&mut self, id: &str) -> anyhow::Result<&mut Slide> {
        self.slides.iter_mut().find(|s| s.id == id).ok_or_else(|| anyhow::anyhow!("no slide {id}"))
    }

    fn box_mut(&mut self, id: &str, i: usize) -> anyhow::Result<&mut TBox> {
        self.slide_mut(id)?.boxes.get_mut(i).ok_or_else(|| anyhow::anyhow!("no text box {i}"))
    }

    /// Group index for the editor's headers (consecutive slides of a group share it).
    pub fn edit_view(&self) -> (Vec<serde_json::Value>, Vec<EditView>) {
        let mut groups: Vec<serde_json::Value> = Vec::new();
        let mut views = Vec::new();
        let mut last: Option<Option<String>> = None;
        for s in &self.slides {
            if last.as_ref() != Some(&s.group) {
                let g = self.group(&s.group);
                groups.push(serde_json::json!({ "name": g.map(|g| g.name.clone()).unwrap_or_default(), "color": g.and_then(|g| g.color.clone()) }));
                last = Some(s.group.clone());
            }
            views.push(EditView {
                cue: s.id.clone(),
                width: self.size.w,
                height: self.size.h,
                background: s.background.as_ref().and_then(|f| f.color_hex()).map(|c| c.chars().take(7).collect()),
                group: self.group(&s.group).map(|g| g.name.clone()).unwrap_or_default(),
                group_index: groups.len() - 1,
                label: s.label.clone(),
                texts: s
                    .boxes
                    .iter()
                    .enumerate()
                    .map(|(i, b)| EditText {
                        margins: b.margins,
                        fill: b.fill.clone(),
                        role: b.role.clone(),
                        element: i,
                        name: b.name.clone(),
                        text: b.text(),
                        frame: crate::edit::Frame { x: b.x as f64, y: b.y as f64, w: b.w as f64, h: b.h as f64 },
                        look: look_of_box(b),
                    })
                    .collect(),
                notes: s.notes.clone(),
                media: s.media.as_ref().map(|m| m.path.clone()),
            });
        }
        (groups, views)
    }

    /// Replaces a box's text. Unchanged lines keep their exact styling; changed
    /// lines take their paragraph's look, keeping a leading raised verse number.
    pub fn set_text(&mut self, slide: &str, i: usize, text: &str) -> anyhow::Result<()> {
        let b = self.box_mut(slide, i)?;
        let old = std::mem::take(&mut b.paragraphs);
        if text.is_empty() {
            return Ok(());
        }
        for (k, line) in text.split('\n').enumerate() {
            if let Some(p) = old.get(k).filter(|p| p.text() == line) {
                b.paragraphs.push(p.clone());
                continue;
            }
            let tpl = old.get(k).or(old.last());
            let base = tpl
                .and_then(|p| p.runs.iter().find(|r| r.style.script == "normal").or(p.runs.first()))
                .map(|r| Style { script: normal(), ..r.style.clone() })
                .unwrap_or_else(|| b.style.clone());
            let align = tpl.map(|p| p.align.clone()).unwrap_or_else(|| b.align.clone());
            let mut runs = Vec::new();
            // Keep "16For God…" with a raised 16 when the original line started that way.
            if let Some(sup) = tpl.and_then(|p| p.runs.first()).filter(|r| r.style.script == "super") {
                let digits: String = line.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty() && sup.text.trim().chars().all(|c| c.is_ascii_digit()) {
                    runs.push(Run { text: digits.clone(), style: sup.style.clone() });
                    let rest = &line[digits.len()..];
                    if !rest.is_empty() {
                        runs.push(Run { text: rest.into(), style: base.clone() });
                    }
                    b.paragraphs.push(Para { align, runs });
                    continue;
                }
            }
            runs.push(Run { text: line.into(), style: base });
            b.paragraphs.push(Para { align, runs });
        }
        Ok(())
    }

    pub fn set_notes(&mut self, slide: &str, text: &str) -> anyhow::Result<()> {
        self.slide_mut(slide)?.notes = text.into();
        Ok(())
    }

    pub fn set_look(&mut self, slide: &str, i: usize, look: &crate::edit::TextLook) -> anyhow::Result<()> {
        anyhow::ensure!(look.size > 0.0 && look.size <= 1000.0, "font size out of range");
        anyhow::ensure!(crate::edit::parse_hex(&look.color).is_some(), "bad color {}", look.color);
        let b = self.box_mut(slide, i)?;
        apply_look(b, look);
        Ok(())
    }

    pub fn set_frame(&mut self, slide: &str, i: usize, f: crate::edit::Frame) -> anyhow::Result<()> {
        anyhow::ensure!(f.w >= 1.0 && f.h >= 1.0 && f.x.is_finite() && f.y.is_finite(), "bad frame");
        let b = self.box_mut(slide, i)?;
        (b.x, b.y, b.w, b.h) = (f.x as f32, f.y as f32, f.w as f32, f.h as f32);
        Ok(())
    }

    /// Optional fill for just the selected text box; None is transparent.
    pub fn set_box_fill(&mut self, slide: &str, element: usize, color: Option<&str>) -> anyhow::Result<()> {
        if let Some(c) = color { anyhow::ensure!(crate::edit::parse_hex(c).is_some(), "bad color {c}"); }
        self.box_mut(slide, element)?.fill = color.map(|c| Fill::Color { color:c.into() });
        Ok(())
    }

    /// Adds a picture box (a box filled with the image, no text), centered and sized to
    /// the picture's shape within 60% of the slide. Returns its element index.
    pub fn add_picture(&mut self, slide: &str, path: &Path) -> anyhow::Result<usize> {
        let (iw, ih) = image::image_dimensions(path).map_err(|e| anyhow::anyhow!("Can't read that picture: {e}"))?;
        let (sw, sh) = (self.size.w, self.size.h);
        let k = (sw * 0.6 / iw.max(1) as f32).min(sh * 0.6 / ih.max(1) as f32);
        let (w, h) = ((iw as f32 * k).round().max(1.0), (ih as f32 * k).round().max(1.0));
        let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Picture".into());
        let mut b = TBox::new(&name, ((sw - w) / 2.0).round(), ((sh - h) / 2.0).round(), w, h, Style::default(), "center");
        b.fill = Some(Fill::Image { path: path.display().to_string(), scale: "fit".into() });
        let s = self.slide_mut(slide)?;
        s.boxes.push(b);
        Ok(s.boxes.len() - 1)
    }

    /// Replaces a picture box's image, keeping its place and size.
    pub fn set_picture(&mut self, slide: &str, element: usize, path: &Path) -> anyhow::Result<()> {
        image::image_dimensions(path).map_err(|e| anyhow::anyhow!("Can't read that picture: {e}"))?;
        let b = self.box_mut(slide, element)?;
        let scale = match &b.fill { Some(Fill::Image { scale, .. }) => scale.clone(), _ => anyhow::bail!("not a picture") };
        b.fill = Some(Fill::Image { path: path.display().to_string(), scale });
        if let Some(n) = path.file_stem() { b.name = n.to_string_lossy().into_owned(); }
        Ok(())
    }

    /// "fit" (whole picture), "fill" (cover the box) or "stretch".
    pub fn set_picture_scale(&mut self, slide: &str, element: usize, scale: &str) -> anyhow::Result<()> {
        anyhow::ensure!(["fit", "fill", "stretch"].contains(&scale), "bad scale {scale}");
        match &mut self.box_mut(slide, element)?.fill {
            Some(Fill::Image { scale: s, .. }) => { *s = scale.into(); Ok(()) }
            _ => anyhow::bail!("not a picture"),
        }
    }

    pub fn set_background(&mut self, slide: &str, color: Option<&str>) -> anyhow::Result<()> {
        if let Some(c) = color {
            anyhow::ensure!(crate::edit::parse_hex(c).is_some(), "bad color {c}");
        }
        self.slide_mut(slide)?.background = color.map(|c| Fill::Color { color: c.into() });
        Ok(())
    }

    /// Copies one slide's look (background and each text box's frame and style, by
    /// order) to every other slide; each keeps its own words. Returns slides changed.
    pub fn apply_to_all(&mut self, slide: &str) -> anyhow::Result<usize> {
        let src = self.slides.iter().find(|s| s.id == slide).cloned().ok_or_else(|| anyhow::anyhow!("no slide {slide}"))?;
        let texts: Vec<&TBox> = src.boxes.iter().filter(|b| !b.is_picture()).collect();
        let mut changed = 0;
        for s in self.slides.iter_mut().filter(|s| s.id != slide) {
            let before = s.clone();
            s.background = src.background.clone();
            // Text boxes take the look of the matching text box (first to first, …),
            // updated in place. Pictures are left alone on every slide.
            for (k, b) in s.boxes.iter_mut().filter(|b| !b.is_picture()).enumerate() {
                let Some(sb) = texts.get(k).or(texts.last()) else { break };
                (b.x, b.y, b.w, b.h, b.margins) = (sb.x, sb.y, sb.w, sb.h, sb.margins);
                b.fill = sb.fill.clone();
                apply_look(b, &look_of_box(sb));
                b.fit = sb.fit.clone();
            }
            if *s != before {
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// One box as stored, for copying.
    pub fn get_box(&self, slide: &str, element: usize) -> anyhow::Result<TBox> {
        let s = self.slides.iter().find(|s| s.id == slide).ok_or_else(|| anyhow::anyhow!("no slide {slide}"))?;
        s.boxes.get(element).cloned().ok_or_else(|| anyhow::anyhow!("no such box"))
    }

    /// Pastes a copied box on top of the slide. From a different slide size it's scaled
    /// to fit the same spot; where an identical box already sits, it's nudged so both
    /// show. Returns its element index.
    pub fn paste_box(&mut self, slide: &str, mut b: TBox, from: Option<Size>) -> anyhow::Result<usize> {
        let size = self.size;
        if let Some(f) = from.filter(|f| f.w > 0.0 && f.h > 0.0 && (f.w != size.w || f.h != size.h)) {
            scale_box(&mut b, size.w / f.w, size.h / f.h);
        }
        b.id = new_id();
        let s = self.slide_mut(slide)?;
        let step = (size.w.min(size.h) * 0.03).round().max(1.0);
        for _ in 0..50 {
            if !s.boxes.iter().any(|o| (o.x - b.x).abs() < 0.5 && (o.y - b.y).abs() < 0.5 && (o.w - b.w).abs() < 0.5 && (o.h - b.h).abs() < 0.5) {
                break;
            }
            // Down and right, or up and left when that would leave the slide.
            let nudge = |v: f32, room: f32| if v + step <= room { v + step } else { (v - step).max(0.0) };
            b.x = nudge(b.x, (size.w - b.w).max(0.0));
            b.y = nudge(b.y, (size.h - b.h).max(0.0));
        }
        s.boxes.push(b);
        Ok(s.boxes.len() - 1)
    }

    /// How slide `slide` comes in: `kind` "cut", "dissolve", "fade" or "wipe", or
    /// "" for the presentation's default. A dissolve, fade or wipe with no time of
    /// its own takes `seconds` (or keeps the slide's).
    pub fn set_transition(&mut self, slide: &str, kind: &str, seconds: Option<f32>) -> anyhow::Result<()> {
        let s = self.slide_mut(slide)?;
        if kind.is_empty() {
            s.effect = None;
            s.transition = None;
            return Ok(());
        }
        let t = crate::render::Transition::from_name(kind).ok_or_else(|| anyhow::anyhow!("unknown transition {kind:?}"))?;
        s.effect = Some(t);
        s.transition = Some(match t {
            crate::render::Transition::Cut => 0.0,
            _ => seconds.filter(|v| v.is_finite() && *v > 0.0 && *v <= 10.0).or(s.transition.filter(|v| *v > 0.0)).unwrap_or(0.5),
        });
        Ok(())
    }

    /// Copies every slide of `other` into this presentation, after slide `after`
    /// (or at the end), resized to this presentation's size. Groups are matched by
    /// name (or added); a slide without its own background keeps `other`'s.
    /// Returns the new slides' ids.
    pub fn insert_slides_from(&mut self, other: &Doc, after: Option<&str>) -> anyhow::Result<Vec<String>> {
        let mut at = match after.filter(|a| !a.is_empty()) {
            Some(a) => self.slides.iter().position(|s| s.id == a).ok_or_else(|| anyhow::anyhow!("no slide {a}"))? + 1,
            None => self.slides.len(),
        };
        let (from, size) = (other.size, self.size);
        let scaled = from.w > 0.0 && from.h > 0.0 && (from.w != size.w || from.h != size.h);
        let mut ids = Vec::new();
        for s in &other.slides {
            let mut s = s.clone();
            s.id = new_id();
            s.group = match s.group.as_ref().and_then(|g| other.group(&Some(g.clone()))) {
                Some(g) => Some(match self.groups.iter().find(|x| x.name == g.name) {
                    Some(x) => x.id.clone(),
                    None => {
                        let id = new_id();
                        self.groups.push(Group { id: id.clone(), name: g.name.clone(), color: g.color.clone() });
                        id
                    }
                }),
                None => None,
            };
            // Looks as it did in its own presentation (whose default is black), not
            // like this presentation's background.
            if s.background.is_none() {
                s.background = Some(other.background.clone().unwrap_or(Fill::Color { color: "#000000".into() }));
            }
            for b in &mut s.boxes {
                b.id = new_id();
                if scaled {
                    scale_box(b, size.w / from.w, size.h / from.h);
                }
            }
            if s.transition.is_none() {
                s.transition = other.transition;
            }
            ids.push(s.id.clone());
            self.slides.insert(at, s);
            at += 1;
        }
        Ok(ids)
    }

    /// A copy of a box, just in front of everything, nudged so both show.
    pub fn duplicate_box(&mut self, slide: &str, element: usize) -> anyhow::Result<usize> {
        let b = self.get_box(slide, element)?;
        self.paste_box(slide, b, None)
    }

    /// Moves a box in front of ("front") or behind ("back") everything else on its
    /// slide. Returns its new element index.
    /// Marks a text box as a template's "body" or "reference" ("" = automatic).
    /// Only one box per slide has each role.
    pub fn set_role(&mut self, slide: &str, element: usize, role: &str) -> anyhow::Result<()> {
        anyhow::ensure!(matches!(role, "" | "body" | "reference"), "unknown role {role:?}");
        let s = self.slide_mut(slide)?;
        anyhow::ensure!(element < s.boxes.len(), "no such box");
        anyhow::ensure!(role.is_empty() || !s.boxes[element].is_picture(), "pictures can't hold words");
        for (i, b) in s.boxes.iter_mut().enumerate() {
            if i == element {
                b.role = role.into();
            } else if !role.is_empty() && b.role == role {
                b.role.clear();
            }
        }
        Ok(())
    }

    pub fn order_box(&mut self, slide: &str, element: usize, to: &str) -> anyhow::Result<usize> {
        let s = self.slide_mut(slide)?;
        anyhow::ensure!(element < s.boxes.len(), "no such box");
        let b = s.boxes.remove(element);
        let i = if to == "back" { 0 } else { s.boxes.len() };
        s.boxes.insert(i, b);
        Ok(i)
    }

    pub fn duplicate(&mut self, slide: &str) -> anyhow::Result<String> {
        let i = self.slides.iter().position(|s| s.id == slide).ok_or_else(|| anyhow::anyhow!("no slide {slide}"))?;
        let mut copy = self.slides[i].clone();
        copy.id = new_id();
        for b in &mut copy.boxes {
            b.id = new_id();
        }
        let id = copy.id.clone();
        self.slides.insert(i + 1, copy);
        Ok(id)
    }

    pub fn delete(&mut self, slide: &str) -> anyhow::Result<()> {
        let before = self.slides.len();
        self.slides.retain(|s| s.id != slide);
        anyhow::ensure!(self.slides.len() < before, "no slide {slide}");
        Ok(())
    }

    pub fn move_slide(&mut self, slide: &str, delta: isize) -> anyhow::Result<()> {
        let i = self.slides.iter().position(|s| s.id == slide).ok_or_else(|| anyhow::anyhow!("no slide {slide}"))?;
        let j = i as isize + delta.signum();
        anyhow::ensure!(j >= 0 && (j as usize) < self.slides.len(), "already at the end");
        self.slides.swap(i, j as usize);
        Ok(())
    }

    /// Puts the slides in `order` (every slide id, once). Dragging slides to a new place
    /// and its Undo both use this.
    pub fn set_order(&mut self, order: &[String]) -> anyhow::Result<()> {
        let same_ids = order.len() == self.slides.len() && order.iter().all(|id| self.slides.iter().any(|s| s.id == *id)) && order.iter().enumerate().all(|(i, id)| !order[..i].contains(id));
        anyhow::ensure!(same_ids, "that order doesn't match this presentation's slides");
        let mut old = std::mem::take(&mut self.slides);
        for id in order {
            if let Some(i) = old.iter().position(|s| s.id == *id) {
                self.slides.push(old.remove(i));
            }
        }
        Ok(())
    }

    pub fn set_slide_media(&mut self, slide: &str, path: &Path, kind: MediaKind) -> anyhow::Result<()> {
        self.slide_mut(slide)?.media = Some(media_for(path, kind));
        Ok(())
    }

    /// A new slide (no text) showing `path`, after the last slide. Returns its id.
    pub fn add_media_slide(&mut self, path: &Path, kind: MediaKind) -> String {
        let mut s = Slide::blank(self.size);
        s.group = self.slides.last().and_then(|l| l.group.clone());
        s.media = Some(media_for(path, kind));
        let id = s.id.clone();
        self.slides.push(s);
        id
    }
}

/// Where slides land when dragged: takes the slides `moved` out of `now` (every slide id, in
/// order) and puts them back as one block just before (or, with `after`, just after) slide
/// `target`, in the order they already had. Returns the whole new order. Dropping a block on
/// itself changes nothing.
pub fn block_move(now: &[String], moved: &[String], target: &str, after: bool) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(now.iter().any(|id| id == target), "no slide {target}");
    anyhow::ensure!(moved.iter().all(|m| now.contains(m)), "one of those slides is gone");
    if moved.iter().any(|m| m == target) {
        return Ok(now.to_vec());
    }
    let block: Vec<String> = now.iter().filter(|id| moved.contains(id)).cloned().collect();
    let mut rest: Vec<String> = now.iter().filter(|id| !moved.contains(id)).cloned().collect();
    let at = rest.iter().position(|id| id == target).unwrap_or(0) + usize::from(after);
    rest.splice(at..at, block);
    Ok(rest)
}

pub fn media_for(path: &Path, kind: MediaKind) -> Media {
    Media { path: path.display().to_string(), kind: kind_name(kind).into(), scale: fit(), end: stop(), poster: 0.0, transition: None }
}

/// Restyles a box (all runs; super/subscripts keep their relative size).
pub fn apply_look(b: &mut TBox, look: &crate::edit::TextLook) {
    let old = look_of_box(b);
    let ratio = if old.size > 0.0 { look.size / old.size } else { 1.0 };
    for p in &mut b.paragraphs {
        p.align = look.align.clone();
        for r in &mut p.runs {
            let size = if r.style.script == "normal" { look.size } else { (r.style.size * ratio).max(1.0) };
            r.style = Style { font: look.font.clone(), size, color: look.color.clone(), bold: look.bold, italic: look.italic, script: r.style.script.clone() };
        }
    }
    b.style = Style { font: look.font.clone(), size: look.size, color: look.color.clone(), bold: look.bold, italic: look.italic, script: normal() };
    b.align = look.align.clone();
    b.valign = look.valign.clone();
    b.fit = if look.autosize { "fill".into() } else if b.fit == "fill" { "none".into() } else { b.fit.clone() };
}

/// The look a box gives text (for templates).
pub fn box_look(b: &TBox) -> crate::edit::TextLook {
    look_of_box(b)
}

// ------------------------------------------------------------------ open file

/// A native project being edited.
pub struct DocFile {
    pub path: PathBuf,
    pub doc: Doc,
    stamp: Option<(u64, Option<std::time::SystemTime>)>,
}

fn stamp(p: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok()))
}

impl DocFile {
    pub fn open(path: &Path) -> anyhow::Result<DocFile> {
        Ok(DocFile { path: path.to_path_buf(), doc: Doc::load(path)?, stamp: stamp(path) })
    }

    /// Saves without a backup (the caller keeps earlier versions). Refuses if someone else
    /// changed the file since it was opened.
    pub fn save_quiet(&mut self) -> anyhow::Result<()> {
        anyhow::ensure!(stamp(&self.path) == self.stamp, "the file was changed by another program since it was opened");
        self.doc.write_to(&self.path)?;
        self.stamp = stamp(&self.path);
        Ok(())
    }

    /// Saves: backup of the file on disk → atomic write. Refuses if someone else changed it.
    pub fn save(&mut self, backup_dir: &Path) -> anyhow::Result<Option<PathBuf>> {
        anyhow::ensure!(stamp(&self.path) == self.stamp, "the file was changed by another program since it was opened");
        let backup = if self.path.exists() {
            std::fs::create_dir_all(backup_dir)?;
            let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = self.path.extension().and_then(|e| e.to_str()).unwrap_or(EXT);
            let b = backup_dir.join(format!("{stem} {} {}.{ext}", chrono::Local::now().format("%Y-%m-%d %H.%M.%S"), new_id()));
            std::fs::write(&b, crate::safewrite::read(&self.path)?)?;
            Some(b)
        } else {
            None
        };
        self.save_quiet()?;
        Ok(backup)
    }
}

/// Where Church Show keeps its own presentations.
pub fn library_dir() -> PathBuf {
    crate::platform::default_library()
}

/// A free file name for `name` in `dir` ("Name.bcog", "Name 2.bcog", …).
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    // Characters Windows refuses in a file name are swapped too, so a file made on a Mac syncs there.
    let clean: String = name.chars().map(|c| if matches!(c, '/' | ':' | '\\' | '<' | '>' | '"' | '|' | '?' | '*') || c.is_control() { '_' } else { c }).collect();
    let clean = clean.trim().trim_start_matches('.').trim_end_matches(['.', ' ']);
    let reserved = |n: &str| {
        let n = n.split('.').next().unwrap_or(n).to_ascii_uppercase();
        matches!(n.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (n.len() == 4 && (n.starts_with("COM") || n.starts_with("LPT")) && n.as_bytes()[3].is_ascii_digit())
    };
    let owned;
    let clean = if reserved(clean) { owned = format!("{clean} file"); owned.as_str() } else { clean };
    let clean = if is_native_path(Path::new(clean)) { Path::new(clean).file_stem().and_then(|s| s.to_str()).unwrap_or(clean) } else { clean };
    let clean = if clean.is_empty() { "Untitled" } else { clean };
    let mut p = dir.join(format!("{clean}.{EXT}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{clean} {n}.{EXT}"));
        n += 1;
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_slides_keep_their_order_and_look() {
        let mut first = sample_doc();
        first.slides.truncate(1);
        let mut second = sample_doc();
        second.transition = Some(2.0);
        second.slides.truncate(1);
        second.slides[0].transition = None;
        crate::library::mark_service_clip(&mut second);
        let mut all = first.clone();
        all.join_slides(vec![second.clone(), first.clone()]);
        assert_eq!(all.slides.len(), 2);
        assert_eq!(all.slides[0].id, second.slides[0].id);
        assert_eq!(all.slides[0].transition, Some(2.0));
        assert_ne!(all.slides[1].id, all.slides[0].id, "the same slide twice gets an id of its own");
        assert!(!crate::library::is_service_clip(&all));
    }

    #[test]
    fn fields_from_a_newer_version_are_kept() {
        let mut v = serde_json::to_value(sample_doc()).unwrap();
        v["future"] = serde_json::json!({ "a": 1 });
        v["slides"][0]["future_slide"] = serde_json::json!(true);
        let d: Doc = serde_json::from_value(v).unwrap();
        let back = serde_json::to_value(&d).unwrap();
        assert_eq!(back["future"]["a"], 1);
        assert_eq!(back["slides"][0]["future_slide"], true);
    }

    #[test]
    fn free_path_avoids_names_windows_refuses() {
        let dir = std::env::temp_dir().join(format!("op-free-{}", std::process::id()));
        let name = |n: &str| free_path(&dir, n).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name("What? Now*"), format!("What_ Now_.{EXT}"));
        assert_eq!(name("CON"), format!("CON file.{EXT}"));
        assert_eq!(name("Song. "), format!("Song.{EXT}"));
    }

    fn sample_doc() -> Doc {
        let b = crate::bible::load("KJV").unwrap();
        crate::scripture::build(&b, &crate::bible::parse_ref(&b, "John 3:16-18").unwrap(), &Default::default(), None).unwrap()
    }

    #[test]
    fn text_box_fill_is_optional_and_does_not_change_the_slide_background() {
        let mut d = sample_doc(); let cue = d.slides[0].id.clone();
        let background = d.slides[0].background.clone();
        d.set_box_fill(&cue,0,Some("#ff8800")).unwrap();
        assert_eq!(d.slides[0].boxes[0].fill, Some(Fill::Color { color:"#ff8800".into() }));
        assert_eq!(d.slides[0].background, background);
        let read = Doc::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert_eq!(read.slides[0].boxes[0].fill, d.slides[0].boxes[0].fill);
        assert!(d.set_box_fill(&cue,0,Some("invalid")).is_err());
        d.set_box_fill(&cue,0,None).unwrap(); assert!(d.slides[0].boxes[0].fill.is_none());
        assert_eq!(d.slides[0].background, background);
    }

    #[test]
    fn inserted_slides_fit_and_keep_their_look() {
        let mut target = Doc::new("Song");
        target.size = Size { w: 1024.0, h: 768.0 };
        target.background = Some(Fill::Color { color: "#ffffff".into() });
        for _ in 0..2 { target.slides.push(Slide::blank(target.size)); }
        let first = target.slides[0].id.clone();
        let mut verses = Doc::new("John 3:16");
        let g = new_id();
        verses.groups.push(Group { id: g.clone(), name: "John 3".into(), color: Some("#123456".into()) });
        let mut s = Slide::blank(verses.size);
        s.group = Some(g);
        s.boxes.push(TBox::new("Verse", 120.0, 110.0, 1680.0, 760.0, Style { size: 80.0, ..Default::default() }, "center"));
        verses.slides.push(s);
        let ids = target.insert_slides_from(&verses, Some(&first)).unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(target.slides[1].id, ids[0]); // right after the first slide
        let added = &target.slides[1];
        let b = &added.boxes[0];
        assert!((b.x - 64.0).abs() < 0.01 && (b.w - 896.0).abs() < 0.01 && (b.y - 78.222).abs() < 0.01);
        assert!((b.style.size - 80.0 * (1024.0 / 1920.0)).abs() < 0.01);
        assert_eq!(added.background, Some(Fill::Color { color: "#000000".into() }));
        assert_eq!(target.group(&added.group).map(|g| g.name.as_str()), Some("John 3"));
        // Adding again reuses the group; at the end when no slide is given.
        let ids = target.insert_slides_from(&verses, None).unwrap();
        assert_eq!(target.slides.last().unwrap().id, ids[0]);
        assert_eq!(target.groups.iter().filter(|g| g.name == "John 3").count(), 1);
    }

    fn numbered(n: usize) -> Doc {
        let mut d = Doc::new("Order");
        for i in 0..n {
            let mut s = Slide::blank(d.size);
            s.id = format!("s{i}");
            d.slides.push(s);
        }
        d
    }
    fn ids(d: &Doc) -> Vec<String> {
        d.slides.iter().map(|s| s.id.clone()).collect()
    }
    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_block_moves_before_or_after_a_slide_and_keeps_its_order() {
        let d = numbered(6);
        // Given out of order, they still keep the order they had.
        assert_eq!(block_move(&ids(&d), &strs(&["s4", "s1"]), "s0", false).unwrap(), strs(&["s1", "s4", "s0", "s2", "s3", "s5"]));
        assert_eq!(block_move(&ids(&d), &strs(&["s1", "s2"]), "s4", true).unwrap(), strs(&["s0", "s3", "s4", "s1", "s2", "s5"]));
        assert_eq!(block_move(&ids(&d), &strs(&["s0"]), "s5", true).unwrap(), strs(&["s1", "s2", "s3", "s4", "s5", "s0"]));
        assert_eq!(block_move(&ids(&d), &strs(&["s5"]), "s0", false).unwrap(), strs(&["s5", "s0", "s1", "s2", "s3", "s4"]));
        // Next to where it already is, or onto itself: nothing changes.
        assert_eq!(block_move(&ids(&d), &strs(&["s2"]), "s3", false).unwrap(), ids(&d));
        assert_eq!(block_move(&ids(&d), &strs(&["s2", "s3"]), "s3", true).unwrap(), ids(&d));
        assert!(block_move(&ids(&d), &strs(&["s2"]), "nope", true).is_err());
        assert!(block_move(&ids(&d), &strs(&["nope"]), "s1", true).is_err());
    }

    #[test]
    fn set_order_reorders_and_undoes_and_refuses_anything_but_a_permutation() {
        let mut d = numbered(4);
        let before = ids(&d);
        let moved = block_move(&ids(&d), &strs(&["s0", "s1"]), "s3", true).unwrap();
        d.set_order(&moved).unwrap();
        assert_eq!(ids(&d), strs(&["s2", "s3", "s0", "s1"]));
        d.set_order(&before).unwrap(); // Undo
        assert_eq!(ids(&d), before);
        for bad in [strs(&["s0", "s1", "s2"]), strs(&["s0", "s1", "s2", "s2"]), strs(&["s0", "s1", "s2", "x"]), strs(&["s0", "s1", "s2", "s3", "s0"])] {
            assert!(d.set_order(&bad).is_err());
            assert_eq!(ids(&d), before); // untouched
        }
    }

    #[test]
    fn pictures_are_added_as_boxes_that_keep_their_shape() {
        let dir = std::env::temp_dir().join(format!("op-pic-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pic = dir.join("logo.png");
        image::RgbaImage::new(400, 200).save(&pic).unwrap();
        let mut d = sample_doc(); let cue = d.slides[0].id.clone();
        let i = d.add_picture(&cue, &pic).unwrap();
        let b = &d.slides[0].boxes[i];
        assert_eq!(b.name, "logo");
        assert!((b.w / b.h - 2.0).abs() < 0.01, "keeps the picture's shape");
        assert!(b.w <= 1920.0 * 0.6 + 0.5 && b.h <= 1080.0 * 0.6 + 0.5);
        assert!(b.paragraphs.is_empty());
        // Drawn on the slide even with no text.
        assert_eq!(d.scene(&d.slides[0]).boxes.len(), d.slides[0].boxes.iter().filter(|b| !b.paragraphs.is_empty() || b.fill.is_some()).count());
        d.set_picture_scale(&cue, i, "fill").unwrap();
        assert!(matches!(&d.slides[0].boxes[i].fill, Some(Fill::Image { scale, .. }) if scale == "fill"));
        assert!(d.set_picture_scale(&cue, 0, "fill").is_err(), "a text box isn't a picture");
        assert!(d.add_picture(&cue, &dir.join("missing.png")).is_err());
        let back = Doc::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert_eq!(back.slides[0].boxes[i], d.slides[0].boxes[i]);
        // Apply to all leaves pictures alone: not copied, and other slides' pictures stay put.
        assert_eq!(d.order_box(&cue, i, "back").unwrap(), 0);
        let other = d.slides[1].id.clone();
        let theirs = d.add_picture(&other, &pic).unwrap();
        let their_pic = d.slides[1].boxes[theirs].clone();
        d.apply_to_all(&cue).unwrap();
        assert_eq!(d.slides[1].boxes[theirs], their_pic, "other slide's picture untouched");
        for s in &d.slides[2..] {
            assert!(s.boxes.iter().all(|b| !b.is_picture()), "this slide's picture not copied");
        }
        // Copy/paste and duplicate: a fresh box, nudged when it would sit exactly on top.
        let copied = d.get_box(&cue, 0).unwrap();
        let at = d.paste_box(&other, copied.clone(), None).unwrap();
        assert_ne!(d.slides[1].boxes[at].id, copied.id);
        let dup = d.duplicate_box(&cue, 0).unwrap();
        let (a, b) = (&d.slides[0].boxes[0], &d.slides[0].boxes[dup]);
        assert!(a.x != b.x || a.y != b.y, "duplicate is nudged");
        // Even in the bottom-right corner.
        let mut corner = d.get_box(&cue, 0).unwrap(); (corner.x, corner.y, corner.w, corner.h) = (920.0, 980.0, 1000.0, 100.0);
        let c1 = d.paste_box(&cue, corner.clone(), None).unwrap(); let c2 = d.paste_box(&cue, corner, None).unwrap();
        let (p, q) = (&d.slides[0].boxes[c1], &d.slides[0].boxes[c2]);
        assert!(p.x != q.x || p.y != q.y, "corner duplicate is nudged");
        // From a 4:3 presentation, the box keeps its spot relative to the slide.
        let mut small = copied.clone(); small.x = 512.0; small.w = 256.0;
        let at = d.paste_box(&other, small, Some(Size { w: 1024.0, h: 768.0 })).unwrap();
        assert!((d.slides[1].boxes[at].x - 960.0).abs() < 1.0 && (d.slides[1].boxes[at].w - 480.0).abs() < 1.0);
        // A text box with a picture behind its words stays a text box.
        let mut d = sample_doc(); let cue = d.slides[0].id.clone();
        let words: Vec<String> = d.slides.iter().map(|s| s.boxes[0].text()).collect();
        d.slides[1].boxes[0].fill = Some(Fill::Image { path: pic.display().to_string(), scale: "fill".into() });
        assert!(!d.slides[1].boxes[0].is_picture());
        d.apply_to_all(&cue).unwrap();
        assert_eq!(d.slides.iter().map(|s| s.boxes[0].text()).collect::<Vec<_>>(), words, "every slide keeps its words");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn round_trips_through_bytes() {
        let d = sample_doc();
        let back = Doc::from_bytes(&d.to_bytes().unwrap()).unwrap();
        assert_eq!(back, d);
        // Plain JSON loads too.
        let plain = serde_json::to_vec(&d).unwrap();
        assert_eq!(Doc::from_bytes(&plain).unwrap(), d);
        assert!(Doc::from_bytes(b"{\"format\":\"other\"}").is_err());
    }

    #[test]
    fn edits() {
        let mut d = sample_doc();
        let s0 = d.slides[0].id.clone();
        let vi = d.slides[0].boxes.iter().position(|b| b.name == "Verse").unwrap();
        // Change the words; the raised verse number stays.
        d.set_text(&s0, vi, "16For God so loved everyone").unwrap();
        let p = &d.slides[0].boxes[vi].paragraphs[0];
        assert_eq!(p.runs[0].style.script, "super");
        assert_eq!(p.text(), "16For God so loved everyone");
        assert_eq!(p.display_text(), "16 For God so loved everyone", "the verse number is kept apart when shown as words");
        // Look + frame + apply to all.
        let look = crate::edit::TextLook { font: "Georgia".into(), size: 50.0, color: "#ffcc00".into(), bold: true, italic: false, align: "left".into(), valign: "top".into(), autosize: true };
        d.set_look(&s0, vi, &look).unwrap();
        d.set_frame(&s0, vi, crate::edit::Frame { x: 10.0, y: 20.0, w: 1000.0, h: 500.0 }).unwrap();
        d.set_background(&s0, Some("#102030")).unwrap();
        assert_eq!(d.apply_to_all(&s0).unwrap(), 2);
        let other = &d.slides[2];
        assert_eq!(other.background.as_ref().and_then(|f| f.color_hex()), Some("#102030"));
        assert_eq!((other.boxes[vi].x, other.boxes[vi].w), (10.0, 1000.0));
        assert!(other.boxes[vi].text().contains("He that believeth"));
        assert_eq!(box_look(&other.boxes[vi]), look);
        // Duplicate / move / delete.
        let dup = d.duplicate(&s0).unwrap();
        assert_eq!(d.slides[1].id, dup);
        d.move_slide(&dup, 1).unwrap();
        assert_eq!(d.slides[2].id, dup);
        d.delete(&dup).unwrap();
        assert_eq!(d.slides.len(), 3);
        // Media.
        let id = d.add_media_slide(Path::new("/tmp/x.png"), MediaKind::Image);
        assert_eq!(d.slides.last().unwrap().id, id);
        assert_eq!(d.slides.last().unwrap().media_ref().unwrap().kind, MediaKind::Image);
    }
}
