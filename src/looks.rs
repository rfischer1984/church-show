//! Screen templates ("looks"): restyle whatever slide is live with another
//! presentation's first slide, e.g. big centered text on the main screen and a
//! lower third on the live stream, from the same slides.
//!
//! A template is any Church Show presentation (.bcog).

use crate::doc::{self, Doc};
use crate::rtf::{self, Paragraph};
use crate::scene::Scene;
use crate::themes::is_reference;
use std::path::Path;

pub struct Template {
    doc: Doc,
    slide: doc::Slide,
    main: usize,
    reference: Option<usize>,
}

fn plain(p: &[Paragraph]) -> String {
    p.iter().map(|p| p.text()).collect::<Vec<_>>().join("\n").trim().to_string()
}

fn to_rtf_look(l: &crate::edit::TextLook) -> rtf::Look {
    rtf::Look {
        font: l.font.clone(),
        size: l.size,
        color: doc::rgba(&l.color),
        bold: l.bold,
        italic: l.italic,
        align: match l.align.as_str() {
            "center" => rtf::Align::Center,
            "right" => rtf::Align::Right,
            "justify" => rtf::Align::Justify,
            _ => rtf::Align::Left,
        },
    }
}

impl Template {
    /// Loads a template from a .bcog file.
    pub fn load(path: &Path) -> anyhow::Result<Template> {
        Self::from_doc(Doc::load(path)?)
    }

    pub fn from_doc(d: Doc) -> anyhow::Result<Template> {
        let slide = d.slides.iter().find(|s| !s.boxes.is_empty()).cloned().ok_or_else(|| anyhow::anyhow!("the template has no slide with a text box"))?;
        let (main, reference) = crate::scripture::doc_roles(&slide);
        let main = main.ok_or_else(|| anyhow::anyhow!("the template's first slide has no text box"))?;
        Ok(Template { doc: d, slide, main, reference })
    }

    /// Portable screen look geometry and styling. It contains no local paths,
    /// template words, or image, video, or audio bytes.
    pub fn rehearsal_preview(&self) -> serde_json::Value {
        use serde_json::json;
        fn solid(fill: Option<&doc::Fill>) -> Option<String> {
            match fill {
                Some(doc::Fill::Color { color }) => Some(doc::hex(doc::rgba(color))),
                _ => None,
            }
        }
        let background = self.slide.background.as_ref().or(self.doc.background.as_ref());
        let mut artwork_omitted = background.is_some_and(|fill| solid(Some(fill)).is_none());
        let mut boxes = Vec::new();
        for (index, b) in self.slide.boxes.iter().enumerate() {
            let role = if index == self.main { "body" } else if Some(index) == self.reference { "reference" } else { "shape" };
            if b.is_picture() || (role == "shape" && boxes.len() >= 14) {
                artwork_omitted = true;
                continue;
            }
            let look = doc::box_look(b);
            let fill = solid(b.fill.as_ref());
            artwork_omitted |= b.fill.is_some() && fill.is_none();
            boxes.push(json!({
                "role": role, "x": b.x, "y": b.y, "w": b.w, "h": b.h,
                "margins": b.margins, "opacity": b.opacity.clamp(0., 1.), "fill": fill,
                "font": look.font.chars().filter(|character| !character.is_control()).take(80).collect::<String>(),
                "size": look.size.clamp(1., 1000.), "color": doc::hex(doc::rgba(&look.color)),
                "bold": look.bold, "italic": look.italic, "align": look.align,
                "valign": b.valign, "fit": b.fit,
            }));
        }
        json!({
            "width": self.doc.size.w, "height": self.doc.size.h,
            "background": solid(background), "artwork_omitted": artwork_omitted, "boxes": boxes,
        })
    }

    /// The live slide `live`, laid out with this template.
    /// A slide without words (a picture, an announcement graphic) stays as it is, and a template
    /// without its own background keeps the slide's.
    /// A box added in Edit to an item in a service isn't its words: they take the template, and it's left out
    /// (unless the slide has nothing else).
    pub fn apply(&self, live: &Scene) -> Scene {
        let all = live.boxes.iter().filter(|b| !b.added).all(|b| plain(&b.paragraphs).is_empty());
        self.lay_out(live, |b| all || !b.added)
    }

    /// Like `apply`, and the boxes added in Edit stay where they are, as they are.
    pub fn apply_keeping_added(&self, live: &Scene) -> Scene {
        let mut out = self.lay_out(live, |b| !b.added);
        if live.boxes.iter().filter(|b| !b.added).any(|b| !plain(&b.paragraphs).is_empty()) {
            out.boxes.extend(live.boxes.iter().filter(|b| b.added).cloned().map(|mut b| {
                b.scale(out.width / live.width, out.height / live.height);
                b
            }));
        }
        out
    }

