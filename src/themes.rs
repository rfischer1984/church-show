//! Themes: one-slide .bcog presentations whose look (background, text boxes, fonts,
//! colors, positions) can be applied to any presentation, used for new
//! presentations and scripture, or as a screen's template (e.g. lower thirds).

use crate::doc::{self, Doc, Fill, Group, Para, Run, Slide, Style, TBox};
use std::path::{Path, PathBuf};

fn style(font: &str, size: f32, color: &str, bold: bool) -> Style {
    Style { font: font.into(), size, color: color.into(), bold, italic: false, script: "normal".into() }
}

#[allow(clippy::too_many_arguments)]
fn tbox(name: &str, (x, y, w, h): (f32, f32, f32, f32), st: Style, align: &str, valign: &str, fit: &str, fill: Option<&str>, sample: &str) -> TBox {
    let mut b = TBox::new(name, x, y, w, h, st.clone(), align);
    b.valign = valign.into();
    b.fit = fit.into();
    b.fill = fill.map(|c| Fill::Color { color: c.into() });
    if fill.is_some() {
        b.margins = [36.0, 14.0, 36.0, 14.0];
    }
    if !sample.is_empty() {
        b.paragraphs = vec![Para { align: align.into(), runs: vec![Run { text: sample.into(), style: st }] }];
    }
    b
}

/// A built-in theme's id: the same on every computer, so syncing themes never doubles them.
pub fn builtin_id(name: &str) -> String {
    format!("church-show-theme-{}", name.to_lowercase().replace(' ', "-"))
}

fn theme(name: &str, background: Option<Fill>, boxes: Vec<TBox>) -> Doc {
    let mut d = Doc::new(name);
    d.id = builtin_id(name);
    let g = doc::new_id();
    d.groups.push(Group { id: g.clone(), name: "Template".into(), color: Some("#4f8dff".into()) });
    let mut s = Slide::blank(d.size);
    s.group = Some(g);
    s.background = background;
    s.boxes = boxes;
    d.slides.push(s);
    d
}

fn grad(a: &str, b: &str) -> Option<Fill> {
    Some(Fill::Gradient { kind: "linear".into(), angle: 90.0, stops: vec![(0.0, a.into()), (1.0, b.into())] })
}

const SAMPLE: &str = "For God so loved the world, that he gave his only begotten Son";

/// A new blank template: a Text box and a Reference box with sample words, no background
/// (it restyles the words and leaves each slide's own background).
pub fn blank(name: &str) -> Doc {
    let mut d = theme(name, None, vec![
        tbox("Text", (120.0, 120.0, 1680.0, 760.0), style("Helvetica Neue", 80.0, "#ffffff", false), "center", "middle", "shrink", None, SAMPLE),
        tbox("Reference", (120.0, 900.0, 1680.0, 90.0), style("Helvetica Neue", 44.0, "#bdbdbd", false), "center", "middle", "none", None, "John 3:16"),
    ]);
    d.id = doc::new_id();
    d
}

