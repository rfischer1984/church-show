//! Styled text: paragraphs of runs, each with a font, size, color and script.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba(pub f32, pub f32, pub f32, pub f32);

impl Rgba {
    pub const WHITE: Rgba = Rgba(1.0, 1.0, 1.0, 1.0);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub font: String,
    /// Points (RTF \fs is half-points).
    pub size: f32,
    pub color: Rgba,
    pub bold: bool,
    pub italic: bool,
    pub script: Script,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Script {
    #[default]
    Normal,
    Super,
    Sub,
}

impl Default for Style {
    fn default() -> Self {
        Style { font: String::new(), size: 12.0, color: Rgba::WHITE, bold: false, italic: false, script: Script::Normal }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paragraph {
    pub align: Align,
    pub runs: Vec<Run>,
}

impl Paragraph {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    /// The words to show as plain text (Stage, the slide list, the Remote): like `text`, with a space after a
    /// raised verse number so "¹⁶For" reads "16 For" instead of "16For".
    pub fn display_text(&self) -> String {
        let mut out = String::new();
        let mut after_number = false;
        for r in &self.runs {
            let raised = r.style.script == Script::Super;
            if after_number && !raised && !r.text.starts_with(char::is_whitespace) && !out.ends_with(char::is_whitespace) {
                out.push(' ');
            }
            out.push_str(&r.text);
            if !r.text.is_empty() {
                after_number = raised;
            }
        }
        out
    }
}

/// A uniform look for a whole text box.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub font: String,
    pub size: f32,
    pub color: Rgba,
    pub bold: bool,
    pub italic: bool,
    pub align: Align,
}

/// The look of a text box: its first run and paragraph (defaults when empty).
pub fn look_of(paragraphs: &[Paragraph]) -> Look {
    let first = paragraphs.iter().find(|p| !p.runs.is_empty());
    let run = first.and_then(|p| p.runs.iter().find(|r| r.style.script == Script::Normal).or(p.runs.first()));
    let st = run.map(|r| r.style.clone()).unwrap_or_default();
    Look {
        font: st.font,
        size: st.size,
        color: st.color,
        bold: st.bold,
        italic: st.italic,
        align: first.map(|p| p.align).unwrap_or_default(),
    }
}

/// Gives paragraphs a new look in place (keeping super/subscript runs).
pub fn restyle_paragraphs(paras: &mut Vec<Paragraph>, look: &Look) {
    let old = look_of(paras);
    let ratio = if old.size > 0.0 { look.size / old.size } else { 1.0 };
    if paras.is_empty() {
        paras.push(Paragraph { align: look.align, runs: vec![] });
    }
    for p in paras.iter_mut() {
        p.align = look.align;
        for r in &mut p.runs {
            let size = if r.style.script == Script::Normal { look.size } else { (r.style.size * ratio).max(1.0) };
            r.style = Style {
                font: look.font.clone(),
                size,
                color: look.color,
                bold: look.bold,
                italic: look.italic,
                script: r.style.script,
            };
        }
    }
}
