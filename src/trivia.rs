//! Bible trivia for loops before and after a service: question slides, each followed by
//! its answer. Verse questions use the words of the Bible chosen (any translation works);
//! the rest come from built-in lists (assets/trivia/questions.json) and the church's own
//! questions.
//!
//! A trivia item stores the questions it picked (their keys), so it shows the same ones
//! every time; `pick` chooses new ones, leaving out recent ones while it can.

use crate::bible::{self, Bible, BOOKS};
use serde::{Deserialize, Serialize};

/// One question: what's asked, the answer, and the choices when it's multiple choice.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    /// What it is ("book:John 3:16", "who:4", "mine:<id>"…), to rebuild it and to avoid repeats.
    pub key: String,
    /// "Which book of the Bible is this from?" ("" when the question is all in `body`).
    pub prompt: String,
    pub body: String,
    pub answer: String,
    /// Where it's from, or a note ("John 3:16").
    pub detail: String,
    /// Multiple choice (empty: none), and which one is right.
    pub choices: Vec<String>,
    pub correct: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Easy,
    #[default]
    Mixed,
    Hard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Builtin,
    Mine,
    #[default]
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Midnight,
    Gameshow,
    Parchment,
    Light,
    Kids,
}

impl Theme {
    pub const ALL: [Theme; 5] = [Theme::Midnight, Theme::Gameshow, Theme::Parchment, Theme::Light, Theme::Kids];
    pub fn label(self) -> &'static str {
        match self {
            Theme::Midnight => "Midnight",
            Theme::Gameshow => "Game Show",
            Theme::Parchment => "Parchment",
            Theme::Light => "Clean Light",
            Theme::Kids => "Kids",
        }
    }
}

/// A question the church wrote (Edit Questions in the Trivia folder).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Custom {
    pub id: String,
    pub question: String,
    pub answer: String,
    /// Wrong answers for multiple choice (it's multiple choice only with three).
    #[serde(default)]
    pub wrong: Vec<String>,
}

/// What to pick.
#[derive(Debug, Clone, Default)]
pub struct Want<'a> {
    pub count: usize,
    pub level: Level,
    pub kids: bool,
    pub choices: bool,
    pub source: Source,
    pub seed: u64,
    pub custom: &'a [Custom],
    /// Recently used keys, left out while there are enough others.
    pub avoid: &'a [String],
}

// ------------------------------------------------------------------ built-in content

#[derive(Deserialize, Default)]
struct Content {
    #[serde(default)]
    who_said: Vec<WhoSaid>,
    #[serde(default)]
    true_false: Vec<TrueFalse>,
    #[serde(default)]
    kids: Vec<KidQ>,
    #[serde(default)]
    hard_refs: Vec<String>,
}

#[derive(Deserialize)]
struct WhoSaid {
    #[serde(rename = "ref")]
    reference: String,
    speaker: String,
    #[serde(default)]
    others: Vec<String>,
    #[serde(default)]
    level: String,
}

#[derive(Deserialize)]
struct TrueFalse {
    statement: String,
    answer: bool,
    #[serde(default)]
    note: String,
    #[serde(default)]
    level: String,
}

#[derive(Deserialize)]
struct KidQ {
    question: String,
    answer: String,
    #[serde(default)]
    wrong: Vec<String>,
}

fn content() -> &'static Content {
    static C: std::sync::OnceLock<Content> = std::sync::OnceLock::new();
    C.get_or_init(|| serde_json::from_str(include_str!("../assets/trivia/questions.json")).unwrap_or_default())
}

