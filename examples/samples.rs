//! samples <presentations-folder> — writes a few styled sample .bcog presentations.
use churchshow::doc::{Doc, Fill, Group, Para, Run, Slide, Style, TBox, new_id};
use churchshow::{bible, scripture};
use std::path::{Path, PathBuf};

fn style(font: &str, size: f32, color: &str, bold: bool) -> Style {
    Style { font: font.into(), size, color: color.into(), bold, italic: false, script: "normal".into() }
}

fn text_box(name: &str, (x, y, w, h): (f32, f32, f32, f32), st: Style, align: &str, valign: &str, lines: &[&str]) -> TBox {
    let mut b = TBox::new(name, x, y, w, h, st.clone(), align);
    b.valign = valign.into();
    b.paragraphs = lines.iter().map(|l| Para { align: align.into(), runs: vec![Run { text: (*l).into(), style: st.clone() }] }).collect();
    b
}

fn gradient(a: &str, b: &str) -> Fill {
    Fill::Gradient { kind: "linear".into(), angle: 90.0, stops: vec![(0.0, a.into()), (1.0, b.into())] }
}

fn group(d: &mut Doc, name: &str, color: &str) -> String {
    let id = new_id();
    d.groups.push(Group { id: id.clone(), name: name.into(), color: Some(color.into()) });
    id
}

fn slide(g: &str, background: Option<Fill>, boxes: Vec<TBox>) -> Slide {
    let mut s = Slide::blank(churchshow::doc::Size { w: 1920.0, h: 1080.0 });
    s.group = Some(g.into());
    s.background = background;
    s.boxes = boxes;
    s
}

fn welcome(media: &Path) -> Doc {
    let mut d = Doc::new("Sample – Welcome");
    d.transition = Some(0.6);
    let gw = group(&mut d, "Welcome", "#4f8dff");
    let ga = group(&mut d, "Announcements", "#a46bff");
    let gc = group(&mut d, "Closing", "#ff8a1f");
    d.slides.push(slide(&gw, Some(gradient("#141e46", "#3b1f5c")), vec![
        text_box("Title", (160.0, 300.0, 1600.0, 260.0), style("Georgia", 150.0, "#ffffff", true), "center", "middle", &["Welcome!"]),
        text_box("Subtitle", (160.0, 600.0, 1600.0, 140.0), style("Helvetica Neue", 64.0, "#ffd23f", false), "center", "top", &["We're so glad you're here"]),
    ]));
    // A picture behind a lower-third banner.
    let mut s = slide(&gw, None, vec![{
        let mut b = text_box("Banner", (0.0, 840.0, 1920.0, 180.0), style("Helvetica Neue", 70.0, "#ffffff", true), "center", "middle", &["Today's Service"]);
        b.fill = Some(Fill::Color { color: "#000000b3".into() });
        b
    }]);
    let pic = media.join("welcome.png");
    if pic.exists() {
        s.media = Some(churchshow::doc::media_for(&pic, churchshow::media::MediaKind::Image));
    }
    d.slides.push(s);
    for (title, lines) in [
        ("Potluck Sunday", ["After the service, in the fellowship hall.", "Bring a dish to share — everyone welcome!"]),
        ("Volunteer Training", ["Saturday at 10 AM.", "Sign up at the welcome desk."]),
    ] {
        d.slides.push(slide(&ga, Some(Fill::Color { color: "#1b1b22".into() }), vec![
            text_box("Heading", (140.0, 140.0, 1640.0, 220.0), style("Helvetica Neue", 130.0, "#ffb35c", true), "left", "bottom", &[title]),
            text_box("Details", (140.0, 420.0, 1640.0, 520.0), style("Helvetica Neue", 84.0, "#ececf0", false), "left", "top", &lines),
        ]));
    }
    d.slides.push(slide(&gc, Some(gradient("#3b1f5c", "#141e46")), vec![{
        let mut b = text_box("Text", (160.0, 200.0, 1600.0, 680.0), style("Georgia", 120.0, "#ffffff", true), "center", "middle", &["Have a great week!", "See you next Sunday"]);
        b.fit = "fill".into(); // auto-size
        b
    }]));
    d
}

