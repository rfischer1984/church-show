//! Turning a Bible passage into a presentation (one or more verses per slide),
//! styled like a template presentation's first slide, or a clean default.

use crate::bible::{self, Bible, Span};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    /// Verses on each slide (1–10).
    pub per_slide: usize,
    /// Raised verse numbers before each verse.
    pub numbers: bool,
    /// A reference line ("John 3:16 (KJV)") on each slide.
    pub reference: bool,
    /// Include the version ("(KJV)") in the reference line.
    pub version: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { per_slide: 1, numbers: true, reference: true, version: true }
    }
}

/// "3:16-18" / "3:16, 4:1-2" for a run of (chapter, verse) pairs.
fn chunk_label(bible: &Bible, book: usize, cv: &[(usize, usize)]) -> String {
    let mut spans: Vec<Span> = Vec::new();
    for &(c, v) in cv {
        match spans.last_mut() {
            Some(s) if s.chapter == c && s.last + 1 == v => s.last = v,
            _ => spans.push(Span { book, chapter: c, first: v, last: v }),
        }
    }
    bible::label(bible, &spans)
}

// ------------------------------------------------------------------ .bcog

/// The usual scripture look: big centered words, the reference small below.
pub fn default_slide() -> crate::doc::Slide {
    use crate::doc::{Style, TBox};
    let verse_style = Style { font: "Helvetica Neue".into(), size: 72.0, color: "#ffffff".into(), ..Style::default() };
    let mut verse = TBox::new("Verse", 120.0, 110.0, 1680.0, 760.0, verse_style.clone(), "center");
    verse.fit = "shrink".into();
    let reference = TBox::new("Reference", 120.0, 900.0, 1680.0, 90.0, Style { size: 44.0, color: "#d9d9d9".into(), ..verse_style }, "center");
    crate::doc::Slide { boxes: vec![verse, reference], ..crate::doc::Slide::blank(crate::doc::Size { w: 1920.0, h: 1080.0 }) }
}

/// Which boxes hold the verse and the reference.
pub fn doc_roles(s: &crate::doc::Slide) -> (Option<usize>, Option<usize>) {
    // A box marked in the editor wins; then a telling name; then size. A box marked
    // for one role is never guessed for the other.
    let marked = |role: &str| s.boxes.iter().position(|b| b.role == role && !b.is_picture());
    // A box added in Edit to an item in a service is never guessed, unless there's no other.
    let only_added = s.boxes.iter().all(|b| b.added || b.is_picture());
    let open_for = |i: usize, other: &str| !s.boxes[i].is_picture() && s.boxes[i].role != other && (only_added || !s.boxes[i].added);
    let named = |words: &[&str], other: &str| (0..s.boxes.len()).find(|i| open_for(*i, other) && words.iter().any(|w| s.boxes[*i].name.to_lowercase().contains(w)));
    let area = |i: usize| s.boxes[i].w * s.boxes[i].h;
    let verse = marked("body")
        .or_else(|| named(&["verse", "scripture", "text", "body"], "reference"))
        .or_else(|| (0..s.boxes.len()).filter(|i| open_for(*i, "reference")).max_by(|a, b| area(*a).total_cmp(&area(*b))));
    // Once boxes are marked, an unmarked one is never guessed to be the reference.
    let any_marked = s.boxes.iter().any(|b| !b.role.is_empty());
    let reference = marked("reference")
        .or_else(|| named(&["reference", "ref", "citation", "passage"], "body").filter(|r| Some(*r) != verse))
        .or_else(|| if any_marked { None } else { (0..s.boxes.len()).filter(|i| open_for(*i, "body") && Some(*i) != verse).min_by(|a, b| area(*a).total_cmp(&area(*b))) });
    (verse, reference)
}

