//! Shared editing types and helpers: a text box's frame and look, colors, ids and the backup folder.

use crate::rtf;
use std::path::PathBuf;
use std::time::SystemTime;

/// A text box's position and size, in slide points.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A text box's look, as the editor shows it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TextLook {
    pub font: String,
    pub size: f32,
    /// "#rrggbb"
    pub color: String,
    pub bold: bool,
    pub italic: bool,
    /// "left" | "center" | "right" | "justify"
    pub align: String,
    /// "top" | "middle" | "bottom"
    pub valign: String,
    /// Grow/shrink the text to fill its box.
    #[serde(default)]
    pub autosize: bool,
}

pub fn hex_color(c: rtf::Rgba) -> String {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", u(c.0), u(c.1), u(c.2))
}

pub fn parse_hex(s: &str) -> Option<rtf::Rgba> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|x| x as f32 / 255.0);
    Some(rtf::Rgba(v(0)?, v(2)?, v(4)?, 1.0))
}

/// A fresh random (v4) UUID string, lowercase.
pub fn new_uuid() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        // Fallback: per-process random hasher keys + time.
        use std::hash::{BuildHasher, Hasher};
        for chunk in b.chunks_mut(8) {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos());
            chunk.copy_from_slice(&h.finish().to_le_bytes());
        }
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Where backups go: the app's own Backups folder, outside the library.
pub fn default_backup_dir() -> PathBuf {
    crate::platform::app_dir().join("Backups")
}
