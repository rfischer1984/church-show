//! Matching what was heard: Bible references said aloud ("John chapter three verse sixteen") and sung or read words
//! against slides, for Listen. Pure text in, answers out, so it's tested with written
//! transcripts.

use crate::bible::BOOKS;

/// Chapters in each book (same order as BOOKS), to read "828" after Romans as 8:28.
const CHAPTERS: [u32; 66] = [
    50, 40, 27, 36, 34, 24, 21, 4, 31, 24, 22, 25, 29, 36, 10, 13, 10, 42, 150, 31, 12, 8, 66, 52, 5, 48, 12, 14, 3, 9, 1,
    4, 7, 3, 3, 3, 2, 14, 4, 28, 16, 24, 21, 28, 16, 16, 13, 6, 6, 4, 4, 5, 3, 6, 4, 3, 1, 13, 5, 5, 3, 5, 1, 1, 1, 22,
];
const SPOKEN: [(&str, usize); 6] =
    [("psalm", 18), ("song of songs", 21), ("songs", 21), ("revelations", 65), ("the acts", 43), ("acts of the apostles", 43)];
/// Books that are also everyday words or names: only taken with "chapter", "verse" or a chapter:verse.
const COMMON: [&str; 10] = ["mark", "john", "james", "job", "acts", "numbers", "jude", "ruth", "judges", "titus"];

/// A reference heard in the words, as the Scripture tab would type it ("John 3:16-18"), and the word it ends at.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub reference: String,
    pub end_word: usize,
}

/// Turns spoken numbers into digits: "twenty three" → "23", "first" → "1", "one hundred nineteen" → "119".
/// "3:16" and "3.16" stay as they are (the speech engine often writes them like that).
pub fn digits(text: &str) -> Vec<String> {
    let unit = |w: &str| -> Option<u32> {
        Some(match w {
            "zero" => 0, "one" | "first" => 1, "two" | "second" => 2, "three" | "third" => 3, "four" | "fourth" => 4,
            "five" | "fifth" => 5, "six" | "sixth" => 6, "seven" | "seventh" => 7, "eight" | "eighth" => 8,
            "nine" | "ninth" => 9, "ten" | "tenth" => 10, "eleven" | "eleventh" => 11, "twelve" | "twelfth" => 12,
            "thirteen" => 13, "fourteen" => 14, "fifteen" => 15, "sixteen" => 16, "seventeen" => 17, "eighteen" => 18,
            "nineteen" => 19, _ => return None,
        })
    };
    let tens = |w: &str| -> Option<u32> {
        Some(match w { "twenty" => 20, "thirty" => 30, "forty" => 40, "fifty" => 50, "sixty" => 60, "seventy" => 70, "eighty" => 80, "ninety" => 90, _ => return None })
    };
    let words: Vec<String> = text
        .to_lowercase()
        .replace(['–', '—'], " - ")
        .split(|c: char| c.is_whitespace() || (c.is_ascii_punctuation() && !matches!(c, ':' | '-' | '\'')))
        .flat_map(|w| {
            // "16-18" and "3:16-18" stay one word; a lone "-" stays as "-".
            let w = w.trim_matches('\'');
            let w = w.strip_suffix("st").or(w.strip_suffix("nd")).or(w.strip_suffix("rd")).or(w.strip_suffix("th")).filter(|d| d.chars().all(|c| c.is_ascii_digit()) && !d.is_empty()).unwrap_or(w);
            // "twenty-three" is one number; "16-18" (or a lone "-") is a range.
            let joiner = if w.chars().any(|c| c.is_ascii_digit()) || w == "-" { " - " } else { " " };
            (!w.is_empty()).then(|| w.split('-').filter(|p| !p.is_empty() || w == "-").collect::<Vec<_>>().join(joiner)).into_iter().flat_map(|s| s.split(' ').filter(|p| !p.is_empty()).map(str::to_string).collect::<Vec<_>>())
        })
        .filter(|w| !w.is_empty())
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        let mut n: Option<u32> = None;
        let mut j = i;
        if let Some(t) = tens(w) {
            n = Some(t);
            j += 1;
            if let Some(u) = words.get(j).and_then(|x| unit(x)).filter(|&u| (1..10).contains(&u)) {
                n = Some(t + u);
                j += 1;
            }
        } else if let Some(u) = unit(w) {
            n = Some(u);
            j += 1;
        }
        // "one hundred (and) nineteen"
        if let Some(h) = n.filter(|&h| h < 10)
            && words.get(j).map(String::as_str) == Some("hundred")
        {
            let mut k = j + 1;
            if words.get(k).map(String::as_str) == Some("and") {
                k += 1;
            }
            let rest = digits(&words[k..(k + 2).min(words.len())].join(" "));
            let tail = rest.first().and_then(|r| r.parse::<u32>().ok()).filter(|&r| r < 100);
            n = Some(h * 100 + tail.unwrap_or(0));
            j = if tail.is_some() { k + if words.get(k).and_then(|x| tens(x)).is_some() && words.get(k + 1).and_then(|x| unit(x)).is_some() { 2 } else { 1 } } else { j + 1 };
        }
        match n {
            Some(n) => {
                out.push(n.to_string());
                i = j;
            }
            None => {
                out.push(w.to_string());
                i += 1;
            }
        }
    }
    out
}

