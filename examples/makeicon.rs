//! makeicon <out.png> [SIZE] [--doc] — draws the Church Show app icon: the logo (assets/logo.png, an open book
//! with a music note and rays) on a rounded tile in the logo artwork's own dark colour. `--doc` draws the .bcog
//! document icon: the same logo on a dark page with a folded corner and a BCOG label.
use image::{Rgba, RgbaImage};
use std::sync::OnceLock;

type C = [f32; 3];
/// The dark background the logo was drawn on (#1a2129).
const TILE: C = [0.102, 0.129, 0.161];
const EDGE: C = [0.20, 0.235, 0.275];
/// The logo's cyan (#07d1fd).
const CYAN: C = [0.027, 0.820, 0.992];

/// Signed distance to a rounded rectangle centred at (cx, cy).
fn rrect(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (hw - r);
    let qy = (y - cy).abs() - (hh - r);
    (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r
}

fn logo_image() -> &'static RgbaImage {
    static IMG: OnceLock<RgbaImage> = OnceLock::new();
    IMG.get_or_init(|| image::load_from_memory(include_bytes!("../assets/logo.png")).expect("assets/logo.png").into_rgba8())
}

/// The logo over `base` at (x, y): placed centred at (cx, cy), `size` units square.
fn logo_over(base: C, x: f32, y: f32, cx: f32, cy: f32, size: f32) -> C {
    let img = logo_image();
    let (u, v) = ((x - cx) / size + 0.5, (y - cy) / size + 0.5);
    if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
        return base;
    }
    let p = img.get_pixel((u * img.width() as f32) as u32, (v * img.height() as f32) as u32).0;
    let a = p[3] as f32 / 255.0;
    [0, 1, 2].map(|i| base[i] * (1.0 - a) + p[i] as f32 / 255.0 * a)
}

/// App icon pixel (1024-unit space).
fn app_px(x: f32, y: f32) -> Option<C> {
    // macOS-style tile: 824 square with ~185 radius, centred.
    let d = rrect(x, y, 512.0, 512.0, 412.0, 412.0, 185.0);
    if d > 0.0 {
        return None;
    }
    // A thin lighter edge so the tile reads on dark docks.
    let c = if d > -6.0 { EDGE } else { TILE };
    Some(logo_over(c, x, y, 512.0, 512.0, 680.0))
}

/// Document icon pixel (1024-unit space): a dark page with a folded top-right corner.
fn doc_px(x: f32, y: f32) -> Option<C> {
    let (l, r, t, b, fold) = (190.0, 834.0, 90.0, 934.0, 190.0);
    if x < l || x > r || y < t || y > b {
        return None;
    }
    // Cut corner.
    let cut = (x - (r - fold)) + (t + fold - y) - fold;
    if cut > 0.0 {
        return None;
    }
    // The folded flap.
    if x > r - fold && y < t + fold {
        return Some(if cut > -5.0 { [0.36, 0.40, 0.45] } else { EDGE });
    }
    let edge = (x - l).min(r - x).min(y - t).min(b - y);
    let mut c = if edge < 6.0 || cut > -6.0 { EDGE } else { TILE };
    // Logo in the middle, and a cyan band at the bottom.
    c = logo_over(c, x, y, 512.0, 440.0, 440.0);
    if rrect(x, y, 512.0, 800.0, 220.0, 46.0, 10.0) <= 0.0 {
        c = if label(x, y, 512.0, 800.0) { TILE } else { CYAN };
    }
    Some(c)
}

/// "BCOG" in a small block font (5×7 cells), centred at (cx, cy).
fn label(x: f32, y: f32, cx: f32, cy: f32) -> bool {
    const G: [[&str; 7]; 4] = [
        ["####.", "#...#", "#...#", "####.", "#...#", "#...#", "####."],
        [".####", "#....", "#....", "#....", "#....", "#....", ".####"],
        [".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."],
        [".####", "#....", "#....", "#.###", "#...#", "#...#", ".###."],
    ];
    let cell = 10.0;
    let gap = 2.0 * cell;
    let w = 4.0 * 5.0 * cell + 3.0 * gap;
    let (x0, y0) = (cx - w / 2.0, cy - 3.5 * cell);
    if y < y0 || y >= y0 + 7.0 * cell || x < x0 || x >= x0 + w {
        return false;
    }
    let row = ((y - y0) / cell) as usize;
    let lx = x - x0;
    let g = (lx / (5.0 * cell + gap)) as usize;
    let col = (lx - g as f32 * (5.0 * cell + gap)) / cell;
    if g >= 4 || col >= 5.0 {
        return false;
    }
    G[g][row].as_bytes()[col as usize] == b'#'
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let doc = a.iter().any(|x| x == "--doc");
    let a: Vec<&String> = a.iter().filter(|x| *x != "--doc").collect();
    let out = a.first().ok_or_else(|| anyhow::anyhow!("usage: makeicon <out.png> [SIZE] [--doc]"))?;
    let n: u32 = a.get(1).map(|s| s.parse()).transpose()?.unwrap_or(1024);
    let s = n as f32 / 1024.0;
    let ss = 4; // supersampling per axis
    let mut img = RgbaImage::new(n, n);
    for py in 0..n {
        for px in 0..n {
            let mut acc = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let x = (px as f32 + (sx as f32 + 0.5) / ss as f32) / s;
                    let y = (py as f32 + (sy as f32 + 0.5) / ss as f32) / s;
                    if let Some(c) = if doc { doc_px(x, y) } else { app_px(x, y) } {
                        acc[0] += c[0];
                        acc[1] += c[1];
                        acc[2] += c[2];
                        acc[3] += 1.0;
                    }
                }
            }
            let a = acc[3] / (ss * ss) as f32;
            if a > 0.0 {
                let u = |v: f32| ((v / acc[3]).clamp(0.0, 1.0) * 255.0).round() as u8;
                img.put_pixel(px, py, Rgba([u(acc[0]), u(acc[1]), u(acc[2]), (a * 255.0).round() as u8]));
            }
        }
    }
    img.save(out)?;
    Ok(())
}