/// The themes that come with Church Show.
pub fn builtin() -> Vec<Doc> {
    vec![
        theme("Classic", Some(Fill::Color { color: "#000000".into() }), vec![
            tbox("Text", (120.0, 120.0, 1680.0, 760.0), style("Helvetica Neue", 80.0, "#ffffff", false), "center", "middle", "shrink", None, SAMPLE),
            tbox("Reference", (120.0, 900.0, 1680.0, 90.0), style("Helvetica Neue", 44.0, "#bdbdbd", false), "center", "middle", "none", None, "John 3:16"),
        ]),
        theme("Gold on Navy", Some(Fill::Color { color: "#0d1630".into() }), vec![
            tbox("Text", (140.0, 120.0, 1640.0, 720.0), style("Georgia", 96.0, "#ffd88a", false), "center", "middle", "shrink", None, SAMPLE),
            tbox("Reference", (140.0, 890.0, 1640.0, 90.0), style("Georgia", 52.0, "#c9b78a", false), "center", "middle", "none", None, "John 3:16"),
        ]),
        theme("Bold Lyrics", grad("#10141f", "#26203a"), vec![
            tbox("Text", (120.0, 160.0, 1680.0, 760.0), style("Helvetica Neue", 118.0, "#ffffff", true), "center", "middle", "shrink", None, "Amazing grace! how sweet the sound\nThat saved a wretch like me!"),
        ]),
        theme("Clean Light", Some(Fill::Color { color: "#f4f1ea".into() }), vec![
            tbox("Text", (160.0, 140.0, 1600.0, 700.0), style("Avenir Next", 84.0, "#1d1d22", false), "left", "middle", "shrink", None, SAMPLE),
            tbox("Reference", (160.0, 880.0, 1600.0, 90.0), style("Avenir Next", 46.0, "#7a6a4f", true), "left", "middle", "none", None, "John 3:16"),
        ]),
        theme("Lower Third", None, vec![
            tbox("Text", (80.0, 830.0, 1500.0, 200.0), style("Helvetica Neue", 56.0, "#ffffff", false), "left", "middle", "shrink", Some("#000000b8"), SAMPLE),
            tbox("Reference", (1580.0, 830.0, 260.0, 200.0), style("Helvetica Neue", 34.0, "#ffd23f", true), "right", "middle", "shrink", Some("#000000b8"), "John 3:16"),
        ]),
        theme("Top Third", None, vec![
            tbox("Text", (80.0, 50.0, 1500.0, 200.0), style("Helvetica Neue", 56.0, "#ffffff", false), "left", "middle", "shrink", Some("#000000b8"), SAMPLE),
            tbox("Reference", (1580.0, 50.0, 260.0, 200.0), style("Helvetica Neue", 34.0, "#ffd23f", true), "right", "middle", "shrink", Some("#000000b8"), "John 3:16"),
        ]),
        theme("Center Card", None, vec![
            tbox("Text", (360.0, 330.0, 1200.0, 330.0), style("Georgia", 60.0, "#ffffff", false), "center", "middle", "shrink", Some("#101018d0"), SAMPLE),
            tbox("Reference", (360.0, 670.0, 1200.0, 80.0), style("Georgia", 36.0, "#ffd88a", false), "center", "middle", "shrink", Some("#101018d0"), "John 3:16"),
        ]),
    ]
}

/// The slide a theme's look comes from.
pub fn theme_slide(t: &Doc) -> Option<&Slide> {
    t.slides.iter().find(|s| !s.boxes.is_empty())
}

fn plain(b: &TBox) -> String {
    b.text().trim().to_string()
}

/// Looks like "John 3:16 (KJV)" / "Psalm 23" / "Ruth 2:3-6".
pub fn is_reference(t: &str) -> bool {
    let t = t.trim();
    if t.is_empty() || t.len() > 60 || t.contains('\n') {
        return false;
    }
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let words = t.split_whitespace().count();
    has_digit && words <= 6 && (t.contains(':') || t.ends_with(')') || words <= 3)
}

/// Gives every slide of `d` the theme's look: its background and text boxes, with
/// each slide's own words (the main text, and a reference line if the theme has a
/// place for one). Slides without text (pictures, videos) keep their layout but
/// take the theme's background. Returns how many slides changed.
pub fn apply(d: &mut Doc, t: &Doc) -> anyhow::Result<usize> {
    let ts = theme_slide(t).ok_or_else(|| anyhow::anyhow!("that theme has no text box"))?.clone();
    let (main, reference) = crate::scripture::doc_roles(&ts);
    let main = main.ok_or_else(|| anyhow::anyhow!("that theme has no text box"))?;
    d.size = t.size;
    d.background = t.background.clone();
    if t.transition.is_some() {
        d.transition = t.transition;
    }
    let mut changed = 0;
    for s in &mut d.slides {
        let before = s.clone();
        s.background = ts.background.clone();
        let texts: Vec<&TBox> = s.boxes.iter().filter(|b| !plain(b).is_empty()).collect();
        if texts.is_empty() {
            if *s != before {
                changed += 1;
            }
            continue;
        }
        // The reference: a short "Book 1:2" box; the main text: the longest other one.
        let ref_box = reference.and_then(|_| texts.iter().find(|b| is_reference(&plain(b))).cloned().cloned());
        let main_box = texts.iter().filter(|b| ref_box.as_ref().is_none_or(|r| r.id != b.id)).max_by_key(|b| plain(b).len()).cloned().cloned();
        let mut boxes = ts.boxes.clone();
        for b in &mut boxes {
            b.id = doc::new_id();
        }
        let fill_box = |dst: &mut TBox, src: Option<&TBox>| {
            let look = doc::box_look(dst);
            dst.paragraphs = src.map(|s| s.paragraphs.clone()).unwrap_or_default();
            doc::apply_look(dst, &look);
        };
        fill_box(&mut boxes[main], main_box.as_ref());
        if let Some(r) = reference {
            fill_box(&mut boxes[r], ref_box.as_ref());
        }
        s.boxes = boxes;
        if *s != before {
            changed += 1;
        }
    }
    Ok(changed)
}