/// Verses people know (references only; the words come from the Bible chosen).
const FAMILIAR: [&str; 48] = [
    "Genesis 1:1", "Genesis 1:27", "Exodus 20:3", "Joshua 1:9", "1 Samuel 16:7", "Psalm 23:1", "Psalm 46:10", "Psalm 118:24",
    "Psalm 119:105", "Psalm 121:1", "Proverbs 3:5", "Proverbs 22:6", "Ecclesiastes 3:1", "Isaiah 40:31", "Isaiah 9:6", "Isaiah 53:5",
    "Jeremiah 29:11", "Lamentations 3:22", "Micah 6:8", "Matthew 5:9", "Matthew 6:33", "Matthew 11:28", "Matthew 28:19",
    "Mark 10:27", "Mark 12:30", "Luke 1:37", "Luke 2:11", "John 1:1", "John 3:16", "John 8:32", "John 11:35", "John 14:6",
    "John 15:13", "Acts 1:8", "Romans 3:23", "Romans 6:23", "Romans 8:28", "Romans 12:2", "1 Corinthians 13:4", "1 Corinthians 13:13",
    "2 Corinthians 5:17", "Galatians 5:22", "Ephesians 2:8", "Philippians 4:13", "Hebrews 11:1", "James 1:22", "1 John 4:8", "Revelation 21:4",
];

/// A small repeatable shuffle (the same seed gives the same choices).
struct Rand(u64);