    /// `words`: the boxes whose words the template takes.
    fn lay_out(&self, live: &Scene, words: impl Fn(&crate::scene::TextBox) -> bool) -> Scene {
        let texts: Vec<&Vec<Paragraph>> = live.boxes.iter().filter(|b| words(b)).map(|b| &b.paragraphs).filter(|p| !plain(p).is_empty()).collect();
        let main_i = texts.iter().enumerate().max_by_key(|(_, p)| plain(p).len()).map(|(i, _)| i);
        if main_i.is_none() {
            return live.clone();
        }
        let ref_i = self.reference.and_then(|_| texts.iter().enumerate().filter(|(i, p)| Some(*i) != main_i && is_reference(&plain(p))).map(|(i, _)| i).next());
        let mut s = self.slide.clone();
        let mut set = |bi: usize, src: Option<&Vec<Paragraph>>| {
            let b = &mut s.boxes[bi];
            let look = to_rtf_look(&doc::box_look(b));
            b.paragraphs = match src {
                Some(p) => {
                    let mut p = p.clone();
                    rtf::restyle_paragraphs(&mut p, &look);
                    p.iter().map(doc::para_from_rtf).collect()
                }
                None => vec![],
            };
        };
        set(self.main, main_i.map(|i| texts[i]));
        if let Some(r) = self.reference {
            set(r, ref_i.map(|i| texts[i]));
        }
        // Words decide what shows: an empty body or reference box (and, on a slide
        // without words, every text box, e.g. a lower-third bar) is left out.
        // Pictures in the template (a logo, say) stay.
        let keep: Vec<bool> = s
            .boxes
            .iter()
            .enumerate()
            .map(|(i, b)| b.is_picture() || !b.text().trim().is_empty() || (main_i.is_some() && i != self.main && Some(i) != self.reference))
            .collect();
        let mut k = keep.iter();
        s.boxes.retain(|_| *k.next().unwrap());
        let mut out = self.doc.scene(&s);
        if out.background.is_none() {
            out.background = live.background.clone();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bible, edit, scripture};

    #[test]
    fn restyles_live_text_into_the_template() {
        let b = bible::load("KJV").unwrap();
        let live_doc = scripture::build(&b, &bible::parse_ref(&b, "John 3:16").unwrap(), &Default::default(), None).unwrap();
        let mut tpl = live_doc.clone();
        let s0 = tpl.slides[0].id.clone();
        tpl.set_frame(&s0, 0, edit::Frame { x: 60.0, y: 820.0, w: 1800.0, h: 200.0 }).unwrap();
        let gold = edit::TextLook { font: "Georgia".into(), size: 40.0, color: "#ffcc00".into(), bold: false, italic: false, align: "left".into(), valign: "middle".into(), autosize: false };
        tpl.set_look(&s0, 0, &gold).unwrap();
        let t = Template::from_doc(tpl).unwrap();
        let out = t.apply(&live_doc.scene(&live_doc.slides[0]));
        let main = out.boxes.iter().find(|b| b.paragraphs.iter().any(|p| p.text().contains("For God so loved"))).unwrap();
        assert_eq!(main.bounds.y, 820.0);
        assert_eq!(main.paragraphs[0].align, rtf::Align::Left);
        let run = main.paragraphs[0].runs.iter().find(|r| r.style.script == rtf::Script::Normal).unwrap();
        assert_eq!((run.style.font.as_str(), run.style.size), ("Georgia", 40.0));
        assert_eq!(main.paragraphs[0].runs[0].style.script, rtf::Script::Super);
        assert!(out.boxes.iter().any(|b| b.paragraphs.iter().any(|p| p.text() == "John 3:16 (KJV)")));
    }

    #[test]
    fn slides_without_words_leave_out_template_boxes() {
        let b = bible::load("KJV").unwrap();
        let live_doc = scripture::build(&b, &bible::parse_ref(&b, "John 3:16").unwrap(), &Default::default(), None).unwrap();
        let mut tpl = live_doc.clone();
        // A lower-third bar (filled, no words), the verse box and the reference box.
        let s0 = tpl.slides[0].id.clone();
        let mut bar = doc::TBox::new("Bar", 0.0, 800.0, 1920.0, 280.0, Default::default(), "center");
        bar.fill = Some(doc::Fill::Color { color: "#000000cc".into() });
        tpl.slides[0].boxes.insert(0, bar);
        tpl.set_role(&s0, 1, "body").unwrap();
        tpl.set_role(&s0, 2, "reference").unwrap();
        let t = Template::from_doc(tpl).unwrap();
        // Words: bar, verse and reference all show.
        let out = t.apply(&live_doc.scene(&live_doc.slides[0]));
        assert_eq!(out.boxes.len(), 3);
        // No words (a picture or blank slide): nothing from the template.
        let mut blank = doc::Doc::new("Blank");
        blank.slides.push(doc::Slide::blank(blank.size));
        let out = t.apply(&blank.scene(&blank.slides[0]));
        assert!(out.boxes.is_empty(), "{} boxes", out.boxes.len());
        // Words but no reference: the reference box is left out, the bar stays.
        let mut song = doc::Doc::new("Song");
        song.slides.push(doc::Slide::blank(song.size));
        let sid = song.slides[0].id.clone();
        song.slides[0].boxes.push(doc::TBox::new("Lyrics", 0.0, 0.0, 1920.0, 1080.0, Default::default(), "center"));
        song.set_text(&sid, 0, "Amazing grace how sweet the sound").unwrap();
        let out = t.apply(&song.scene(&song.slides[0]));
        assert_eq!(out.boxes.len(), 2);
    }

    #[test]
    fn a_box_added_in_a_service_stays_as_edit_shows_it() {
        let text = |name: &str, size: f32, added: bool| {
            let style = doc::Style { size, ..Default::default() };
            let mut b = doc::TBox::new(name, 100.0, 100.0, 1000.0, 200.0, style.clone(), "center");
            b.paragraphs = vec![doc::Para { align: "center".into(), runs: vec![doc::Run { text: name.into(), style }] }];
            b.added = added;
            b
        };
        let slide = |boxes: Vec<doc::TBox>| {
            let mut d = Doc::new("Live");
            d.slides.push(doc::Slide { boxes, ..doc::Slide::blank(d.size) });
            d.scene(&d.slides[0])
        };
        let mut tpl = Doc::new("Big");
        tpl.slides.push(doc::Slide { boxes: vec![text("Text", 118.0, false)], ..doc::Slide::blank(tpl.size) });
        let t = Template::from_doc(tpl).unwrap();
        let shown = |s: &Scene| s.boxes.iter().map(|b| (b.paragraphs[0].text(), b.paragraphs[0].runs[0].style.size)).collect::<Vec<_>>();

        // A song or passage: its words take the template, the box doesn't, even with more words in it.
        let song = slide(vec![text("Amazing", 80.0, false), text("Words added in Edit", 72.0, true)]);
        assert_eq!(shown(&t.apply_keeping_added(&song)), [("Amazing".to_string(), 118.0), ("Words added in Edit".to_string(), 72.0)]);
        // A live stream screen's own template shows the item's words.
        assert_eq!(shown(&t.apply(&song)), [("Amazing".to_string(), 118.0)]);
        // A picture with words added: nothing for the template to take.
        let picture = slide(vec![text("Words added in Edit", 72.0, true)]);
        assert_eq!(shown(&t.apply_keeping_added(&picture)), [("Words added in Edit".to_string(), 72.0)]);
        assert_eq!(shown(&t.apply(&picture)), [("Words added in Edit".to_string(), 118.0)]);

        // The song's words keep going in their own box when a slide like this one is its look.
        let mut look = Doc::new("Look");
        look.slides.push(doc::Slide { boxes: vec![text("Lyrics", 80.0, false), text("Text", 72.0, true)], ..doc::Slide::blank(look.size) });
        assert_eq!(scripture::doc_roles(&look.slides[0]), (Some(0), None));
        look.slides[0].boxes.remove(0);
        assert_eq!(scripture::doc_roles(&look.slides[0]).0, Some(0), "the only box left takes them");
    }

    #[test]
    fn marked_boxes_beat_guessing() {
        let mut d = doc::Doc::new("T");
        d.slides.push(doc::Slide::blank(d.size));
        let sid = d.slides[0].id.clone();
        for (n, h) in [("A", 100.0), ("B", 600.0), ("C", 50.0)] {
            d.slides[0].boxes.push(doc::TBox::new(n, 0.0, 0.0, 1000.0, h, Default::default(), "center"));
        }
        assert_eq!(scripture::doc_roles(&d.slides[0]), (Some(1), Some(2)));
        d.set_role(&sid, 0, "body").unwrap();
        assert_eq!(scripture::doc_roles(&d.slides[0]), (Some(0), None));
        d.set_role(&sid, 2, "reference").unwrap();
        d.set_role(&sid, 1, "body").unwrap();
        assert_eq!(scripture::doc_roles(&d.slides[0]), (Some(1), Some(2)));
        assert_eq!(d.slides[0].boxes[0].role, "");
        // Only a reference marked: the words never go into it, even if it's the biggest.
        let mut e = doc::Doc::new("T2");
        e.slides.push(doc::Slide::blank(e.size));
        let eid = e.slides[0].id.clone();
        for (n, h) in [("Text 1", 600.0), ("Text 2", 100.0)] {
            e.slides[0].boxes.push(doc::TBox::new(n, 0.0, 0.0, 1000.0, h, Default::default(), "center"));
        }
        e.set_role(&eid, 0, "reference").unwrap();
        assert_eq!(scripture::doc_roles(&e.slides[0]), (Some(1), Some(0)));
    }

    #[test]
    fn reference_detection() {
        assert!(is_reference("John 3:16 (KJV)"));
        assert!(is_reference("Psalm 23"));
        assert!(!is_reference("For God so loved the world, that he gave his only begotten Son"));
        assert!(!is_reference("Welcome"));
    }
}
