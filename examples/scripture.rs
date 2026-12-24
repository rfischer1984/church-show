//! scripture <reference> <out.bcog> [BIBLE] [PER_SLIDE] — builds a scripture presentation.
use churchshow::{bible, scripture};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let b = bible::load(a.get(2).map(String::as_str).unwrap_or("KJV"))?;
    let spans = bible::parse_refs(&b, &a[0])?;
    let opts = scripture::Options { per_slide: a.get(3).and_then(|s| s.parse().ok()).unwrap_or(1), ..Default::default() };
    let d = scripture::build(&b, &spans, &opts, None)?;
    d.write_to(std::path::Path::new(&a[1]))?;
    println!("{} — {} slides", d.name, d.slides.len());
    Ok(())
}