/// References said aloud in `text`, in the order they were said.
pub fn references(text: &str) -> Vec<Heard> {
    let w = digits(text);
    let num = |s: Option<&String>| s.and_then(|s| s.parse::<u32>().ok());
    let mut found = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let Some((book, after)) = book_at(&w, i) else {
            i += 1;
            continue;
        };
        let mut j = after;
        let said_chapter = w.get(j).map(String::as_str) == Some("chapter");
        if said_chapter {
            j += 1;
        }
        // "3:16" written by the speech engine.
        let (chapter, mut verse) = match w.get(j).and_then(|s| s.split_once(':')) {
            Some((c, v)) => (c.parse::<u32>().ok(), v.parse::<u32>().ok()),
            None => match num(w.get(j)) {
                // "828" run together: the one way to split it that the book has the chapter for.
                Some(n) if n > CHAPTERS[book] && !said_chapter => {
                    let s = n.to_string();
                    let fits: Vec<(u32, u32)> = (1..s.len())
                        .filter(|&k| !s[k..].starts_with('0'))
                        .filter_map(|k| Some((s[..k].parse().ok()?, s[k..].parse().ok()?)))
                        .filter(|&(c, _)| c >= 1 && c <= CHAPTERS[book])
                        .collect();
                    match fits.as_slice() {
                        [(c, v)] => (Some(*c), Some(*v)),
                        _ => (None, None),
                    }
                }
                n => (n, None),
            },
        };
        let Some(chapter) = chapter else {
            i = after;
            continue;
        };
        j += 1;
        let mut said_verse = verse.is_some();
        if verse.is_none() {
            let mut k = j;
            if matches!(w.get(k).map(String::as_str), Some("verse" | "verses" | "vs" | "and" | "at")) {
                said_verse = w[k].starts_with("verse");
                k += 1;
                if matches!(w.get(k).map(String::as_str), Some("verse" | "verses")) {
                    said_verse = true;
                    k += 1;
                }
            }
            // "John three sixteen": a second number straight after the chapter is the verse.
            if let Some(v) = num(w.get(k)).filter(|_| said_verse || k == j) {
                verse = Some(v);
                said_verse = true;
                j = k + 1;
            }
        }
        let mut to = None;
        if verse.is_some() && matches!(w.get(j).map(String::as_str), Some("through" | "thru" | "to" | "-")) {
            let mut k = j + 1;
            if matches!(w.get(k).map(String::as_str), Some("verse" | "verses")) {
                k += 1;
            }
            if let Some(t) = num(w.get(k)).filter(|&t| Some(t) > verse) {
                to = Some(t);
                j = k + 1;
            }
        }
        let name = BOOKS[book];
        let common = COMMON.contains(&name.to_lowercase().as_str());
        if (common && !said_chapter && !said_verse) || chapter == 0 || chapter > CHAPTERS[book] {
            i = after;
            continue;
        }
        let reference = match (verse, to) {
            (Some(v), Some(t)) => format!("{name} {chapter}:{v}-{t}"),
            (Some(v), None) => format!("{name} {chapter}:{v}"),
            _ => format!("{name} {chapter}"),
        };
        found.push(Heard { reference, end_word: j });
        i = j;
    }
    found
}

/// The book named at word `i` ("1 corinthians", "first corinthians", "song of solomon", "psalm"), and the word after.
fn book_at(w: &[String], i: usize) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut consider = |name: &str, book: usize| {
        let parts: Vec<&str> = name.split(' ').collect();
        let fits = parts.iter().enumerate().all(|(k, p)| w.get(i + k).is_some_and(|x| x == p || (p.len() > 4 && x.trim_end_matches('s') == p.trim_end_matches('s'))));
        if fits && best.is_none_or(|(_, e)| i + parts.len() > e) {
            best = Some((book, i + parts.len()));
        }
    };
    for (b, name) in BOOKS.iter().enumerate() {
        consider(&name.to_lowercase(), b);
    }
    for (name, b) in SPOKEN {
        consider(name, b);
    }
    best
}

/// Words for comparing: lower case, letters and digits only.
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| w.trim_matches('\'').to_lowercase().replace('\'', ""))
        .filter(|w| !w.is_empty())
        .collect()
}