/// Builds a Church Show presentation for `spans`, styled like `template`'s first slide.
pub fn build(bible: &Bible, spans: &[Span], opts: &Options, template: Option<&crate::doc::Doc>) -> anyhow::Result<crate::doc::Doc> {
    use crate::doc::{self, Para, Run, Style};
    let verses = bible::verses_full(bible, spans);
    anyhow::ensure!(!verses.is_empty(), "no verses in that passage");
    anyhow::ensure!(verses.len() <= 1500, "that's too many verses for one presentation");
    let label = bible::label_all(bible, spans);
    let mut d = doc::Doc::new(&format!("{label} ({})", bible.abbrev));
    let proto = match template.and_then(|t| t.slides.iter().find(|s| !s.boxes.is_empty())) {
        Some(s) => {
            let t = template.unwrap();
            d.size = t.size;
            d.background = t.background.clone();
            d.transition = t.transition;
            s.clone()
        }
        None => default_slide(),
    };
    let (vi, ri) = doc_roles(&proto);
    let vi = vi.ok_or_else(|| anyhow::anyhow!("the template's first slide has no text box"))?;
    let style_of = |i: usize| {
        let l = doc::box_look(&proto.boxes[i]);
        (Style { font: l.font, size: l.size, color: l.color, bold: l.bold, italic: l.italic, script: "normal".into() }, l.align)
    };
    let (vstyle, valign) = style_of(vi);
    let rstyle = ri.map(style_of);
    let gid = doc::new_id();
    d.groups.push(doc::Group { id: gid.clone(), name: label.clone(), color: Some("#548cf2".into()) });
    for chunk in verses.chunks(opts.per_slide.clamp(1, 10)) {
        let mut s = proto.clone();
        s.id = doc::new_id();
        s.group = Some(gid.clone());
        s.label = String::new();
        s.notes = String::new();
        s.media = None;
        for b in &mut s.boxes {
            b.id = doc::new_id();
        }
        s.boxes[vi].paragraphs = chunk
            .iter()
            .map(|(_, _, v, t)| {
                let mut runs = Vec::new();
                if opts.numbers {
                    runs.push(Run { text: v.to_string(), style: Style { script: "super".into(), ..vstyle.clone() } });
                }
                runs.push(Run { text: t.clone(), style: vstyle.clone() });
                Para { align: valign.clone(), runs }
            })
            .collect();
        if let (Some(ri), Some((rs, ra))) = (ri, &rstyle) {
            let mut labels: Vec<String> = Vec::new();
            let mut start = 0;
            for i in 1..=chunk.len() {
                if i == chunk.len() || chunk[i].0 != chunk[start].0 {
                    let cv: Vec<(usize, usize)> = chunk[start..i].iter().map(|(_, c, v, _)| (*c, *v)).collect();
                    labels.push(chunk_label(bible, chunk[start].0, &cv));
                    start = i;
                }
            }
            let joined = labels.join("; ");
            let text = match (opts.reference, opts.version) {
                (true, true) => format!("{joined} ({})", bible.abbrev),
                (true, false) => joined,
                (false, _) => String::new(),
            };
            s.boxes[ri].paragraphs = if text.is_empty() { vec![] } else { vec![Para { align: ra.clone(), runs: vec![Run { text, style: rs.clone() }] }] };
        }
        d.slides.push(s);
    }
    Ok(d)
}

/// "John 3_16-18 (KJV)" style file name (without extension).
pub fn file_stem(d: &crate::doc::Doc) -> String {
    d.name.chars().map(|c| if matches!(c, ':' | '/' | '\\') { '_' } else { c }).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_bcog_slides() {
        let b = bible::load("KJV").unwrap();
        let spans = bible::parse_ref(&b, "John 3:16-18").unwrap();
        let d = build(&b, &spans, &Options { per_slide: 2, ..Default::default() }, None).unwrap();
        assert_eq!(d.name, "John 3:16-18 (KJV)");
        assert_eq!(file_stem(&d), "John 3_16-18 (KJV)");
        assert_eq!(d.slides.len(), 2);
        assert!(d.slides[0].text().contains("For God so loved the world"));
        assert!(d.slides[0].text().contains("John 3:16-17 (KJV)"));
        assert_eq!(d.slides[0].boxes[0].paragraphs[0].runs[0].style.script, "super");
        assert_eq!(d.slides[0].boxes[0].paragraphs[0].runs[0].text, "16");
        assert!(d.slides[1].text().contains("John 3:18 (KJV)"));
        // Without the version, and without the reference or numbers.
        let bare = build(&b, &spans, &Options { per_slide: 3, version: false, ..Default::default() }, None).unwrap();
        assert!(bare.slides[0].text().contains("John 3:16-18") && !bare.slides[0].text().contains("(KJV)"));
        let none = build(&b, &spans, &Options { reference: false, numbers: false, ..Default::default() }, None).unwrap();
        assert!(!none.slides[0].text().contains("John 3"));
        assert!(none.slides[0].text().starts_with("For God"));
        // Template look carries over.
        let mut tpl = d.clone();
        let s0 = tpl.slides[0].id.clone();
        let gold = crate::edit::TextLook { font: "Georgia".into(), size: 60.0, color: "#ffcc00".into(), bold: true, italic: false, align: "left".into(), valign: "top".into(), autosize: true };
        tpl.set_look(&s0, 0, &gold).unwrap();
        let r = build(&b, &bible::parse_ref(&b, "Rom 8:28").unwrap(), &Options::default(), Some(&tpl)).unwrap();
        assert_eq!(crate::doc::box_look(&r.slides[0].boxes[0]), gold);
    }
}