fn lower_third() -> Doc {
    let mut d = Doc::new("Sample – Lower Third");
    let g = group(&mut d, "Lower third", "#2ec4d6");
    let mut verse = text_box("Verse", (80.0, 830.0, 1500.0, 200.0), style("Helvetica Neue", 56.0, "#ffffff", false), "left", "middle", &["Text goes here, at the bottom of the screen."]);
    verse.fill = Some(Fill::Color { color: "#000000b8".into() });
    verse.margins = [30.0, 10.0, 30.0, 10.0];
    let mut reference = text_box("Reference", (1580.0, 830.0, 260.0, 200.0), style("Helvetica Neue", 34.0, "#ffd23f", true), "right", "middle", &["John 3:16"]);
    reference.fill = Some(Fill::Color { color: "#000000b8".into() });
    reference.margins = [10.0, 10.0, 30.0, 10.0];
    d.slides.push(slide(&g, None, vec![verse, reference]));
    d
}

fn psalm() -> anyhow::Result<Doc> {
    let b = bible::load("KJV")?;
    // Style template: gold Georgia on deep navy.
    let mut tpl = Doc::new("tpl");
    let g = group(&mut tpl, "x", "#4f8dff");
    tpl.slides.push(slide(&g, Some(Fill::Color { color: "#0d1630".into() }), vec![
        text_box("Verse", (140.0, 120.0, 1640.0, 720.0), style("Georgia", 96.0, "#ffd88a", false), "center", "middle", &[""]),
        text_box("Reference", (140.0, 890.0, 1640.0, 90.0), style("Georgia", 52.0, "#c9b78a", false), "center", "middle", &[""]),
    ]));
    tpl.slides[0].boxes[0].fit = "shrink".into();
    let mut d = scripture::build(&b, &bible::parse_refs(&b, "Psalm 23")?, &scripture::Options { per_slide: 2, ..Default::default() }, Some(&tpl))?;
    d.name = "Sample – Psalm 23 (KJV)".into();
    d.slides.iter_mut().for_each(|s| s.background = Some(Fill::Color { color: "#0d1630".into() }));
    Ok(d)
}

fn hymn() -> Doc {
    // "Amazing Grace", John Newton (1779) — public domain.
    let mut d = Doc::new("Sample – Amazing Grace");
    d.transition = Some(0.5);
    let verses: [(&str, &str, [&str; 4]); 4] = [
        ("Verse 1", "#4f8dff", ["Amazing grace! how sweet the sound", "That saved a wretch like me!", "I once was lost, but now am found;", "Was blind, but now I see."]),
        ("Verse 2", "#a46bff", ["'Twas grace that taught my heart to fear,", "And grace my fears relieved;", "How precious did that grace appear", "The hour I first believed!"]),
        ("Verse 3", "#ff8a1f", ["Through many dangers, toils and snares,", "I have already come;", "'Tis grace hath brought me safe thus far,", "And grace will lead me home."]),
        ("Verse 4", "#2ec4d6", ["The Lord has promised good to me,", "His word my hope secures;", "He will my shield and portion be", "As long as life endures."]),
    ];
    for (name, color, lines) in verses {
        let g = group(&mut d, name, color);
        // Two lines per slide.
        for pair in lines.chunks(2) {
            d.slides.push(slide(&g, Some(gradient("#10141f", "#26203a")), vec![{
                let mut b = text_box("Lyrics", (120.0, 160.0, 1680.0, 760.0), style("Helvetica Neue", 118.0, "#ffffff", true), "center", "middle", pair);
                b.fit = "shrink".into();
                b
            }]));
        }
    }
    d
}

fn main() -> anyhow::Result<()> {
    let dir = PathBuf::from(std::env::args().nth(1).expect("usage: samples <presentations-folder>"));
    std::fs::create_dir_all(&dir)?;
    for d in [welcome(&dir.join("Media")), lower_third(), psalm()?, hymn()] {
        let path = churchshow::doc::free_path(&dir, &d.name);
        d.write_to(&path)?;
        println!("{} — {} slides", path.display(), d.slides.len());
    }
    Ok(())
}
