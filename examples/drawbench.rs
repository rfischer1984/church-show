//! drawbench — times scaling a 1280×720 video frame onto a 1920×1080 screen and a
//! crossfade, as the app does every frame. Compare with OPENPRESENTER_DRAW_THREADS=1.
use churchshow::render::{Image, PxRect};
use std::time::Instant;

fn main() {
    let src = Image::filled(1280, 720, 0xff20_6090);
    let top = Image::filled(1920, 1080, 0x8040_4040);
    let full = PxRect::new(0.0, 0.0, 1920.0, 1080.0);
    let mut out = Image::filled(1920, 1080, 0xff00_0000);
    for _ in 0..5 {
        out.draw_image(&src, full, full, 1.0); // warm up
    }
    let n = 100;
    let t = Instant::now();
    for _ in 0..n {
        out.draw_image(&src, full, full, 1.0);
        out.draw_over_opacity(&top, 0.5);
    }
    println!("{:.2} ms per frame (scale + crossfade at 1080p)", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
}