/// A theme made from one slide of a presentation.
pub fn from_slide(d: &Doc, slide_id: &str, name: &str) -> anyhow::Result<Doc> {
    let s = d.slides.iter().find(|s| s.id == slide_id).ok_or_else(|| anyhow::anyhow!("no slide {slide_id}"))?;
    anyhow::ensure!(!s.boxes.is_empty(), "that slide has no text box to base a theme on");
    let mut t = Doc::new(name);
    t.size = d.size;
    t.background = d.background.clone();
    t.transition = d.transition;
    let g = doc::new_id();
    t.groups.push(Group { id: g.clone(), name: "Theme".into(), color: Some("#4f8dff".into()) });
    let mut ns = s.clone();
    ns.id = doc::new_id();
    ns.group = Some(g);
    ns.media = None;
    ns.notes.clear();
    if ns.background.is_none() {
        ns.background = d.background.clone();
    }
    t.slides.push(ns);
    Ok(t)
}

// ------------------------------------------------------------------ template files

/// The order the built-in templates are listed in; the rest come after them by name.
const ORDER: [&str; 7] = ["Classic", "Gold on Navy", "Bold Lyrics", "Clean Light", "Lower Third", "Top Third", "Center Card"];

/// A template's name: its document's (a rename keeps the file), else its file's.
fn name_of(path: &Path) -> String {
    Doc::load(path).ok().map(|d| d.name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
}

/// The templates in folder `dir` that aren't `hidden`, in the usual order: (name, path).
pub fn list(dir: &Path, hidden: impl Fn(&Path) -> bool) -> Vec<(String, PathBuf)> {
    let files = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| doc::is_native_path(p) && !hidden(p)).collect::<Vec<_>>()).unwrap_or_default();
    let mut out: Vec<(String, PathBuf)> = files.into_iter().map(|p| (name_of(&p), p)).collect();
    // Two templates with the same name (such as a copy that sync saved as "Classic 2") show their file names, so
    // they can be told apart.
    let names: Vec<String> = out.iter().map(|(n, _)| n.to_lowercase()).collect();
    for (name, p) in &mut out {
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if names.iter().filter(|n| **n == name.to_lowercase()).count() > 1 && !stem.eq_ignore_ascii_case(name) {
            *name = stem;
        }
    }
    out.sort_by_key(|(name, _)| (ORDER.iter().position(|o| o == name).unwrap_or(99), name.to_lowercase()));
    out
}

/// `path` as it is on disk, if it is a template in folder `dir`.
pub fn inside(dir: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let p = std::fs::canonicalize(path)?;
    anyhow::ensure!(p.starts_with(std::fs::canonicalize(dir)?), "That isn't a template.");
    Ok(p)
}

/// Writes template `t` into `dir` under a free file name, named after the file. Returns its path.
fn write_new(dir: &Path, mut t: Doc, name: &str) -> anyhow::Result<PathBuf> {
    let dest = doc::free_path(dir, name);
    t.name = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
    t.write_to(&dest)?;
    Ok(dest)
}

/// A new template in `dir` (Settings → Templates): blank, or a copy of the template at `from`.
pub fn create(dir: &Path, name: &str, from: Option<&Path>) -> anyhow::Result<PathBuf> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "Give the template a name.");
    let t = match from {
        Some(p) => {
            let mut d = Doc::load(p)?;
            d.id = doc::new_id();
            d
        }
        None => blank(name),
    };
    write_new(dir, t, name)
}