impl Rand {
    fn new(seed: u64, salt: &str) -> Rand {
        let mut h = seed ^ 0x9e37_79b9_7f4a_7c15;
        for b in salt.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        Rand(h | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

/// A verse's words, its reference ("John 3:16") and its book's index, if this Bible has it.
fn verse(b: &Bible, reference: &str) -> Option<(String, String, usize)> {
    let spans = bible::parse_refs(b, reference).ok()?;
    let v = bible::verses_full(b, &spans);
    let (book, _, _, text) = v.first()?;
    Some((text.trim().to_string(), bible::label_all(b, &spans), *book))
}

/// "For God so loved the world, …" with the last few words left for people to finish.
fn cut(text: &str) -> Option<(String, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() < 6 {
        return None;
    }
    let keep = (words.len() * 3 / 5).max(3);
    Some((format!("{} …", words[..keep].join(" ")), words[keep..].join(" ")))
}

fn level_ok(level: &str, want: Level) -> bool {
    match want {
        Level::Easy => level == "easy" || level.is_empty(),
        Level::Mixed => level != "hard",
        Level::Hard => level != "easy",
    }
}

/// `answer` and up to three wrong ones, in a shuffled order; returns them and where the
/// right one is.
fn choices(answer: &str, wrong: &[String], rng: &mut Rand) -> (Vec<String>, usize) {
    let mut all: Vec<String> = std::iter::once(answer.to_string()).chain(wrong.iter().filter(|w| *w != answer).take(3).cloned()).collect();
    rng.shuffle(&mut all);
    let correct = all.iter().position(|c| c == answer).unwrap_or(0);
    (all, correct)
}

/// `n` names from `pool` other than `not`.
fn others(pool: &[String], not: &str, n: usize, rng: &mut Rand) -> Vec<String> {
    let mut p: Vec<String> = pool.iter().filter(|x| *x != not).cloned().collect();
    p.dedup();
    rng.shuffle(&mut p);
    p.truncate(n);
    p
}

/// Makes the question a key names (None if this Bible or list doesn't have it).
pub fn make(b: &Bible, key: &str, multiple: bool, seed: u64, custom: &[Custom]) -> Option<Question> {
    let c = content();
    let mut rng = Rand::new(seed, key);
    let (kind, arg) = key.split_once(':')?;
    let base = |prompt: &str, body: String, answer: String, detail: String| Question { key: key.into(), prompt: prompt.into(), body, answer, detail, choices: vec![], correct: 0 };
    let mut q = match kind {
        "book" => {
            let (text, label, book) = verse(b, arg)?;
            let answer = b.books.get(book)?.name.clone();
            let books: Vec<String> = b.books.iter().map(|x| x.name.clone()).collect();
            let wrong = others(&books, &answer, 3, &mut rng);
            let mut q = base("Which book of the Bible is this from?", format!("“{text}”"), answer.clone(), label);
            (q.choices, q.correct) = choices(&answer, &wrong, &mut rng);
            q
        }
        "finish" => {
            let (text, label, _) = verse(b, arg)?;
            let (start, end) = cut(&text)?;
            // Other verses' endings as the wrong choices.
            let mut refs: Vec<&str> = FAMILIAR.iter().copied().chain(c.hard_refs.iter().map(String::as_str)).filter(|r| *r != arg).collect();
            rng.shuffle(&mut refs);
            let pool: Vec<String> = refs.into_iter().filter_map(|r| verse(b, r)).filter_map(|v| cut(&v.0).map(|x| x.1)).take(6).collect();
            let wrong = others(&pool, &end, 3, &mut rng);
            let mut q = base("Finish the verse", format!("“{start}”"), format!("… {end}"), label);
            let (ch, correct) = choices(&end, &wrong, &mut rng);
            q.choices = ch.into_iter().map(|e| format!("… {e}")).collect();
            q.correct = correct;
            q
        }
        "next" => {
            let i: usize = arg.parse().ok().filter(|i| i + 1 < BOOKS.len())?;
            let answer = BOOKS[i + 1].to_string();
            let near: Vec<String> = [i.checked_sub(1), Some(i + 2), Some(i + 3), Some(i + 4)].into_iter().flatten().filter_map(|j| BOOKS.get(j).map(|s| s.to_string())).collect();
            let wrong = others(&near, &answer, 3, &mut rng);
            let mut q = base("", format!("Which book comes right after {}?", BOOKS[i]), answer.clone(), String::new());
            (q.choices, q.correct) = choices(&answer, &wrong, &mut rng);
            q
        }
        "who" => {
            let w = c.who_said.get(arg.parse::<usize>().ok()?)?;
            let (text, label, _) = verse(b, &w.reference)?;
            let mut q = base("Who said it?", format!("“{text}”"), w.speaker.clone(), label);
            (q.choices, q.correct) = choices(&w.speaker, &w.others, &mut rng);
            q
        }
        "tf" => {
            let t = c.true_false.get(arg.parse::<usize>().ok()?)?;
            let answer = if t.answer { "True" } else { "False" };
            Question { choices: vec!["True".into(), "False".into()], correct: usize::from(!t.answer), ..base("True or false?", t.statement.clone(), answer.into(), t.note.clone()) }
        }
        "kid" => {
            let k = c.kids.get(arg.parse::<usize>().ok()?)?;
            let mut q = base("", k.question.clone(), k.answer.clone(), String::new());
            (q.choices, q.correct) = choices(&k.answer, &k.wrong, &mut rng);
            q
        }
        "mine" => {
            let m = custom.iter().find(|m| m.id == arg)?;
            let mut q = base("", m.question.clone(), m.answer.clone(), String::new());
            if m.wrong.len() >= 3 {
                (q.choices, q.correct) = choices(&m.answer, &m.wrong, &mut rng);
            }
            q
        }
        _ => return None,
    };
    // True or false always has its two choices; the rest only when asked for.
    if !multiple && kind != "tf" {
        q.choices.clear();
        q.correct = 0;
    }
    Some(q)
}

/// The keys a trivia item could use, a list per type (so a set mixes the types).
fn candidates(want: &Want) -> Vec<Vec<String>> {
    let c = content();
    let mut out: Vec<Vec<String>> = Vec::new();
    if want.source != Source::Mine {
        if want.kids {
            out.push((0..c.kids.len()).map(|i| format!("kid:{i}")).collect());
        } else {
            let verses: Vec<&str> = match want.level {
                Level::Easy => FAMILIAR.to_vec(),
                Level::Mixed => FAMILIAR.iter().copied().chain(c.hard_refs.iter().map(String::as_str).take(20)).collect(),
                Level::Hard => c.hard_refs.iter().map(String::as_str).collect(),
            };
            out.push(verses.iter().map(|r| format!("book:{r}")).collect());
            out.push(verses.iter().map(|r| format!("finish:{r}")).collect());
            out.push((0..BOOKS.len() - 1).map(|i| format!("next:{i}")).collect());
            out.push(c.who_said.iter().enumerate().filter(|(_, w)| level_ok(&w.level, want.level)).map(|(i, _)| format!("who:{i}")).collect());
            out.push(c.true_false.iter().enumerate().filter(|(_, t)| level_ok(&t.level, want.level)).map(|(i, _)| format!("tf:{i}")).collect());
        }
    }
    if want.source != Source::Builtin && !want.custom.is_empty() {
        out.push(want.custom.iter().map(|m| format!("mine:{}", m.id)).collect());
    }
    out.retain(|v| !v.is_empty());
    out
}

/// Picks `count` new questions: the types take turns, and recent ones go last.
pub fn pick(b: &Bible, want: &Want) -> Vec<Question> {
    let mut rng = Rand::new(want.seed, "pick");
    let mut groups = candidates(want);
    if groups.is_empty() {
        // "Mine" with none written yet: the built-in ones.
        groups = candidates(&Want { source: Source::Builtin, ..want.clone() });
    }
    for g in &mut groups {
        rng.shuffle(g);
        g.sort_by_key(|k| want.avoid.contains(k));
    }
    rng.shuffle(&mut groups);
    let count = want.count.clamp(1, 50);
    let multiple = want.choices || want.kids;
    let mut out = Vec::new();
    let mut tries = 0;
    while out.len() < count && groups.iter().any(|g| !g.is_empty()) && tries < count * 20 {
        for g in groups.iter_mut().filter(|g| !g.is_empty()) {
            if out.len() >= count {
                break;
            }
            tries += 1;
            let k = g.remove(0);
            out.extend(make(b, &k, multiple, want.seed, want.custom));
        }
    }
    out
}

/// The questions of a trivia item, from its stored keys.
pub fn rebuild(b: &Bible, keys: &[String], multiple: bool, seed: u64, custom: &[Custom]) -> Vec<Question> {
    keys.iter().filter_map(|k| make(b, k, multiple, seed, custom)).collect()
}

// ------------------------------------------------------------------ slides

/// The trivia as slides: each question, then its answer. With a style (a presentation's
/// first slide) the words go in its boxes; without one, the theme's own look. Each slide's
/// notes hold the answer, for the stage display.
pub fn build(qs: &[Question], theme: Theme, template: Option<&crate::doc::Doc>) -> anyhow::Result<crate::doc::Doc> {
    use crate::doc;
    anyhow::ensure!(!qs.is_empty(), "there are no trivia questions to show");
    let mut d = doc::Doc::new("Bible Trivia");
    let (ask_group, answer_group) = (doc::new_id(), doc::new_id());
    d.groups.push(doc::Group { id: ask_group.clone(), name: "Question".into(), color: Some("#f5b84d".into()) });
    d.groups.push(doc::Group { id: answer_group.clone(), name: "Answer".into(), color: Some("#54d9ac".into()) });
    let Some((t, proto)) = template.and_then(|t| t.slides.iter().find(|s| !s.boxes.is_empty()).map(|s| (t, s.clone()))) else {
        designed(&mut d, qs, theme, &ask_group, &answer_group)?;
        return Ok(d);
    };
    d.size = t.size;
    d.background = t.background.clone();
    d.transition = t.transition;
    let (main, label) = crate::scripture::doc_roles(&proto);
    let main = main.ok_or_else(|| anyhow::anyhow!("the style's first slide has no text box"))?;
    let total = qs.len();
    let join = |parts: &[&str]| parts.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n\n");
    for (n, q) in qs.iter().enumerate() {
        let letters: Vec<String> = q.choices.iter().enumerate().map(|(i, c)| format!("{}. {c}", (b'A' + i as u8) as char)).collect();
        let ask = join(&[&q.prompt, &q.body, &letters.join("\n")]);
        let answer = join(&[&q.answer, &q.detail]);
        for (group, text, tag) in [(&ask_group, ask, format!("Bible Trivia · {} of {total}", n + 1)), (&answer_group, answer, "Answer".to_string())] {
            let sid = push_copy(&mut d, &proto, group, &stage_note(q));
            d.set_text(&sid, main, &text)?;
            if let Some(l) = label.filter(|l| *l != main) {
                d.set_text(&sid, l, &tag)?;
            }
        }
    }
    Ok(d)
}

/// What the stage display shows under each trivia slide: the answer, ahead of time.
fn stage_note(q: &Question) -> String {
    if q.detail.is_empty() { format!("Answer: {}", q.answer) } else { format!("Answer: {} ({})", q.answer, q.detail) }
}

/// A copy of `proto` (new ids) at the end of `d`, in `group`; returns its id.
fn push_copy(d: &mut crate::doc::Doc, proto: &crate::doc::Slide, group: &str, notes: &str) -> String {
    let mut s = proto.clone();
    s.id = crate::doc::new_id();
    s.group = Some(group.to_string());
    s.label = String::new();
    s.notes = notes.to_string();
    s.media = None;
    for bx in &mut s.boxes {
        bx.id = crate::doc::new_id();
    }
    let sid = s.id.clone();
    d.slides.push(s);
    sid
}

/// A theme's colors and type.
struct Look {
    ask_bg: crate::doc::Fill,
    answer_bg: crate::doc::Fill,
    font: &'static str,
    ask_band: &'static str,
    ask_band_text: &'static str,
    answer_band: &'static str,
    answer_band_text: &'static str,
    prompt: &'static str,
    body: &'static str,
    detail: &'static str,
    choice: &'static str,
    choice_text: &'static str,
    right: &'static str,
    right_text: &'static str,
}

fn look(theme: Theme) -> Look {
    use crate::doc::Fill;
    let linear = |a: &str, b: &str| Fill::Gradient { kind: "linear".into(), angle: 135.0, stops: vec![(0.0, a.into()), (1.0, b.into())] };
    let radial = |a: &str, b: &str| Fill::Gradient { kind: "radial".into(), angle: 0.0, stops: vec![(0.0, a.into()), (1.0, b.into())] };
    match theme {
        Theme::Midnight => Look { ask_bg: linear("#0d1b33", "#2a1f4d"), answer_bg: linear("#0b2a2a", "#123b4a"), font: "Helvetica Neue", ask_band: "#f5b84d", ask_band_text: "#1a1405", answer_band: "#54d9ac", answer_band_text: "#05221a", prompt: "#f5c86a", body: "#ffffff", detail: "#8fe9c8", choice: "#26324a", choice_text: "#ffffff", right: "#54d9ac", right_text: "#05221a" },
        Theme::Gameshow => Look { ask_bg: radial("#d4145a", "#3a0a52"), answer_bg: radial("#1a9e6e", "#0a3a52"), font: "Helvetica Neue", ask_band: "#111111", ask_band_text: "#ffd23f", answer_band: "#111111", answer_band_text: "#3ddc84", prompt: "#ffd23f", body: "#ffffff", detail: "#ffd23f", choice: "#ffffff", choice_text: "#222222", right: "#3ddc84", right_text: "#0b2a16" },
        Theme::Parchment => Look { ask_bg: radial("#f7ecd2", "#d9c29a"), answer_bg: radial("#f3e6c4", "#cfb487"), font: "Georgia", ask_band: "#7a4f1d", ask_band_text: "#f7ecd2", answer_band: "#4f6b2a", answer_band_text: "#f7ecd2", prompt: "#7a4f1d", body: "#3b2a16", detail: "#7a4f1d", choice: "#fff8e6", choice_text: "#3b2a16", right: "#4f6b2a", right_text: "#f7ecd2" },
        Theme::Light => Look { ask_bg: Fill::Color { color: "#f5f7fb".into() }, answer_bg: Fill::Color { color: "#eef8f1".into() }, font: "Helvetica Neue", ask_band: "#14213d", ask_band_text: "#ffffff", answer_band: "#18a058", answer_band_text: "#ffffff", prompt: "#3a6ff7", body: "#14213d", detail: "#18a058", choice: "#ffffff", choice_text: "#14213d", right: "#18a058", right_text: "#ffffff" },
        Theme::Kids => Look { ask_bg: linear("#ffd23f", "#7b6cff"), answer_bg: linear("#7cf2b8", "#46b8ff"), font: "Arial Rounded MT Bold", ask_band: "#24124a", ask_band_text: "#ffd23f", answer_band: "#24124a", answer_band_text: "#7cf2b8", prompt: "#24124a", body: "#24124a", detail: "#24124a", choice: "#ffffff", choice_text: "#24124a", right: "#2bd67b", right_text: "#0b2a16" },
    }
}

/// The theme's own look: a strip naming the slide, the prompt, the question large, and
/// its choices (on the answer slide the right one lights up and the others fade).
fn designed(d: &mut crate::doc::Doc, qs: &[Question], theme: Theme, ask_group: &str, answer_group: &str) -> anyhow::Result<()> {
    use crate::doc::{Fill, Slide, Style, TBox};
    let l = look(theme);
    let kids = theme == Theme::Kids;
    let style = |size: f32, color: &str, bold: bool| Style { font: l.font.into(), size, color: color.into(), bold, ..Style::default() };
    let text_box = |name: &str, (x, y, w, h): (f32, f32, f32, f32), st: Style, fill: Option<&str>| {
        let mut b = TBox::new(name, x, y, w, h, st, "center");
        b.fill = fill.map(|c| Fill::Color { color: c.into() });
        b.fit = "shrink".into();
        b
    };
    let total = qs.len();
    for (n, q) in qs.iter().enumerate() {
        let has_choices = !q.choices.is_empty();
        let label = format!("{} · {} OF {total}", if kids { "KIDS TRIVIA" } else { "BIBLE TRIVIA" }, n + 1);
        for answer in [false, true] {
            let mut s = Slide { background: Some(if answer { l.answer_bg.clone() } else { l.ask_bg.clone() }), ..Slide::blank(d.size) };
            let mut texts: Vec<(String, String)> = Vec::new();
            let (band, band_text) = if answer { (l.answer_band, l.answer_band_text) } else { (l.ask_band, l.ask_band_text) };
            let mut strip = text_box("Label", (460.0, 50.0, 1000.0, 104.0), style(if kids { 64.0 } else { 58.0 }, band_text, true), Some(band));
            strip.fit = "none".into();
            strip.role = "reference".into();
            s.boxes.push(strip);
            texts.push(("Label".into(), if answer { "ANSWER".into() } else { label.clone() }));
            let top = if q.prompt.is_empty() { 200.0 } else { 310.0 };
            if !q.prompt.is_empty() {
                s.boxes.push(text_box("Prompt", (120.0, 180.0, 1680.0, 120.0), style(if kids { 96.0 } else { 86.0 }, l.prompt, true), None));
                texts.push(("Prompt".into(), q.prompt.clone()));
            }
            if has_choices {
                // The question above; the choices in a grid below.
                let mut main = text_box("Question", (120.0, top, 1680.0, 625.0 - top), style(if kids { 112.0 } else { 100.0 }, l.body, kids || q.prompt.is_empty()), None);
                main.role = "body".into();
                s.boxes.push(main);
                texts.push(("Question".into(), q.body.clone()));
                for (i, c) in q.choices.iter().enumerate() {
                    let (col, row) = (i % 2, i / 2);
                    let right = answer && i == q.correct;
                    let (bg, fg) = if right { (l.right, l.right_text) } else { (l.choice, l.choice_text) };
                    let mut b = text_box(&format!("Choice {i}"), (140.0 + col as f32 * 840.0, 645.0 + row as f32 * 165.0, 800.0, 145.0), style(if kids { 80.0 } else { 72.0 }, fg, true), Some(bg));
                    // On the answer slide the wrong ones fade.
                    if answer && !right {
                        b.opacity = 0.35;
                    }
                    s.boxes.push(b);
                    let letter = if q.choices.len() == 2 { String::new() } else { format!("{}   ", (b'A' + i as u8) as char) };
                    texts.push((format!("Choice {i}"), format!("{letter}{c}")));
                }
            } else if answer {
                let mut main = text_box("Answer", (120.0, 230.0, 1680.0, if q.detail.is_empty() { 680.0 } else { 560.0 }), style(if q.detail.is_empty() { 190.0 } else { 160.0 }, l.body, true), None);
                main.role = "body".into();
                s.boxes.push(main);
                texts.push(("Answer".into(), q.answer.clone()));
            } else {
                let mut main = text_box("Question", (120.0, top, 1680.0, 960.0 - top), style(if q.prompt.is_empty() { 130.0 } else { 116.0 }, l.body, q.prompt.is_empty()), None);
                main.role = "body".into();
                s.boxes.push(main);
                texts.push(("Question".into(), q.body.clone()));
            }
            // Where it's from (or a note), under the answer.
            if answer && !q.detail.is_empty() {
                s.boxes.push(text_box("Detail", (120.0, if has_choices { 975.0 } else { 820.0 }, 1680.0, 90.0), style(if kids { 64.0 } else { 58.0 }, l.detail, true), None));
                texts.push(("Detail".into(), q.detail.clone()));
            }
            let group = if answer { answer_group } else { ask_group };
            let sid = push_copy(d, &s, group, &stage_note(q));
            for (name, text) in texts {
                if let Some(i) = d.slides.last().and_then(|s| s.boxes.iter().position(|b| b.name == name)) {
                    d.set_text(&sid, i, &text)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kjv() -> Bible {
        (*crate::bible::load("KJV").unwrap()).clone()
    }

    fn want(level: Level, kids: bool, choices: bool) -> Want<'static> {
        Want { count: 12, level, kids, choices, source: Source::Builtin, seed: 7, custom: &[], avoid: &[] }
    }

    #[test]
    fn built_in_content_is_complete_and_its_verses_exist() {
        let c = content();
        let b = kjv();
        assert!(c.who_said.len() >= 30 && c.true_false.len() >= 30 && c.kids.len() >= 40 && c.hard_refs.len() >= 40);
        for w in &c.who_said {
            assert!(verse(&b, &w.reference).is_some(), "{}", w.reference);
            assert!(w.others.len() >= 3, "{}", w.reference);
        }
        for r in c.hard_refs.iter().map(String::as_str).chain(FAMILIAR) {
            assert!(verse(&b, r).is_some(), "{r}");
        }
        for k in &c.kids {
            assert!(k.wrong.len() >= 3 && !k.wrong.contains(&k.answer), "{}", k.question);
        }
    }

    #[test]
    fn picks_repeat_for_a_seed_and_mix_types() {
        let b = kjv();
        let a = pick(&b, &want(Level::Mixed, false, false));
        assert_eq!(a.len(), 12);
        assert_eq!(a, pick(&b, &want(Level::Mixed, false, false)), "same seed, same questions");
        let kinds: std::collections::HashSet<&str> = a.iter().map(|q| q.key.split(':').next().unwrap()).collect();
        assert!(kinds.len() >= 4, "{kinds:?}");
        let keys: Vec<String> = a.iter().map(|q| q.key.clone()).collect();
        assert_eq!(rebuild(&b, &keys, false, 7, &[]), a, "the stored keys give the same questions back");
    }

    #[test]
    fn kids_get_story_questions_with_four_choices() {
        let b = kjv();
        let a = pick(&b, &want(Level::Easy, true, false));
        assert!(a.iter().all(|q| q.key.starts_with("kid:")));
        assert!(a.iter().all(|q| q.choices.len() == 4 && q.choices[q.correct] == q.answer));
    }

    #[test]
    fn recent_questions_are_left_out_while_others_remain() {
        let b = kjv();
        let first: Vec<String> = pick(&b, &want(Level::Mixed, false, false)).into_iter().map(|q| q.key).collect();
        let w = Want { avoid: &first, ..want(Level::Mixed, false, false) };
        let second: Vec<String> = pick(&b, &w).into_iter().map(|q| q.key).collect();
        assert!(second.iter().all(|k| !first.contains(k)), "{first:?} / {second:?}");
    }

    #[test]
    fn your_own_questions_and_every_theme_build() {
        let b = kjv();
        let custom = vec![Custom { id: "a1".into(), question: "Who is our pastor?".into(), answer: "Pastor Dan".into(), wrong: vec!["Ann".into(), "Bo".into(), "Cy".into()] }];
        let w = Want { count: 3, level: Level::Mixed, kids: false, choices: true, source: Source::Mine, seed: 1, custom: &custom, avoid: &[] };
        let qs = pick(&b, &w);
        assert_eq!(qs[0].answer, "Pastor Dan");
        assert_eq!(qs[0].choices.len(), 4);
        for t in Theme::ALL {
            let d = build(&qs, t, None).unwrap();
            assert_eq!(d.slides.len(), qs.len() * 2);
            assert!(d.slides[0].notes.starts_with("Answer: "));
        }
    }

    #[test]
    fn finish_the_verse_leaves_the_end_off() {
        let (start, end) = cut("For God so loved the world, that he gave his only begotten Son").unwrap();
        assert!(start.ends_with('…'));
        assert!(end.ends_with("Son"));
        assert!(cut("Jesus wept.").is_none());
    }
}