/// Two words heard and written count as the same when they're equal, or long and nearly equal (one letter off),
/// since speech engines mishear endings ("praises"/"praise", "thy"/"thine" don't match: too short).
fn same(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if a.len() < 4 || b.len() < 4 {
        return false;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    // One letter added, removed or changed.
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        match a.len().cmp(&b.len()) {
            std::cmp::Ordering::Greater => i += 1,
            std::cmp::Ordering::Less => j += 1,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

/// How many words of `heard` appear in `slide` in the same order (longest common run, allowing gaps).
pub fn in_order(heard: &[String], slide: &[String]) -> usize {
    let mut row = vec![0usize; slide.len() + 1];
    for h in heard {
        let mut prev = 0;
        for (k, s) in slide.iter().enumerate() {
            let keep = row[k + 1];
            row[k + 1] = if same(h, s) { prev + 1 } else { row[k + 1].max(row[k]) };
            prev = keep;
        }
    }
    row[slide.len()]
}

/// The best slide among `slides` for the words just heard: its index and how sure (0–1: the share of the heard words
/// found on it in order). None when nothing fits at least `min_words` words, or two different slides fit equally
/// (then it would be a guess). Slides with the same words (a chorus sung again) count as one: the first one at or
/// after `from` wins, else the last one before it.
pub fn best_slide(heard: &[String], slides: &[Vec<String>], from: usize, min_words: usize) -> Option<(usize, f32)> {
    if heard.is_empty() {
        return None;
    }
    let mut scored: Vec<(usize, usize)> = slides.iter().enumerate().map(|(i, s)| (i, in_order(heard, s))).filter(|&(_, n)| n >= min_words).collect();
    let top = scored.iter().map(|&(_, n)| n).max()?;
    scored.retain(|&(_, n)| n == top);
    let first_text = &slides[scored[0].0];
    if scored.iter().any(|&(i, _)| slides[i] != *first_text) {
        return None;
    }
    // The first copy at or after `from`, else the nearest one before it (a chorus sung once more).
    let pick = scored.iter().map(|&(i, _)| i).find(|&i| i >= from).or_else(|| scored.iter().map(|&(i, _)| i).rfind(|&i| i < from))?;
    Some((pick, top as f32 / heard.len() as f32))
}

/// Three words in a row, as one number, for finding where heard words come from.
fn triples(words: &[String]) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    words
        .windows(3)
        .map(|w| {
            // "sounds" and "sound" are the same word here (speech engines often add or drop an s).
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for x in w {
                (if x.len() > 3 { x.strip_suffix('s').unwrap_or(x) } else { x }).hash(&mut h);
            }
            h.finish()
        })
        .collect()
}

/// Word triples → where they come from, sorted for lookup. A triple found in more than `common` places ("and the
/// lord", "i will praise") says nothing, so it's left out.
fn index_of(places: impl Iterator<Item = (u32, Vec<String>)>, common: usize) -> Vec<(u64, u32)> {
    let mut all: Vec<(u64, u32)> = places.flat_map(|(at, w)| triples(&w).into_iter().map(move |t| (t, at))).collect();
    all.sort_unstable();
    all.dedup();
    let mut out = Vec::with_capacity(all.len());
    for run in all.chunk_by(|a, b| a.0 == b.0) {
        if run.len() <= common {
            out.extend_from_slice(run);
        }
    }
    out
}

/// For each place, how many different triples of `heard` it has.
fn hits(index: &[(u64, u32)], heard: &[String]) -> Vec<(u32, usize)> {
    let mut t = triples(heard);
    t.sort_unstable();
    t.dedup();
    let mut count: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for k in t {
        let from = index.partition_point(|e| e.0 < k);
        for e in index[from..].iter().take_while(|e| e.0 == k) {
            *count.entry(e.1).or_default() += 1;
        }
    }
    let mut v: Vec<(u32, usize)> = count.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// A song as Listen knows it: its title and the words of each slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub slides: Vec<Vec<String>>,
}

impl Song {
    /// From the library: slides as the Lyrics tab makes them (in the song's order).
    pub fn from_library(s: &crate::library::Song) -> Song {
        let slides = crate::library::sections_in_order(&s.lyrics, &s.order, 4).into_iter().flat_map(|sec| sec.slides).map(|t| words(&t)).collect();
        Song { id: s.id.clone(), title: s.title.clone(), slides }
    }
}

/// Every song in the library, to find the one being sung without knowing what's planned.
pub struct Songs {
    pub songs: Vec<Song>,
    index: Vec<(u64, u32)>,
}

/// Triples a song must share with what was heard before Listen names it.
pub const SONG_TRIPLES: usize = 4;

impl Songs {
    pub fn new(songs: Vec<Song>) -> Songs {
        let index = index_of(songs.iter().enumerate().map(|(i, s)| (i as u32, s.slides.concat())), 6);
        Songs { songs, index }
    }

    /// The song whose start (its first slide, or the first slide of a verse or chorus) is what was just sung, as soon
    /// as only one song starts that way: "amazing" alone finds Amazing Grace if no other song starts with it. The words
    /// must reach the end of what was heard (the singing goes on), and a lone word needs 5 letters or more.
    /// When several songs start that way, the one in the service (`service`: its item titles) wins if only one is.
    pub fn start(&self, look: &[String], service: &[String]) -> Option<(usize, usize)> {
        // The last word may be cut off mid-word ("amaze" for "amazing").
        let begins = |heard: &str, written: &str| {
            same(heard, written) || {
                let common = heard.chars().zip(written.chars()).take_while(|(a, b)| a == b).count();
                common >= 4 && common * 10 >= heard.chars().count() * 7
            }
        };
        for from in 0..look.len() {
            let said = &look[from..];
            if said.len() == 1 && said[0].chars().count() < 5 {
                continue;
            }
            let found: Vec<(usize, usize)> = self
                .songs
                .iter()
                .enumerate()
                .filter_map(|(i, song)| {
                    let slide = song.slides.iter().position(|sl| {
                        sl.len() >= said.len()
                            && said.iter().zip(sl).enumerate().all(|(k, (h, w))| if k + 1 == said.len() { begins(h, w) } else { same(h, w) })
                    })?;
                    Some((i, slide))
                })
                .collect();
            match found.as_slice() {
                [one] => return Some(*one),
                [] => continue,
                // Several songs start this way: the one in the service, else more words are needed (and a shorter
                // tail won't be any better).
                many => return self.in_service(many, service),
            }
        }
        None
    }

    /// The only one of `candidates` (song, slide) whose song is an item of the service.
    fn in_service(&self, candidates: &[(usize, usize)], service: &[String]) -> Option<(usize, usize)> {
        let mut inside = candidates.iter().filter(|(i, _)| service.iter().any(|t| t.eq_ignore_ascii_case(&self.songs[*i].title)));
        match (inside.next(), inside.next()) {
            (Some(one), None) => Some(*one),
            _ => None,
        }
    }

    /// The song being sung, the slide it's on, and how many word triples matched, when one song clearly fits
    /// better than any other, or when it's the only one of the songs that fit about as well that's in the service.
    pub fn find(&self, heard: &[String], service: &[String]) -> Option<(usize, usize, usize)> {
        let h = hits(&self.index, heard);
        let (mut best, n) = *h.first()?;
        let second = h.get(1).map_or(0, |x| x.1);
        if n < SONG_TRIPLES - 1 {
            return None;
        }
        // Fewer triples do when no other song has any.
        if (n < SONG_TRIPLES && second > 0) || n < second * 2 {
            let close: Vec<(usize, usize)> = h.iter().take_while(|x| x.1 * 2 > n).map(|x| (x.0 as usize, 0)).collect();
            best = self.in_service(&close, service)?.0 as u32;
        }
        let song = &self.songs[best as usize];
        let (slide, _) = best_slide(heard, &song.slides, 0, 4)?;
        Some((best as usize, slide, n))
    }
}

/// The whole Bible by word triples, to find a passage being read with no reference said.
pub struct Verses {
    books: Vec<String>,
    /// (book, chapter, verse), 0-based, in Bible order.
    places: Vec<(u16, u16, u16)>,
    index: Vec<(u64, u32)>,
}

/// Triples a verse must share with what was heard before Listen names it.
pub const VERSE_TRIPLES: usize = 4;

impl Verses {
    pub fn new(bible: &crate::bible::Bible) -> Verses {
        let books = bible.books.iter().map(|b| b.name.clone()).collect();
        let mut places = Vec::new();
        let mut texts = Vec::new();
        for (b, book) in bible.books.iter().enumerate() {
            for (c, ch) in book.chapters.iter().enumerate() {
                for (v, t) in ch.iter().enumerate() {
                    places.push((b as u16, c as u16, v as u16));
                    texts.push(words(t));
                }
            }
        }
        let index = index_of(texts.into_iter().enumerate().map(|(i, w)| (i as u32, w)), 12);
        Verses { books, places, index }
    }

    /// "John 3:16" or "Romans 8:28-29", as the Scripture tab takes it.
    pub fn reference(&self, (b, c, v, last): (usize, usize, usize, usize)) -> String {
        let book = self.books.get(b).map(String::as_str).unwrap_or("");
        if last > v { format!("{book} {}:{}-{}", c + 1, v + 1, last + 1) } else { format!("{book} {}:{}", c + 1, v + 1) }
    }

    /// The verses being read, as (book, chapter, first verse, last verse), 0-based. Two verses next to each other
    /// both heard read count together; anything else that fits about as well makes it a guess, so None.
    pub fn find(&self, heard: &[String]) -> Option<(usize, usize, usize, usize)> {
        self.find_counted(heard).map(|(p, _)| p)
    }

    /// `find`, with how many word triples matched.
    pub fn find_counted(&self, heard: &[String]) -> Option<((usize, usize, usize, usize), usize)> {
        let h = hits(&self.index, heard);
        let (best, n) = *h.first()?;
        if n < VERSE_TRIPLES {
            return None;
        }
        let near = |i: u32| {
            let (a, b) = (self.places[best as usize], self.places[i as usize]);
            a.0 == b.0 && a.1 == b.1 && a.2.abs_diff(b.2) == 1
        };
        let (mut first, mut last) = (best, best);
        for &(i, m) in &h[1..] {
            if near(i) && m * 2 >= VERSE_TRIPLES {
                first = first.min(i);
                last = last.max(i);
            } else if m * 4 >= n * 3 {
                return None;
            }
        }
        let (b, c, v) = self.places[first as usize];
        Some(((b as usize, c as usize, v as usize, self.places[last as usize].2 as usize), n))
    }
}

/// The speech engine's notes taken out: "♪", "(coughs)", "[BLANK_AUDIO]", "*music*".
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut skip: Option<char> = None;
    for ch in text.chars() {
        match (skip, ch) {
            (Some(end), c) if c == end => skip = None,
            (Some(_), _) => {}
            (None, '(') => skip = Some(')'),
            (None, '[') => skip = Some(']'),
            (None, '*') => skip = Some('*'),
            (None, '♪' | '♫' | '🎵' | '🎶') => out.push(' '),
            (None, c) => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The last `n` words.
fn tail(w: &[String], n: usize) -> Vec<String> {
    w[w.len().saturating_sub(n)..].to_vec()
}

/// What Listen thinks should be on screen next.
#[derive(Debug, Clone, PartialEq)]
pub enum Guess {
    /// A later slide of the item on screen (its index in `OnScreen::slides`).
    Slide(usize),
    /// A song from the library (index in `Songs::songs`) and the slide being sung.
    Song { song: usize, slide: usize },
    /// A passage, as the Scripture tab takes it ("John 3:16-18").
    Passage(String),
}

/// The item on screen: the words of each of its slides and the one showing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnScreen {
    pub title: String,
    pub slides: Vec<Vec<String>>,
    pub at: usize,
    /// The titles of the items in what's on Main (the service), to choose between songs that sound the same.
    pub service: Vec<String>,
}

/// Seconds before Listen offers the same thing again (after it was offered, taken or closed).
pub const QUIET_SECS: f64 = 30.0;
/// The same for a slide of the item on screen.
pub const SLIDE_QUIET_SECS: f64 = 4.0;

/// Listen's judgement over time: what it heard lately, what it's waiting to hear again, what it offered.
#[derive(Default)]
pub struct Ears {
    /// The last few looks' words (each look overlaps the one before).
    recent: std::collections::VecDeque<String>,
    pending: Option<Guess>,
    offered: Vec<(Guess, f64)>,
    /// How many times the end of the slide on screen has been sung since it went up, for slides that repeat their
    /// last line ("…in the name of Jesus" three times): (item title, slide, times, ending now, when last counted).
    ending: (String, usize, usize, bool, f64),
    /// The slide last offered because the end of the one before was sung (it goes up before its words).
    ahead: Option<usize>,
    /// When the end of the slide on screen was first heard (its last time), and whether it's been heard long enough.
    end_heard: Option<f64>,
    end_done: bool,
}

/// After the last words of a slide are first heard, how long before the next slide goes up, so the line has finished
/// (the operator asked for a slight delay: it went up while the last words were still being sung).
pub const END_HOLD_SECS: f64 = 0.5;

/// The newest words that fit `slide` (allowing one miss): what's been sung of it so far.
fn sung_of<'a>(look: &'a [String], slide: &[String]) -> &'a [String] {
    let k = (1..=look.len()).take_while(|&n| in_order(&look[look.len() - n..], slide) + 1 >= n).last().unwrap_or(0);
    &look[look.len() - k..]
}

/// Two endings closer together than this are the same one (a line takes longer than this to sing).
const ENDING_GAP_SECS: f64 = 1.0;

/// How many times `phrase` is on `slide`, word for word.
fn times(phrase: &[String], slide: &[String]) -> usize {
    if phrase.is_empty() {
        return 0;
    }
    slide.windows(phrase.len()).filter(|w| w.iter().zip(phrase).all(|(a, b)| same(a, b))).count()
}

/// The words just heard end the way `slide` ends.
fn ends_like(look: &[String], slide: &[String]) -> bool {
    look.len() >= 3
        && slide.len() >= 4
        && in_order(&tail(look, 2), &tail(slide, 2)) == 2
        && in_order(&tail(look, 4), &tail(slide, 4)) >= 3
}

impl Ears {
    /// One look's words (from the speech engine) at `now` seconds. Returns a guess to offer, if any.
    /// A reference said aloud is offered at once; anything worked out from the words must be heard in two looks in a
    /// row. Nothing already offered in the last `QUIET_SECS` is offered again.
    pub fn hear(&mut self, text: &str, now: f64, screen: &OnScreen, songs: &Songs, verses: Option<&Verses>) -> Option<Guess> {
        let text = clean(text);
        self.recent.push_back(text.clone());
        while self.recent.len() > 4 {
            self.recent.pop_front();
        }
        let look = words(&text);
        // Count each time the end of the slide on screen is sung.
        if !screen.slides.is_empty() {
            let here = &screen.slides[screen.at.min(screen.slides.len() - 1)];
            let now_ends = ends_like(&look, here);
            if self.ending.0 != screen.title || self.ending.1 != screen.at {
                // Moved on within the item: the line still in the look was the slide before's, so it doesn't count.
                // Went up from its own words instead: the times its end was already sung count.
                let moved = self.ending.0 == screen.title;
                let early = moved && self.ahead == Some(screen.at);
                let already = if early { 0 } else { times(&tail(here, 3), sung_of(&look, here)) };
                self.ending = (screen.title.clone(), screen.at, already, early && now_ends, if already > 0 { now } else { f64::NEG_INFINITY });
                self.end_heard = None;
            }
            if now_ends && !self.ending.3 && now - self.ending.4 >= ENDING_GAP_SECS {
                self.ending.2 += 1;
                self.ending.4 = now;
            }
            self.ending.3 = now_ends;
            let last_time = now_ends && self.ending.2 >= times(&tail(here, 3), here).max(1);
            if last_time && self.end_heard.is_none() {
                self.end_heard = Some(now);
            }
            self.end_done = self.end_heard.is_some_and(|t| now - t >= END_HOLD_SECS);
        }
        let stretch = words(&self.recent.iter().cloned().collect::<Vec<_>>().join(" "));
        // A reference said aloud, at once. Only a one-digit verse said last waits for the next look, since it may go
        // on ("Romans 8:2…8"); two digits can't grow (no chapter has 100 verses but Psalm 119).
        let said = digits(&text).len();
        let finished = |h: &Heard| {
            let verse: Option<u32> = h.reference.rsplit_once(':').and_then(|(_, v)| v.parse().ok());
            h.end_word + 1 < said || verse.is_some_and(|v| v >= 10 && !h.reference.starts_with("Psalm 119:"))
        };
        if let Some(h) = references(&text).into_iter().rev().find(finished) {
            self.pending = None;
            return self.offer(Guess::Passage(h.reference), now);
        }
        // A clear match is offered at once; a weak one must be heard again in the next look.
        let (guess, clear) = match self.work_out(&look, &stretch, screen, songs, verses) {
            Some((g, clear)) => (Some(g), clear),
            None => (None, false),
        };
        let agreed = guess.is_some() && (clear || guess == self.pending);
        self.pending = guess.clone();
        if agreed && let Some(Guess::Slide(n)) = guess
            && n == screen.at + 1
            && screen.slides.get(screen.at).is_some_and(|h| ends_like(&look, h))
        {
            self.ahead = Some(n);
        }
        if agreed { self.offer(guess?, now) } else { None }
    }

    /// The guess for these words and whether it's clear enough to offer straight away.
    fn work_out(&self, look: &[String], stretch: &[String], screen: &OnScreen, songs: &Songs, verses: Option<&Verses>) -> Option<(Guess, bool)> {
        // The item on screen first. Words from this item, wherever they are, mean nothing else is looked for.
        if !screen.slides.is_empty() {
            let here = &screen.slides[screen.at.min(screen.slides.len() - 1)];
            // The end of the slide on screen has been sung (still heard in the next look): the next one goes up before its
            // first word. When the slide ends the same way more than once (a line sung three times), only the last time.
            if self.end_done
                && let Some(next) = screen.slides.get(screen.at + 1)
                && next != here
            {
                return Some((Guess::Slide(screen.at + 1), true));
            }
            // Which slide is being sung now: judged by the newest words only (the look still holds the end of the
            // slide before, which mustn't pull the show back to it).
            let newest = tail(look, 6);
            // The newest words fit the slide on screen: stay, even if another slide has the same line.
            if newest.len() >= 3 && in_order(&newest, here) + 1 >= newest.len() {
                return None;
            }
            if let Some((i, share)) = best_slide(&newest, &screen.slides, screen.at, 3) {
                // Any other part of it: the next verse, or a chorus sung again that's written only once.
                let clear = (share * newest.len() as f32).round() as usize >= 4;
                // It's the slide being sung only if the two newest words are on it.
                let now_on = in_order(&tail(look, 2), &screen.slides[i]) == look.len().min(2);
                // Back to an earlier slide only when its opening is sung (a chorus again), never its last words:
                // those are still being sung just after the show moved on at the end of a line.
                let opening = &screen.slides[i][..(screen.slides[i].len() * 3).div_ceil(5)];
                let now_on = now_on && (i > screen.at || in_order(&tail(look, 2), opening) == look.len().min(2));
                return (now_on && i != screen.at && screen.slides[i] != *here).then_some((Guess::Slide(i), clear));
            }
            if screen.slides.iter().any(|s| in_order(stretch, s) >= 5) {
                return None;
            }
        }
        // A song starting: from its first word or two, when only one song starts that way.
        if let Some((song, slide)) = songs.start(look, &screen.service)
            && !songs.songs[song].title.eq_ignore_ascii_case(&screen.title)
        {
            return Some((Guess::Song { song, slide }, true));
        }
        if let Some((song, slide, n)) = songs.find(stretch, &screen.service)
            && !songs.songs[song].title.eq_ignore_ascii_case(&screen.title)
        {
            return Some((Guess::Song { song, slide }, n >= 6));
        }
        let v = verses?;
        v.find_counted(stretch).map(|(p, n)| (Guess::Passage(v.reference(p)), n >= 6))
    }

    fn offer(&mut self, g: Guess, now: f64) -> Option<Guess> {
        // A slide may come round again soon (a short chorus); a song or passage not for a while.
        self.offered.retain(|(o, t)| now - t < if matches!(o, Guess::Slide(_)) { SLIDE_QUIET_SECS } else { QUIET_SECS });
        if self.offered.iter().any(|(o, _)| *o == g) {
            return None;
        }
        self.offered.push((g.clone(), now));
        Some(g)
    }

    /// The operator closed a card (or the show moved on): don't offer it again for a while.
    pub fn quiet(&mut self, g: Guess, now: f64) {
        self.offered.push((g, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refs(t: &str) -> Vec<String> {
        references(t).into_iter().map(|h| h.reference).collect()
    }

    #[test]
    fn numbers_become_digits() {
        assert_eq!(digits("John chapter three verse sixteen"), ["john", "chapter", "3", "verse", "16"]);
        assert_eq!(digits("Psalm one hundred nineteen"), ["psalm", "119"]);
        assert_eq!(digits("psalm one hundred and twenty one"), ["psalm", "121"]);
        assert_eq!(digits("first Corinthians thirteen"), ["1", "corinthians", "13"]);
        assert_eq!(digits("verses twenty-three through twenty five"), ["verses", "23", "through", "25"]);
    }

    #[test]
    fn references_said_aloud() {
        assert_eq!(refs("Turn with me to John chapter three verse sixteen."), ["John 3:16"]);
        assert_eq!(refs("first Corinthians thirteen verses four through seven"), ["1 Corinthians 13:4-7"]);
        assert_eq!(refs("Psalm twenty-three"), ["Psalms 23"]);
        assert_eq!(refs("Romans 8:28 says"), ["Romans 8:28"]);
        assert_eq!(refs("Read with me from 1 John 1:9."), ["1 John 1:9"]);
        assert_eq!(refs("Song of Solomon two four"), ["Song of Solomon 2:4"]);
        assert_eq!(refs("Isaiah forty, verse thirty-one"), ["Isaiah 40:31"]);
        assert_eq!(refs("Romans 3:23 and Romans 6:23"), ["Romans 3:23", "Romans 6:23"]);
        // Run together by the speech engine.
        assert_eq!(refs("let's look at Romans 828."), ["Romans 8:28"]);
        assert_eq!(refs("John 316"), ["John 3:16"]);
        // 1:191, 11:91 and 119:1 all fit Psalms: no guess.
        assert!(refs("Psalm 1191").is_empty());
        assert!(refs("Jude 99").is_empty());
    }

    #[test]
    fn names_that_are_everyday_words_need_chapter_or_verse() {
        assert!(refs("John 3 people came early").is_empty());
        assert!(refs("Mark two of you down").is_empty());
        assert_eq!(refs("Mark chapter two"), ["Mark 2"]);
        assert_eq!(refs("James one verse five"), ["James 1:5"]);
        assert!(refs("thank you for being here").is_empty());
    }

    #[test]
    fn sung_words_find_their_slide() {
        let slides: Vec<Vec<String>> = [
            "Amazing grace how sweet the sound that saved a wretch like me",
            "I once was lost but now am found was blind but now I see",
            "My chains are gone I've been set free",
            "Amazing grace how sweet the sound that saved a wretch like me",
        ]
        .iter()
        .map(|s| words(s))
        .collect();
        // Misheard endings still count; the repeat after slide 2 is picked once we're past slide 1.
        assert_eq!(best_slide(&words("was blind but now i sea"), &slides, 0, 3).map(|b| b.0), Some(1));
        assert_eq!(best_slide(&words("how sweet the sounds that save a wretch"), &slides, 0, 3).map(|b| b.0), Some(0));
        assert_eq!(best_slide(&words("how sweet the sounds that save a wretch"), &slides, 2, 3).map(|b| b.0), Some(3));
        // Past both copies: the nearer one.
        assert_eq!(best_slide(&words("how sweet the sounds that save a wretch"), &slides, 4, 3).map(|b| b.0), Some(3));
        // Too little to go on.
        assert_eq!(best_slide(&words("grace"), &slides, 0, 3), None);
        assert_eq!(best_slide(&words("thank you all for coming"), &slides, 0, 3), None);
    }

    #[test]
    fn a_tie_between_different_slides_is_no_answer() {
        let slides: Vec<Vec<String>> = ["holy holy holy lord god almighty", "holy holy holy merciful and mighty"].iter().map(|s| words(s)).collect();
        assert_eq!(best_slide(&words("holy holy holy"), &slides, 0, 3), None);
        assert_eq!(best_slide(&words("holy holy holy merciful"), &slides, 0, 3).map(|b| b.0), Some(1));
    }

    #[test]
    fn a_song_is_found_in_the_whole_library() {
        let song = |id: &str, slides: &[&str]| Song { id: id.into(), title: id.into(), slides: slides.iter().map(|s| words(s)).collect() };
        let songs = Songs::new(vec![
            song("grace", &["Amazing grace how sweet the sound that saved a wretch like me", "I once was lost but now am found was blind but now I see"]),
            song("holy", &["Holy holy holy Lord God almighty early in the morning our song shall rise to thee"]),
            song("other", &["Lord I lift your name on high Lord I love to sing your praises"]),
        ]);
        assert_eq!(songs.find(&words("I once was lost but now am found was blind"), &[]).map(|f| (f.0, f.1)), Some((0, 1)));
        assert_eq!(songs.find(&words("early in the morning our song shall rise"), &[]).map(|f| (f.0, f.1)), Some((1, 0)));
        // A few words any song could have: no guess.
        assert_eq!(songs.find(&words("Lord God"), &[]), None);
        assert_eq!(songs.find(&words("good morning everyone please be seated"), &[]), None);
    }

    #[test]
    fn a_passage_read_without_its_reference() {
        let kjv = crate::bible::load("KJV").unwrap();
        let v = Verses::new(&kjv);
        // John 3:16 (book 42, chapter 2, verse 15, 0-based), as the speech engine wrote it.
        assert_eq!(v.find(&words("For God so loved the world that he gave his only begotten son that whosoever")), Some((42, 2, 15, 15)));
        // Two verses read in one stretch: Romans 8:28-29.
        let heard = words("work together for good to them that love God, to them who are the called according to his purpose. For whom he did foreknow, he also did predestinate");
        assert_eq!(v.find(&heard), Some((44, 7, 27, 28)));
        // Ordinary talk isn't a passage.
        assert_eq!(v.find(&words("please turn off your phones and welcome to everyone joining us online this morning")), None);
    }

    #[test]
    fn the_same_line_on_two_slides_doesnt_skip_or_go_back() {
        // How the app splits Break Every Chain: two lines a slide.
        let slides = vec![
            words("There is power in the name of Jesus There is power in the name of Jesus"),
            words("There is power in the name of Jesus"),
            words("To break every chain break every chain break every chain To break every chain break every chain break every chain"),
        ];
        let songs = Songs::new(vec![Song { id: "1".into(), title: "Break Every Chain".into(), slides: slides.clone() }]);
        let on = |at| OnScreen { title: "Break Every Chain".into(), slides: slides.clone(), at, service: vec![] };
        let mut ears = Ears::default();
        assert_eq!(ears.hear("There is power in the name of Jesus", 0.6, &on(0), &songs, None), None);
        assert_eq!(ears.hear("of Jesus There is power in the name", 1.2, &on(0), &songs, None), None);
        assert_eq!(ears.hear("of Jesus There is power in the name of Jesus", 1.8, &on(0), &songs, None), None);
        // Still heard in the next look: the line has finished, on to the next slide.
        assert_eq!(ears.hear("of Jesus There is power in the name of Jesus", 2.4, &on(0), &songs, None), Some(Guess::Slide(1)));
        // The one-line slide just went up: the line already sung doesn't move it on to the chains.
        assert_eq!(ears.hear("of Jesus There is power in the name of Jesus", 2.4, &on(1), &songs, None), None);
        // Its line sung: no jump back to the first slide, which has the same line.
        assert_eq!(ears.hear("of Jesus There is power in the", 3.0, &on(1), &songs, None), None);
        assert_eq!(ears.hear("the name of Jesus There is power in the name", 3.6, &on(1), &songs, None), None);
        // Went up partway through (the chains, sung twice already, written three times): one more and it moves on.
        let mut late = Ears::default();
        late.hear("power in the name of Jesus", 0.0, &on(1), &songs, None);
        assert_eq!(late.hear("To break every chain break every chain", 0.6, &on(2), &songs, None), None);
        assert_eq!(late.hear("break every chain break every chain break every", 1.2, &on(2), &songs, None), None);
        // Its end: on to the chains.
        assert_eq!(ears.hear("the name of Jesus There is power in the name of Jesus", 4.2, &on(1), &songs, None), None);
        assert_eq!(ears.hear("the name of Jesus There is power in the name of Jesus", 4.8, &on(1), &songs, None), Some(Guess::Slide(2)));
    }

    #[test]
    fn a_line_sung_three_times_moves_on_after_the_third() {
        let slides = vec![
            words("There is power in the name of Jesus There is power in the name of Jesus There is power in the name of Jesus"),
            words("To break every chain break every chain break every chain To break every chain break every chain break every chain"),
            words("There's an army rising up There's an army rising up There's an army rising up"),
            words("To break every chain break every chain break every chain To break every chain break every chain break every chain"),
        ];
        let songs = Songs::new(vec![Song { id: "1".into(), title: "Break Every Chain".into(), slides: slides.clone() }]);
        let on = |at| OnScreen { title: "Break Every Chain".into(), slides: slides.clone(), at, service: vec![] };
        let mut ears = Ears::default();
        let mut t = 0.0;
        let mut sing = |ears: &mut Ears, text: &str, at| {
            t += 0.6;
            ears.hear(text, t, &on(at), &songs, None)
        };
        // The first and second time: stays.
        assert_eq!(sing(&mut ears, "There is power in the name of", 0), None);
        assert_eq!(sing(&mut ears, "There is power in the name of Jesus", 0), None);
        assert_eq!(sing(&mut ears, "the name of Jesus There is power in the", 0), None);
        assert_eq!(sing(&mut ears, "the name of Jesus There is power in the name of Jesus", 0), None);
        assert_eq!(sing(&mut ears, "of Jesus There is power in the name", 0), None);
        // The third time: on to the chains once the next look still hears it.
        assert_eq!(sing(&mut ears, "of Jesus There is power in the name of Jesus", 0), None);
        assert_eq!(sing(&mut ears, "of Jesus There is power in the name of Jesus", 0), Some(Guess::Slide(1)));
        // Chains: the first "break every chain" doesn't jump to the army.
        assert_eq!(sing(&mut ears, "the name of Jesus To break every chain", 1), None);
        assert_eq!(sing(&mut ears, "To break every chain break every chain", 1), None);
        assert_eq!(sing(&mut ears, "break every chain break every chain break every", 1), None);
        assert_eq!(sing(&mut ears, "every chain break every chain break every chain", 1), None);
        // The army, sung after the chains, is found from its own words.
        assert_eq!(sing(&mut ears, "break every chain There's an army rising up", 1), Some(Guess::Slide(2)));
        // And the chains after the army are the second chains slide, not the first.
        assert_eq!(sing(&mut ears, "rising up To break every chain break every", 2), Some(Guess::Slide(3)));
    }

    fn grace() -> Songs {
        Songs::new(vec![
            Song { id: "1".into(), title: "Amazing Grace".into(), slides: vec![
                words("Amazing grace how sweet the sound that saved a wretch like me"),
                words("I once was lost but now am found was blind but now I see"),
                words("Twas grace that taught my heart to fear and grace my fears relieved"),
            ] },
            Song { id: "2".into(), title: "Holy Holy Holy".into(), slides: vec![words("Holy holy holy Lord God almighty early in the morning our song shall rise to thee")] },
        ])
    }

    #[test]
    fn the_engines_notes_are_left_out() {
        assert_eq!(clean("♪ What to do ♪ (coughs) ♪ Amaze ♪"), "What to do Amaze");
        assert_eq!(clean("[BLANK_AUDIO]"), "");
    }

    #[test]
    fn the_owners_test_recording_finds_amazing_grace() {
        // What the speech engine heard in a real Listen recording, 2.5 seconds apart.
        let looks = ["Hello everybody knows what", "Everybody knows what to do.", "♪ What to do ♪ (coughs) ♪ Amaze ♪",
            "Amazing grace has been made.", "♪ In grace, how sweet the sound ♪", "♪ How sweet the sounds ♪"];
        let songs = grace();
        let mut ears = Ears::default();
        let got: Vec<_> = looks.iter().enumerate().filter_map(|(i, t)| ears.hear(t, i as f64 * 2.5, &OnScreen::default(), &songs, None)).collect();
        assert_eq!(got, [Guess::Song { song: 0, slide: 0 }]);
    }

    #[test]
    fn the_next_slide_of_the_song_on_screen() {
        let songs = grace();
        let screen = OnScreen { title: "Amazing Grace".into(), slides: songs.songs[0].slides.clone(), at: 0, service: vec![] };
        let mut ears = Ears::default();
        // A few words of the next part: heard twice before it's offered.
        assert_eq!(ears.hear("I once was", 0.0, &screen, &songs, None), None);
        assert_eq!(ears.hear("I once was lost", 1.0, &screen, &songs, None), Some(Guess::Slide(1)));
        // Still singing it: not offered again.
        assert_eq!(ears.hear("was blind but now I see", 3.0, &screen, &songs, None), None);
        // The look still holds the end of the slide before: that doesn't pull the show back.
        let on_two = OnScreen { at: 1, ..screen.clone() };
        assert_eq!(Ears::default().hear("How sweet the sound that saved the wretch like me, I once was lost.", 0.0, &on_two, &songs, None), None);
        assert_eq!(Ears::default().hear("Amazing grace, how sweet the sound that saved the wretch like me, I want.", 0.0, &on_two, &songs, None), None);
        // Just moved on at the end of a line, the last words still sung: stays.
        assert_eq!(Ears::default().hear("I once was lost but now am found was blind but now I see", 0.0, &OnScreen { at: 2, ..screen.clone() }, &songs, None), None);
        // Plenty of words of it: offered at once.
        assert_eq!(Ears::default().hear("I once was lost but now am found", 0.0, &screen, &songs, None), Some(Guess::Slide(1)));
        // The end of the slide on screen, heard in two looks: the next one is offered before it's sung.
        let mut end = Ears::default();
        assert_eq!(end.hear("how sweet the sound that saved a wretch like me", 0.0, &screen, &songs, None), None);
        assert_eq!(end.hear("how sweet the sound that saved a wretch like me", 0.6, &screen, &songs, None), Some(Guess::Slide(1)));
        // The slide on screen is the one being sung: nothing to do.
        // Back to an earlier part (the first verse again, a chorus written once).
        let later = OnScreen { at: 2, ..screen.clone() };
        assert_eq!(Ears::default().hear("Amazing grace how sweet the sound", 0.0, &later, &songs, None), Some(Guess::Slide(0)));
        let on = OnScreen { at: 1, ..screen };
        assert_eq!(Ears::default().hear("I once was lost but now am found", 0.0, &on, &songs, None), None);
    }

    #[test]
    fn a_reference_is_offered_at_once_and_a_cut_off_one_waits() {
        let songs = grace();
        let mut ears = Ears::default();
        assert_eq!(ears.hear("now let's look at Romans 8", 0.0, &OnScreen::default(), &songs, None), None);
        assert_eq!(ears.hear("Romans 8:28 and we know", 2.5, &OnScreen::default(), &songs, None), Some(Guess::Passage("Romans 8:28".into())));
        assert_eq!(ears.hear("Romans 8:28 and we know", 5.0, &OnScreen::default(), &songs, None), None);
        assert_eq!(ears.hear("Romans 8:28 and we know", 5.0 + QUIET_SECS, &OnScreen::default(), &songs, None), Some(Guess::Passage("Romans 8:28".into())));
    }

    #[test]
    fn a_passage_read_is_offered_with_its_reference() {
        let kjv = crate::bible::load("KJV").unwrap();
        let v = Verses::new(&kjv);
        let songs = grace();
        let mut ears = Ears::default();
        let s = OnScreen::default();
        // A long stretch of the verse: offered at once.
        assert_eq!(ears.hear("For God so loved the world, that he gave his only", 0.0, &s, &songs, Some(&v)), Some(Guess::Passage("John 3:16".into())));
        // A short one waits for the next look.
        let mut ears = Ears::default();
        assert_eq!(ears.hear("God so loved the world", 0.0, &s, &songs, Some(&v)), None);
        assert_eq!(ears.hear("so loved the world, that he gave", 1.0, &s, &songs, Some(&v)), Some(Guess::Passage("John 3:16".into())));
        // Words found in several verses ("whosoever believeth in": John 3:15, 3:16, 3:36…) are no answer.
        assert_eq!(Ears::default().hear("that whosoever believeth in", 0.0, &s, &songs, Some(&v)), None);
    }

    #[test]
    fn the_owners_second_recording_offers_john_3_16_once() {
        let looks = ["Turn to John 3 16. Turn to John chapter 3.", "Turn to John chapter 3 verse 16. Turn to John.",
            "Verse 16, turn to John chapter 3.", "John chapter 3 verse 16. I may read", "verse 16, I may read verse 15, we'll keep that on.",
            "verse 15 we'll keep that on later if you want to.", "later if you want to."];
        let songs = grace();
        let mut ears = Ears::default();
        let got: Vec<_> = looks.iter().enumerate().filter_map(|(i, t)| ears.hear(t, i as f64 * 2.5, &OnScreen::default(), &songs, None)).collect();
        assert_eq!(got, [Guess::Passage("John 3:16".into())]);
    }

    #[test]
    fn a_song_is_known_from_its_first_word() {
        let songs = grace();
        assert_eq!(songs.start(&words("Amazing"), &[]), Some((0, 0)));
        // Cut off mid-word by the speech engine.
        assert_eq!(songs.start(&words("let's all sing amaze"), &[]), Some((0, 0)));
        assert_eq!(songs.start(&words("Twas grace that"), &[]), Some((0, 2)));
        // "holy" is too short alone; "holy holy" will do.
        assert_eq!(songs.start(&words("holy"), &[]), None);
        assert_eq!(songs.start(&words("holy holy"), &[]), Some((1, 0)));
        // Words in the middle of a line aren't a start.
        assert_eq!(songs.start(&words("how sweet the sound"), &[]), None);
        // Two songs start the same way: wait for more.
        let two = Songs::new(vec![
            Song { id: "1".into(), title: "Amazing Grace".into(), slides: vec![words("Amazing grace how sweet the sound")] },
            Song { id: "2".into(), title: "Amazing Love".into(), slides: vec![words("Amazing love how can it be")] },
        ]);
        assert_eq!(two.start(&words("Amazing"), &[]), None);
        assert_eq!(two.start(&words("Amazing love"), &[]), Some((1, 0)));
        // The service has one of them: that one, from the first word.
        assert_eq!(two.start(&words("Amazing"), &["Welcome".into(), "Amazing Love".into()]), Some((1, 0)));
        // The same words in two songs, one in the service: that one.
        let same = Songs::new(vec![
            Song { id: "1".into(), title: "Amazing Grace".into(), slides: vec![words("Amazing grace how sweet the sound that saved a wretch like me")] },
            Song { id: "2".into(), title: "Amazing Grace (My Chains Are Gone)".into(), slides: vec![words("Amazing grace how sweet the sound that saved a wretch like me")] },
        ]);
        let heard = words("how sweet the sound that saved a wretch like me");
        assert_eq!(same.find(&heard, &[]), None);
        assert_eq!(same.find(&heard, &["Amazing Grace (My Chains Are Gone)".into()]).map(|f| (f.0, f.1)), Some((1, 0)));
        // At once in Ears too.
        assert_eq!(Ears::default().hear("♪ Amazing ♪", 0.0, &OnScreen::default(), &songs, None), Some(Guess::Song { song: 0, slide: 0 }));
    }

    #[test]
    fn a_two_digit_verse_is_offered_the_moment_its_said() {
        let songs = grace();
        assert_eq!(Ears::default().hear("Turn to John 3 16.", 0.0, &OnScreen::default(), &songs, None), Some(Guess::Passage("John 3:16".into())));
        assert_eq!(Ears::default().hear("now look at Romans 8 2", 0.0, &OnScreen::default(), &songs, None), None);
    }

    #[test]
    fn talk_before_a_reference_doesnt_hang() {
        let songs = grace();
        let mut ears = Ears::default();
        for t in ["Good morning.", "Good morning, please tell me.", "Good morning, please turn with me to...", "me to John chapter 3 verse 16, for God so loved the world"] {
            ears.hear(t, 0.0, &OnScreen::default(), &songs, None);
        }
    }
}