/// A new template in `dir` from slide `slide_id` of `d` (Save Slide as Template).
pub fn save_slide(dir: &Path, d: &Doc, slide_id: &str, name: &str) -> anyhow::Result<PathBuf> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "give the template a name");
    write_new(dir, from_slide(d, slide_id, name)?, name)
}

/// Renames the template at `path` in `dir`. Only its name changes, not its file: screens, Bible
/// passages and song styles name a template by its file, and a rename synced from elsewhere
/// arrives the same way.
pub fn rename(dir: &Path, path: &str, name: &str) -> anyhow::Result<PathBuf> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "Give the template a name.");
    let p = inside(dir, path)?;
    let mut d = Doc::load(&p)?;
    if d.name != name {
        d.name = name.to_string();
        d.write_to(&p)?;
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_templates_with_one_name_show_their_file_names() {
        let dir = std::env::temp_dir().join(format!("cs-themes-{}", doc::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = builtin().into_iter().find(|t| t.name == "Bold Lyrics").unwrap();
        t.write_to(&dir.join("Bold Lyrics.bcog")).unwrap();
        t.write_to(&dir.join("Bold Lyrics 2.bcog")).unwrap();
        let names: Vec<String> = list(&dir, |_| false).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["Bold Lyrics", "Bold Lyrics 2"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtins_are_valid() {
        for t in builtin() {
            assert!(theme_slide(&t).is_some(), "{}", t.name);
            assert_eq!(Doc::from_bytes(&t.to_bytes().unwrap()).unwrap(), t);
        }
    }

    #[test]
    fn applying_a_theme_keeps_the_words() {
        let b = crate::bible::load("KJV").unwrap();
        let mut d = crate::scripture::build(&b, &crate::bible::parse_ref(&b, "John 3:16-17").unwrap(), &Default::default(), None).unwrap();
        let lower = builtin().into_iter().find(|t| t.name == "Lower Third").unwrap();
        assert_eq!(apply(&mut d, &lower).unwrap(), 2);
        let s = &d.slides[0];
        let text = s.boxes.iter().find(|b| b.name == "Text").unwrap();
        assert!(text.text().contains("For God so loved"));
        assert_eq!((text.y, text.paragraphs[0].runs[0].style.script.as_str()), (830.0, "super"));
        let reference = s.boxes.iter().find(|b| b.name == "Reference").unwrap();
        assert_eq!(reference.text(), "John 3:16 (KJV)");
        assert_eq!(doc::box_look(text).color, "#ffffff");
        // Save a slide as a theme and use it.
        let t = from_slide(&d, &d.slides[1].id.clone(), "Mine").unwrap();
        let mut d2 = crate::scripture::build(&b, &crate::bible::parse_ref(&b, "Rom 8:28").unwrap(), &Default::default(), None).unwrap();
        apply(&mut d2, &t).unwrap();
        assert!(d2.slides[0].boxes.iter().any(|b| b.y == 830.0 && b.text().contains("all things work together")));
    }

    #[test]
    fn templates_are_made_renamed_and_listed_in_their_folder() {
        let dir = std::env::temp_dir().join(format!("church-show-templates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let classic = builtin().into_iter().find(|t| t.name == "Classic").unwrap();
        classic.write_to(&dir.join("Classic.bcog")).unwrap();
        let zed = create(&dir, " Zed ", None).unwrap();
        let copy = create(&dir, "Zed", Some(&dir.join("Classic.bcog"))).unwrap();
        assert_ne!(zed, copy, "a free file name");
        assert!(create(&dir, "  ", None).is_err());
        assert_ne!(Doc::load(&copy).unwrap().id, classic.id, "a copy gets its own id");
        // Built-ins first, then by name; a rename keeps the file.
        rename(&dir, &zed.display().to_string(), "Alpha").unwrap();
        let names: Vec<String> = list(&dir, |_| false).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["Classic", "Alpha", "Zed 2"]);
        assert_eq!(list(&dir, |p| p == zed.as_path()).len(), 2);
        assert!(inside(&dir, &std::env::temp_dir().display().to_string()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
