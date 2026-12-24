//! ndiframe <file.bcog> <slide#> <out.png> [W H] — test tool: draws a slide the way a
//! text-only, see-through NDI screen does (no background), over gray so it shows.
use churchshow::{doc::Doc, render::{Image, Renderer}};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let d = Doc::load(std::path::Path::new(&a[1]))?;
    let n: usize = a[2].parse()?;
    let (w, h) = (a.get(4).map_or(Ok(1920), |s| s.parse())?, a.get(5).map_or(Ok(1080), |s| s.parse())?);
    let mut sc = d.scene(&d.slides[n - 1]);
    println!("slide size {}x{}", sc.width, sc.height);
    sc.background = None;
    let layer = Renderer::new().render_slide(&sc, w, h);
    let mut out = Image::filled(w, h, 0xff40_4040);
    out.draw_over(&layer);
    out.write_png(std::path::Path::new(&a[3]))
}
