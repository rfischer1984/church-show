//! Renderer-independent description of what a slide looks like, in slide coordinates
//! (points; a 1080p slide is 1920×1080).

use crate::media::ScaleMode;
use crate::rtf::{Paragraph, Rgba};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientKind {
    Linear,
    Radial,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    /// Degrees; 0 = left→right, 90 = bottom→top (the Cocoa convention).
    pub angle: f32,
    /// (position 0–1, color), sorted by position.
    pub stops: Vec<(f32, Rgba)>,
}

/// How an area is painted.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Color(Rgba),
    Gradient(Gradient),
    /// Still image (videos used as fills show as their poster in future; skipped for now).
    Image { path: PathBuf, scale: ScaleMode },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VAlign {
    Top,
    #[default]
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FitMode {
    /// Text keeps its size and may overflow.
    #[default]
    None,
    /// Shrink to fit the box.
    ShrinkToFit,
    /// Grow or shrink so the text fills the box.
    Fill,
}

#[derive(Debug, Clone)]
pub struct TextBox {
    pub bounds: Rect,
    /// Text area inside the margins.
    pub text_rect: Rect,
    pub fill: Option<Paint>,
    pub opacity: f32,
    pub valign: VAlign,
    pub fit: FitMode,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone)]
pub struct Scene {
    pub width: f32,
    pub height: f32,
    pub background: Option<Paint>,
    pub boxes: Vec<TextBox>,
}

impl Scene {
    /// An empty (cleared) 1080p output.
    pub fn blank() -> Scene {
        Scene { width: 1920.0, height: 1080.0, background: None, boxes: vec![] }
    }
}

