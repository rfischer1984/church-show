// Debug: time one crossfade frame at a given output size (CPU compositing cost).
use churchshow::render::{Image, PxRect};
use churchshow::rtf::Rgba;
fn main() {
    let (w, h) = (3024u32, 1898u32);
    let mut prev = Image::new(w, h);
    let mut next = Image::new(w, h);
    // Text-like coverage: ~8% of pixels opaque-ish.
    prev.fill_color(PxRect::new(100.0, 1200.0, 2800.0, 160.0), Rgba(1.0, 1.0, 1.0, 1.0));
    next.fill_color(PxRect::new(100.0, 1250.0, 2800.0, 160.0), Rgba(1.0, 1.0, 1.0, 1.0));
    let video = Image::filled(1920, 1080, 0xff336699);
    for (label, with_video) in [("text only", false), ("text over video", true)] {
        let n = 30;
        let t = std::time::Instant::now();
        for i in 0..n {
            let k = i as f32 / n as f32;
            let mut out = Image::filled(w, h, 0xff000000);
            if with_video {
                out.draw_image(&video, PxRect::new(0.0, 0.0, w as f32, h as f32), PxRect::new(0.0, 0.0, w as f32, h as f32), 1.0);
            }
            out.draw_over_opacity(&prev, 1.0 - k);
            out.draw_over_opacity(&next, k);
            std::hint::black_box(&out);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        println!("{label}: {ms:.1} ms/frame (~{:.0} fps) at {w}x{h}", 1000.0 / ms);
    }
}
