//! Bibles: importing them (JSON, Zefania/OSIS/OpenSong/Beblia XML, loose or in
//! .zip/.gz), storing them, and looking up passages like "John 3:16-18".
//!
//! Stored as gzip-compressed JSON in ~/Library/Application Support/Church Show/Bibles.
//! The King James Version (public domain) is built in.

use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bible {
    pub name: String,
    /// Short name shown on slides, e.g. "KJV".
    pub abbrev: String,
    pub books: Vec<Book>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Book {
    pub name: String,
    /// chapters[c][v] — both 0-based here; shown 1-based.
    pub chapters: Vec<Vec<String>>,
}

/// Protestant canon order, used when a file numbers books instead of naming them.
pub const BOOKS: [&str; 66] = [
    "Genesis", "Exodus", "Leviticus", "Numbers", "Deuteronomy", "Joshua", "Judges", "Ruth", "1 Samuel", "2 Samuel",
    "1 Kings", "2 Kings", "1 Chronicles", "2 Chronicles", "Ezra", "Nehemiah", "Esther", "Job", "Psalms", "Proverbs",
    "Ecclesiastes", "Song of Solomon", "Isaiah", "Jeremiah", "Lamentations", "Ezekiel", "Daniel", "Hosea", "Joel",
    "Amos", "Obadiah", "Jonah", "Micah", "Nahum", "Habakkuk", "Zephaniah", "Haggai", "Zechariah", "Malachi",
    "Matthew", "Mark", "Luke", "John", "Acts", "Romans", "1 Corinthians", "2 Corinthians", "Galatians", "Ephesians",
    "Philippians", "Colossians", "1 Thessalonians", "2 Thessalonians", "1 Timothy", "2 Timothy", "Titus", "Philemon",
    "Hebrews", "James", "1 Peter", "2 Peter", "1 John", "2 John", "3 John", "Jude", "Revelation",
];

/// OSIS book codes, same order as BOOKS.
const OSIS: [&str; 66] = [
    "Gen", "Exod", "Lev", "Num", "Deut", "Josh", "Judg", "Ruth", "1Sam", "2Sam", "1Kgs", "2Kgs", "1Chr", "2Chr", "Ezra",
    "Neh", "Esth", "Job", "Ps", "Prov", "Eccl", "Song", "Isa", "Jer", "Lam", "Ezek", "Dan", "Hos", "Joel", "Amos", "Obad",
    "Jonah", "Mic", "Nah", "Hab", "Zeph", "Hag", "Zech", "Mal", "Matt", "Mark", "Luke", "John", "Acts", "Rom", "1Cor",
    "2Cor", "Gal", "Eph", "Phil", "Col", "1Thess", "2Thess", "1Tim", "2Tim", "Titus", "Phlm", "Heb", "Jas", "1Pet",
    "2Pet", "1John", "2John", "3John", "Jude", "Rev",
];

const MAX_UNPACKED: u64 = 256 * 1024 * 1024;

fn book_name(n: usize) -> String {
    BOOKS.get(n.wrapping_sub(1)).map(|s| s.to_string()).unwrap_or_else(|| format!("Book {n}"))
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Puts a verse at (book index, chapter, verse) (1-based chapter/verse), growing as needed.
fn put(books: &mut Vec<Book>, b: usize, name: &str, c: usize, v: usize, text: &str) {
    if c == 0 || v == 0 || c > 200 || v > 300 {
        return;
    }
    while books.len() <= b {
        let n = books.len() + 1;
        books.push(Book { name: book_name(n), chapters: vec![] });
    }
    let book = &mut books[b];
    if !name.is_empty() {
        book.name = name.to_string();
    }
    while book.chapters.len() < c {
        book.chapters.push(vec![]);
    }
    let ch = &mut book.chapters[c - 1];
    while ch.len() < v {
        ch.push(String::new());
    }
    ch[v - 1] = clean(text);
}

fn finish(name: String, abbrev: String, books: Vec<Book>) -> anyhow::Result<Bible> {
    let books: Vec<Book> = books.into_iter().filter(|b| b.chapters.iter().any(|c| !c.is_empty())).collect();
    let verses: usize = books.iter().flat_map(|b| &b.chapters).map(|c| c.len()).sum();
    anyhow::ensure!(verses > 0, "no verses found");
    Ok(Bible { name, abbrev, books })
}

// ---------------------------------------------------------------- JSON

fn jstr(v: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| v.get(*k)).and_then(|x| match x {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn jnum(v: &serde_json::Value, keys: &[&str]) -> Option<usize> {
    keys.iter().find_map(|k| v.get(*k)).and_then(|x| match x {
        serde_json::Value::Number(n) => n.as_u64().map(|n| n as usize),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    })
}

fn verse_text(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Object(_) => jstr(v, &["text", "t", "content", "verse_text"]),
        _ => None,
    }
}

/// A list of chapters: [[verse, …], …] or [{number, verses: [...]}, …].
fn json_chapters(chs: &[serde_json::Value]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    for (ci, ch) in chs.iter().enumerate() {
        let (num, verses) = match ch {
            serde_json::Value::Array(vs) => (ci + 1, vs.clone()),
            serde_json::Value::Object(_) => {
                let vs = ch.get("verses").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                (jnum(ch, &["number", "chapter", "c"]).unwrap_or(ci + 1), vs)
            }
            _ => continue,
        };
        if num == 0 || num > 200 {
            continue;
        }
        while out.len() < num {
            out.push(vec![]);
        }
        let dst = &mut out[num - 1];
        for (vi, v) in verses.iter().enumerate() {
            let Some(t) = verse_text(v) else { continue };
            let vn = jnum(v, &["number", "verse", "v"]).unwrap_or(vi + 1);
            if vn == 0 || vn > 300 {
                continue;
            }
            while dst.len() < vn {
                dst.push(String::new());
            }
            dst[vn - 1] = clean(&t);
        }
    }
    out
}

fn json_books(list: &[serde_json::Value]) -> Option<Vec<Book>> {
    let mut books = Vec::new();
    for (i, b) in list.iter().enumerate() {
        let chs = b.get("chapters")?.as_array()?;
        let n = jnum(b, &["number", "book_number", "bookNumber", "id"]).unwrap_or(i + 1);
        let name = jstr(b, &["name", "book", "bname", "title"]).unwrap_or_else(|| book_name(n));
        books.push(Book { name, chapters: json_chapters(chs) });
    }
    Some(books)
}

/// Flat verse rows: {book|book_name|b, chapter|c, verse|v, text|t}.
fn json_rows(rows: &[serde_json::Value]) -> Option<Vec<Book>> {
    let mut books: Vec<Book> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for r in rows {
        // scrollmapper: {"field": [id, book, chapter, verse, text]}
        if let Some(f) = r.get("field").and_then(|f| f.as_array()) {
            let n = |i: usize| f.get(i).and_then(|x| x.as_u64().map(|x| x as usize).or(x.as_str()?.parse().ok()));
            let (Some(b), Some(c), Some(v)) = (n(1), n(2), n(3)) else { continue };
            let t = f.get(4).and_then(|x| x.as_str()).unwrap_or("");
            put(&mut books, b.saturating_sub(1), "", c, v, t);
            continue;
        }
        let (Some(c), Some(v)) = (jnum(r, &["chapter", "c", "chapter_number"]), jnum(r, &["verse", "v", "verse_number"])) else {
            return None;
        };
        let t = jstr(r, &["text", "t", "content"]).unwrap_or_default();
        let (bi, bname) = match jnum(r, &["book_id", "book_number", "bookNumber"]).or_else(|| jnum(r, &["book", "b"])) {
            Some(n) => (n.saturating_sub(1), jstr(r, &["book_name", "bookName"]).unwrap_or_default()),
            None => {
                let name = jstr(r, &["book_name", "bookName", "book", "b"])?;
                let i = names.iter().position(|x| *x == name).unwrap_or_else(|| {
                    names.push(name.clone());
                    names.len() - 1
                });
                (i, name)
            }
        };
        put(&mut books, bi, &bname, c, v, &t);
    }
    Some(books)
}

fn from_json(v: &serde_json::Value, fallback: &str) -> anyhow::Result<Bible> {
    let meta_name = |o: &serde_json::Value| {
        jstr(o, &["name", "translation", "title", "version"])
            .or_else(|| o.get("metadata").and_then(|m| jstr(m, &["name", "title"])))
    };
    let meta_abbrev = |o: &serde_json::Value| {
        jstr(o, &["abbreviation", "abbrev", "short_name", "shortname", "id"])
            .or_else(|| o.get("metadata").and_then(|m| jstr(m, &["abbreviation", "shortname"])))
    };
    let (name, abbrev) = (fallback.to_string(), String::new());
    match v {
        serde_json::Value::Array(items) => {
            // FreeShow: [id, {name, books: [...]}]
            if let Some(obj) = items.iter().find(|x| x.get("books").is_some()) {
                return from_json(obj, fallback);
            }
            if let Some(books) = json_books(items) {
                return finish(name, abbrev, books);
            }
            if let Some(books) = json_rows(items) {
                return finish(name, abbrev, books);
            }
        }
        serde_json::Value::Object(_) => {
            let name = meta_name(v).filter(|n| n.len() < 120).unwrap_or(name);
            let abbrev = meta_abbrev(v).filter(|a| a.len() <= 16).unwrap_or(abbrev);
            if let Some(list) = v.get("books").and_then(|b| b.as_array())
                && let Some(books) = json_books(list)
            {
                return finish(name, abbrev, books);
            }
            for key in ["verses", "data", "rows"] {
                if let Some(list) = v.get(key).and_then(|b| b.as_array())
                    && let Some(books) = json_rows(list)
                {
                    return finish(name, abbrev, books);
                }
            }
            if let Some(rows) = v.get("resultset").and_then(|r| r.get("row")).and_then(|r| r.as_array())
                && let Some(books) = json_rows(rows)
            {
                return finish(name, abbrev, books);
            }
        }
        _ => {}
    }
    anyhow::bail!("this JSON isn't a Bible layout Church Show knows")
}

// ---------------------------------------------------------------- XML

fn from_xml(text: &str, fallback: &str) -> anyhow::Result<Bible> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(text);
    r.config_mut().trim_text(false);
    let mut books: Vec<Book> = Vec::new();
    let (mut name, mut abbrev) = (fallback.to_string(), String::new());
    // Generic nested formats.
    let (mut bi, mut bname, mut c, mut v) = (None::<usize>, String::new(), 0usize, 0usize);
    let mut in_verse = false;
    let mut skip = 0usize; // inside notes/footnotes
    let mut buf = String::new();
    // OSIS: current verse id (for both container and milestone styles).
    let mut osis: Option<(usize, usize, usize)> = None;
    let mut next_book = 0usize;
    let mut chapter_counter = 0usize;
    let mut verse_counter = 0usize;
    let attr = |e: &quick_xml::events::BytesStart, keys: &[&str]| -> Option<String> {
        e.attributes().flatten().find_map(|a| {
            let k = a.key.as_ref();
            keys.iter()
                .any(|x| k.eq_ignore_ascii_case(x))
                .then(|| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_default())
        })
    };
    let osis_id = |id: &str| -> Option<(usize, usize, usize)> {
        let id = id.split_whitespace().next()?;
        let mut p = id.split('.');
        let (b, c, v) = (p.next()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
        let bi = OSIS.iter().position(|x| x.eq_ignore_ascii_case(b))?;
        Some((bi, c, v))
    };
    let flush = |books: &mut Vec<Book>, osis: Option<(usize, usize, usize)>, buf: &mut String| {
        if let Some((b, c, v)) = osis
            && !buf.trim().is_empty()
        {
            put(books, b, "", c, v, buf);
        }
        buf.clear();
    };
    loop {
        match r.read_event() {
            Err(e) => anyhow::bail!("XML error: {:#}", anyhow::Error::from(e)),
            Ok(Event::Eof) => break,
            Ok(ev @ (Event::Start(_) | Event::Empty(_))) => {
                let is_empty = matches!(ev, Event::Empty(_));
                let (Event::Start(e) | Event::Empty(e)) = ev else { unreachable!() };
                let tag = e.local_name().as_ref().to_ascii_lowercase();
                match tag.as_str() {
                    "xmlbible" | "bible" | "osistext" => {
                        if let Some(n) = attr(&e, &["biblename", "translation", "name", "osisidwork"]) {
                            name = n;
                        }
                        if let Some(a) = attr(&e, &["abbreviation", "identifier"]) {
                            abbrev = a;
                        }
                    }
                    "biblebook" | "b" | "book" => {
                        next_book += 1;
                        chapter_counter = 0;
                        let n = attr(&e, &["bnumber", "number"]).and_then(|s| s.parse::<usize>().ok());
                        let label = attr(&e, &["bname", "name", "n"]).filter(|s| s.parse::<usize>().is_err());
                        bi = Some(n.unwrap_or(next_book).saturating_sub(1));
                        bname = label.unwrap_or_default();
                    }
                    "chapter" | "c" => {
                        if attr(&e, &["osisid"]).is_none() {
                            chapter_counter += 1;
                            verse_counter = 0;
                            c = attr(&e, &["cnumber", "number", "n"]).and_then(|s| s.parse().ok()).unwrap_or(chapter_counter);
                        }
                    }
                    "verse" | "vers" | "v" => {
                        if let Some(id) = attr(&e, &["osisid", "sid"]).as_deref().and_then(osis_id) {
                            flush(&mut books, osis, &mut buf);
                            osis = Some(id);
                        } else if attr(&e, &["eid"]).is_some() {
                            flush(&mut books, osis, &mut buf);
                            osis = None;
                        } else if !is_empty {
                            verse_counter += 1;
                            v = attr(&e, &["vnumber", "number", "n"]).and_then(|s| s.parse().ok()).unwrap_or(verse_counter);
                            in_verse = true;
                            buf.clear();
                        }
                    }
                    "note" | "rf" | "fn" | "footnote" | "xref" if !is_empty => skip += 1,
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let tag = e.local_name().as_ref().to_ascii_lowercase();
                match tag.as_str() {
                    "verse" | "vers" | "v" => {
                        if in_verse {
                            if let Some(b) = bi {
                                put(&mut books, b, &bname, c, v, &buf);
                            }
                            in_verse = false;
                            buf.clear();
                        } else if osis.is_some() {
                            flush(&mut books, osis, &mut buf);
                            osis = None;
                        }
                    }
                    "note" | "rf" | "fn" | "footnote" | "xref" => skip = skip.saturating_sub(1),
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if skip == 0 && (in_verse || osis.is_some()) => {
                buf.push_str(&t);
                buf.push(' ');
            }
            Ok(Event::GeneralRef(rf)) if skip == 0 && (in_verse || osis.is_some()) => {
                buf.push_str(match &*rf {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                });
            }
            _ => {}
        }
    }
    flush(&mut books, osis, &mut buf);
    finish(name, abbrev, books)
}

// ---------------------------------------------------------------- files

fn parse_bytes(bytes: &[u8], fallback: &str) -> anyhow::Result<Bible> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('{') || text.starts_with('[') {
        let v: serde_json::Value = serde_json::from_str(text)?;
        return from_json(&v, fallback);
    }
    if text.starts_with('<') {
        return from_xml(text, fallback);
    }
    anyhow::bail!("not a JSON or XML Bible")
}

fn read_limited(r: impl Read) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    r.take(MAX_UNPACKED + 1).read_to_end(&mut out)?;
    anyhow::ensure!((out.len() as u64) <= MAX_UNPACKED, "file is too large");
    Ok(out)
}

/// Reads every Bible in a file (.json/.xml, or a .zip/.gz containing them).
pub fn import_file(path: &Path) -> anyhow::Result<Vec<Bible>> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Bible".into());
    let stem = stem.trim_end_matches(".json").trim_end_matches(".xml").to_string();
    let bytes = read_limited(std::fs::File::open(path)?)?;
    import_bytes(&bytes, &stem)
}

pub fn import_bytes(bytes: &[u8], stem: &str) -> anyhow::Result<Vec<Bible>> {
    let with_abbrev = |mut b: Bible, stem: &str| {
        if b.abbrev.trim().is_empty() {
            b.abbrev = guess_abbrev(stem, &b.name);
        }
        if b.name.trim().is_empty() || b.name == "Bible" {
            b.name = stem.to_string();
        }
        b
    };
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let inner = read_limited(flate2::read::GzDecoder::new(bytes))?;
        return import_bytes(&inner, stem);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        let mut out = Vec::new();
        let mut total = 0u64;
        let mut errors = Vec::new();
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            if f.is_dir() {
                continue;
            }
            let name = String::from_utf8_lossy(f.name_raw()).into_owned();
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("__macosx/") || lower.rsplit('/').next().is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            if !(lower.ends_with(".json") || lower.ends_with(".xml") || lower.ends_with(".gz") || lower.ends_with(".zip") || lower.ends_with(".fsb") || lower.ends_with(".osis")) {
                continue;
            }
            total += f.size();
            anyhow::ensure!(total <= MAX_UNPACKED, "archive is too large");
            let data = read_limited(&mut f)?;
            let inner_stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            match import_bytes(&data, &inner_stem) {
                Ok(bs) => out.extend(bs),
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        anyhow::ensure!(!out.is_empty(), "no Bible found in the archive{}", if errors.is_empty() { String::new() } else { format!(" ({})", errors.join("; ")) });
        return Ok(out);
    }
    Ok(vec![with_abbrev(parse_bytes(bytes, stem)?, stem)])
}

fn guess_abbrev(stem: &str, name: &str) -> String {
    // "en_kjv" → "KJV", "nkjv-bible" → "NKJV", else initials of the name.
    let parts: Vec<&str> = stem.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).collect();
    if let Some(p) = parts.iter().rev().find(|p| (2..=6).contains(&p.len()) && !["en", "bible", "json", "xml"].contains(&p.to_ascii_lowercase().as_str())) {
        return p.to_ascii_uppercase();
    }
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).filter(|c| c.is_alphanumeric()).collect();
    if (2..=8).contains(&initials.len()) { initials.to_ascii_uppercase() } else { "BIBLE".into() }
}

// ---------------------------------------------------------------- storage

/// The folder of the project open now (a project's own copy of everything), if one is.
pub fn project_workspace() -> Option<PathBuf> {
    let app = crate::platform::app_dir();
    std::fs::read(app.join("project-session.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).and_then(|v| v["workspace"].as_str().map(std::path::PathBuf::from)).filter(|p| p.starts_with(app.join("ProjectWorkspaces")))
}

pub fn store_dir() -> PathBuf {
    match project_workspace() {
        Some(root) => root.join("Bibles"),
        None => crate::platform::app_dir().join("Bibles"),
    }
}

const KJV_GZ: &[u8] = include_bytes!("../assets/bibles/kjv.json.gz");

fn safe_file(abbrev: &str) -> String {
    let s: String = abbrev.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if s.is_empty() { "bible".into() } else { s.to_ascii_lowercase() }
}

pub fn decode_stored(gz: &[u8]) -> anyhow::Result<Bible> {
    Ok(serde_json::from_slice(&read_limited(flate2::read::GzDecoder::new(gz))?)?)
}

pub fn encode_stored(b: &Bible) -> anyhow::Result<Vec<u8>> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    e.write_all(&serde_json::to_vec(b)?)?;
    Ok(e.finish()?)
}

/// Saves an imported Bible (replacing one with the same abbreviation).
pub fn install(b: &Bible) -> anyhow::Result<PathBuf> {
    let dir = store_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json.gz", safe_file(&b.abbrev)));
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, encode_stored(b)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

pub fn uninstall(abbrev: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!abbrev.eq_ignore_ascii_case("KJV") || store_dir().join("kjv.json.gz").exists(), "the built-in KJV can't be removed");
    std::fs::remove_file(store_dir().join(format!("{}.json.gz", safe_file(abbrev))))?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    pub abbrev: String,
    pub name: String,
    pub builtin: bool,
}

/// Installed Bibles (the built-in KJV first unless replaced).
pub fn list() -> Vec<Installed> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Ok(rd) = std::fs::read_dir(store_dir()) {
        let mut files: Vec<_> = rd.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".json.gz")).collect();
        files.sort();
        for p in files {
            if let Ok(b) = std::fs::read(&p).map_err(anyhow::Error::from).and_then(|g| decode_stored(&g)) {
                seen.insert(b.abbrev.to_ascii_uppercase());
                out.push(Installed { abbrev: b.abbrev, name: b.name, builtin: false });
            }
        }
    }
    if !seen.contains("KJV") {
        out.insert(0, Installed { abbrev: "KJV".into(), name: "King James Version".into(), builtin: true });
    }
    out
}

/// Loads an installed Bible by abbreviation (the built-in KJV if none installed under that name).
/// A Bible, read once and then kept: opening a Bible file takes about 10 ms (it is unpacked and parsed), and a
/// service with several passages asks for it once each. A file that was replaced (installed again, synced) is read
/// again: the copy kept is checked against the file's change time and size.
pub fn load(abbrev: &str) -> anyhow::Result<std::sync::Arc<Bible>> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Stamp = Option<(std::time::SystemTime, u64)>;
    static KEPT: OnceLock<Mutex<std::collections::HashMap<PathBuf, (Stamp, Arc<Bible>)>>> = OnceLock::new();
    let p = store_dir().join(format!("{}.json.gz", safe_file(abbrev)));
    let stamp: Stamp = std::fs::metadata(&p).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    if stamp.is_none() {
        anyhow::ensure!(abbrev.eq_ignore_ascii_case("KJV"), "Bible {abbrev} isn't installed");
    }
    let kept = KEPT.get_or_init(Default::default);
    if let Some((s, b)) = kept.lock().unwrap_or_else(|e| e.into_inner()).get(&p)
        && *s == stamp
    {
        return Ok(b.clone());
    }
    let b = Arc::new(match stamp {
        Some(_) => decode_stored(&std::fs::read(&p)?)?,
        None => decode_stored(KJV_GZ)?,
    });
    // Another thread may have read it meanwhile: everyone shares the copy kept first.
    let mut kept = kept.lock().unwrap_or_else(|e| e.into_inner());
    match kept.get(&p) {
        Some((s, first)) if *s == stamp => Ok(first.clone()),
        _ => {
            kept.insert(p, (stamp, b.clone()));
            Ok(b)
        }
    }
}

// ---------------------------------------------------------------- references

/// A run of verses in one chapter: book index, 1-based chapter, 1-based verses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Span {
    pub book: usize,
    pub chapter: usize,
    pub first: usize,
    pub last: usize,
}

fn norm(s: &str) -> String {
    let s = s.to_lowercase();
    let s = s.replace("first ", "1").replace("second ", "2").replace("third ", "3");
    let mut t: String = s.chars().filter(|c| c.is_alphanumeric()).collect();
    for (r, n) in [("iii", "3"), ("ii", "2"), ("i", "1")] {
        if t.starts_with(r) && t[r.len()..].chars().next().is_some_and(|c| c.is_alphabetic()) && t.len() > r.len() + 2 {
            // "iijohn" → "2john", "ijohn" → "1john" (but not "isaiah")
            let rest = &t[r.len()..];
            if ["sam", "kin", "kgs", "chr", "cor", "the", "tim", "pet", "joh", "jn"].iter().any(|p| rest.starts_with(p)) {
                t = format!("{n}{rest}");
            }
            break;
        }
    }
    t
}

const ALIASES: &[(&str, usize)] = &[
    ("gn", 0), ("ex", 1), ("lv", 2), ("nm", 3), ("dt", 4), ("jdg", 6), ("jg", 6), ("rt", 7), ("ps", 18), ("psa", 18),
    ("psalm", 18), ("pr", 19), ("prv", 19), ("ecc", 20), ("qoh", 20), ("sos", 21), ("song", 21), ("songofsongs", 21),
    ("canticles", 21), ("jer", 23), ("ezk", 25), ("dn", 26), ("hs", 27), ("jl", 28), ("ob", 30), ("jnh", 31), ("mi", 32),
    ("na", 33), ("hb", 34), ("zp", 35), ("hg", 36), ("zc", 37), ("ml", 38), ("mt", 39), ("mk", 40), ("mrk", 40), ("lk", 41),
    ("jn", 42), ("jhn", 42), ("ac", 43), ("rm", 44), ("ro", 44), ("phil", 49), ("php", 49), ("phm", 56), ("phlm", 56),
    ("philem", 56), ("jas", 58), ("jm", 58), ("1jn", 61), ("2jn", 62), ("3jn", 63), ("jud", 64), ("rv", 65), ("rev", 65),
    ("revelations", 65),
];

/// Finds a book by name or abbreviation ("John", "jn", "1 Cor", "I John", "Ps").
pub fn find_book(bible: &Bible, name: &str) -> Option<usize> {
    let n = norm(name);
    if n.is_empty() {
        return None;
    }
    let names: Vec<String> = bible.books.iter().map(|b| norm(&b.name)).collect();
    if let Some(i) = names.iter().position(|b| *b == n) {
        return Some(i);
    }
    // Canonical-order books: aliases refer to the standard 66.
    let canon = |i: usize| -> Option<usize> {
        let want = norm(BOOKS[i]);
        names.iter().position(|b| *b == want).or((bible.books.len() == 66).then_some(i))
    };
    if let Some(&(_, i)) = ALIASES.iter().find(|(a, _)| *a == n) {
        return canon(i);
    }
    if let Some(i) = BOOKS.iter().position(|b| norm(b) == n) {
        return canon(i);
    }
    // Unique prefix (at least 2 letters).
    if n.chars().filter(|c| c.is_alphabetic()).count() >= 2 {
        let hits: Vec<usize> = names.iter().enumerate().filter(|(_, b)| b.starts_with(&n)).map(|(i, _)| i).collect();
        if let Some(&i) = hits.first() {
            if hits.len() == 1 || hits.iter().all(|&h| h == i) {
                return Some(i);
            }
            // "jo" etc. — prefer the shortest match only if it equals the query plus a little
            return hits.into_iter().min_by_key(|&h| names[h].len()).filter(|_| n.len() >= 3);
        }
    }
    None
}

/// Completes the final reference without replacing earlier semicolon-separated passages.
pub fn suggest(bible: &Bible, query: &str, limit: usize) -> Vec<String> {
    let (prefix, tail) = query.rsplit_once(';').map(|(p, t)| (format!("{}; ", p.trim_end()), t.trim())).unwrap_or((String::new(), query.trim()));
    if tail.is_empty() { return Vec::new(); }
    let chars: Vec<char> = tail.chars().collect();
    let split = (1..chars.len()).find(|&i| chars[i].is_ascii_digit() && chars[..i].iter().any(|c| c.is_alphabetic()) && (chars[i-1].is_alphabetic() || chars[i-1].is_whitespace()));
    let (name, nums) = match split {
        Some(i) => (chars[..i].iter().collect::<String>(), chars[i..].iter().collect::<String>().replace(' ', "")),
        None => (tail.to_string(), String::new()),
    };
    let key = norm(&name);
    let mut books = Vec::new();
    if let Some(i) = find_book(bible, &name) { books.push(i); }
    for (i, b) in bible.books.iter().enumerate() {
        if norm(&b.name).starts_with(&key) && !books.contains(&i) { books.push(i); }
    }
    let mut out = Vec::new();
    for i in books {
        let b = &bible.books[i];
        if nums.is_empty() { out.push(format!("{prefix}{} ", b.name)); }
        else if nums.contains('-') || nums.contains(',') {
            let text = format!("{prefix}{} {nums}", b.name);
            if parse_refs(bible, &text).is_ok() { out.push(text); }
        } else if let Some((chapter, verse)) = nums.split_once(':') {
            if let Ok(c) = chapter.parse::<usize>()
                && let Some(vs) = b.chapters.get(c.wrapping_sub(1))
            {
                // Exact verse first, followed by valid verses with that prefix.
                let mut matches: Vec<_> = (1..=vs.len()).filter(|v| v.to_string().starts_with(verse)).collect();
                matches.sort_by_key(|v| (v.to_string() != verse, *v));
                for v in matches { out.push(format!("{prefix}{} {c}:{v}", b.name)); }
            }
        } else {
            for c in 1..=b.chapters.len() {
                if c.to_string().starts_with(&nums) { out.push(format!("{prefix}{} {c}", b.name)); }
            }
        }
        if out.len() >= limit { break; }
    }
    out.truncate(limit);
    out
}

/// Parses "John 3:16-18", "Jn 3:16", "Ps 23", "1 Cor 13:4-7, 13", "Gen 1:1-2:3".
pub fn parse_ref(bible: &Bible, s: &str) -> anyhow::Result<Vec<Span>> {
    let s = s.trim().replace(['–', '—'], "-").replace('.', ":");
    anyhow::ensure!(!s.is_empty(), "type a reference, like John 3:16");
    // Split book name from the numbers: the last run that starts with a digit after a letter.
    let bytes: Vec<char> = s.chars().collect();
    let mut split = None;
    for i in 1..bytes.len() {
        if bytes[i].is_ascii_digit() && (bytes[i - 1] == ' ' || bytes[i - 1].is_alphabetic()) && bytes[..i].iter().any(|c| c.is_alphabetic()) {
            split = Some(i);
            break;
        }
    }
    let (book_part, nums) = match split {
        Some(i) => (bytes[..i].iter().collect::<String>(), bytes[i..].iter().collect::<String>()),
        None => (s.clone(), String::new()),
    };
    let book = find_book(bible, &book_part).ok_or_else(|| anyhow::anyhow!("no book called “{}”", book_part.trim()))?;
    let chapters = &bible.books[book].chapters;
    let chap_len = |c: usize| chapters.get(c.wrapping_sub(1)).map(|v| v.len()).unwrap_or(0);
    let nums = nums.replace(' ', "");
    if nums.is_empty() {
        anyhow::ensure!(!chapters.is_empty(), "this Bible has no {}", bible.books[book].name);
        return Ok(vec![Span { book, chapter: 1, first: 1, last: chap_len(1) }]);
    }
    let mut out = Vec::new();
    let mut chapter: Option<usize> = None;
    for part in nums.split([',', ';']).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').map_or((part, None), |(a, b)| (a, Some(b)));
        let parse_cv = |x: &str, cur: Option<usize>| -> anyhow::Result<(usize, Option<usize>)> {
            match x.split_once(':') {
                Some((c, v)) => Ok((c.parse()?, if v.is_empty() { None } else { Some(v.parse()?) })),
                None => match cur {
                    Some(c) => Ok((c, Some(x.parse()?))),
                    None => Ok((x.parse()?, None)),
                },
            }
        };
        let (c1, v1) = parse_cv(a, chapter).map_err(|_| anyhow::anyhow!("can't read “{part}”"))?;
        anyhow::ensure!(chap_len(c1) > 0, "{} has no chapter {c1}", bible.books[book].name);
        match (v1, b) {
            (None, None) => out.push(Span { book, chapter: c1, first: 1, last: chap_len(c1) }),
            (Some(v), None) => {
                anyhow::ensure!(v >= 1 && v <= chap_len(c1), "{} {c1} has no verse {v}", bible.books[book].name);
                out.push(Span { book, chapter: c1, first: v, last: v });
            }
            (v1, Some(b)) => {
                // Second half: "18", "4:2", or a whole chapter "5" after a chapter-only start.
                let (c2, v2) = if b.contains(':') {
                    let (c, v) = parse_cv(b, None).map_err(|_| anyhow::anyhow!("can't read “{part}”"))?;
                    (c, v.unwrap_or(chap_len(c)))
                } else if v1.is_none() {
                    let c: usize = b.parse().map_err(|_| anyhow::anyhow!("can't read “{part}”"))?;
                    (c, chap_len(c))
                } else {
                    (c1, b.parse().map_err(|_| anyhow::anyhow!("can't read “{part}”"))?)
                };
                let start = v1.unwrap_or(1);
                anyhow::ensure!(c2 >= c1 && chap_len(c2) > 0, "can't read “{part}”");
                for c in c1..=c2 {
                    let first = if c == c1 { start } else { 1 };
                    let last = if c == c2 { v2.min(chap_len(c)) } else { chap_len(c) };
                    anyhow::ensure!(first >= 1 && first <= last, "{} {c} has no verse {first}", bible.books[book].name);
                    out.push(Span { book, chapter: c, first, last });
                }
            }
        }
        chapter = Some(out.last().map(|s| s.chapter).unwrap_or(c1));
        anyhow::ensure!(out.len() <= 200, "that's too many chapters at once");
    }
    Ok(out)
}

/// Several references separated by ";" — "John 3:16; Rom 8:28; Ps 23:1-3".
/// A part without a book name ("John 3:16; 4:2") uses the previous part's book.
pub fn parse_refs(bible: &Bible, s: &str) -> anyhow::Result<Vec<Span>> {
    let mut out = Vec::new();
    let mut last_book: Option<String> = None;
    for part in s.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let has_book = part.chars().skip_while(|c| c.is_ascii_digit() || c.is_whitespace()).any(|c| c.is_alphabetic());
        let text = match (&last_book, has_book) {
            (Some(b), false) => format!("{b} {part}"),
            _ => part.to_string(),
        };
        let spans = parse_ref(bible, &text)?;
        last_book = spans.first().map(|s| bible.books[s.book].name.clone());
        out.extend(spans);
        anyhow::ensure!(out.len() <= 300, "that's too many passages at once");
    }
    anyhow::ensure!(!out.is_empty(), "type a reference, like John 3:16");
    Ok(out)
}

/// Label for spans that may cover several books: "John 3:16; Romans 8:28".
pub fn label_all(bible: &Bible, spans: &[Span]) -> String {
    let mut parts = Vec::new();
    let mut start = 0;
    for i in 1..=spans.len() {
        if i == spans.len() || spans[i].book != spans[start].book {
            parts.push(label(bible, &spans[start..i]));
            start = i;
        }
    }
    parts.join("; ")
}

/// Verses with their book: (book, chapter, verse, text).
pub fn verses_full(bible: &Bible, spans: &[Span]) -> Vec<(usize, usize, usize, String)> {
    let mut out = Vec::new();
    for s in spans {
        let ch = &bible.books[s.book].chapters[s.chapter - 1];
        for v in s.first..=s.last.min(ch.len()) {
            let t = &ch[v - 1];
            if !t.is_empty() {
                out.push((s.book, s.chapter, v, t.clone()));
            }
        }
    }
    out
}

fn tokens(t: &str) -> Vec<String> {
    t.split(|c: char| !c.is_alphanumeric() && c != '\'').map(|w| w.trim_matches('\'').to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// Verses where every word of `query` starts a word (so "love" finds "loved" but not
/// "beloved"). Verses with the exact phrase come first; otherwise Bible order.
pub fn search(bible: &Bible, query: &str, limit: usize) -> (Vec<(usize, usize, usize, String)>, usize) {
    let words = tokens(query);
    if words.is_empty() {
        return (vec![], 0);
    }
    let phrase = words.join(" ");
    let mut exact = Vec::new();
    let mut other = Vec::new();
    for (b, book) in bible.books.iter().enumerate() {
        for (c, ch) in book.chapters.iter().enumerate() {
            for (v, t) in ch.iter().enumerate() {
                let tw = tokens(t);
                if words.iter().all(|w| tw.iter().any(|x| x.starts_with(w.as_str()))) {
                    let hit = (b, c + 1, v + 1, t.clone());
                    if tw.join(" ").contains(&phrase) { exact.push(hit) } else { other.push(hit) }
                }
            }
        }
    }
    let total = exact.len() + other.len();
    exact.extend(other);
    exact.truncate(limit);
    (exact, total)
}

/// "John 3:16-18" style label for spans (all in one book).
pub fn label(bible: &Bible, spans: &[Span]) -> String {
    let Some(first) = spans.first() else { return String::new() };
    let whole = |s: &Span| s.first == 1 && s.last == bible.books[s.book].chapters[s.chapter - 1].len();
    // Consecutive whole chapters: "Psalms 23-24".
    if spans.len() > 1 && spans.iter().all(whole) && spans.windows(2).all(|w| w[1].chapter == w[0].chapter + 1) {
        return format!("{} {}-{}", bible.books[first.book].name, first.chapter, spans.last().unwrap().chapter);
    }
    let mut parts: Vec<String> = Vec::new();
    let mut last_ch = None;
    for s in spans {
        let whole = s.first == 1 && s.last == bible.books[s.book].chapters[s.chapter - 1].len();
        let v = if s.first == s.last { s.first.to_string() } else { format!("{}-{}", s.first, s.last) };
        parts.push(if whole && spans.len() == 1 {
            s.chapter.to_string()
        } else if last_ch == Some(s.chapter) {
            v
        } else {
            format!("{}:{v}", s.chapter)
        });
        last_ch = Some(s.chapter);
    }
    // "Psalm 23", but "Psalms" for a range of psalms.
    let mut name = bible.books[first.book].name.clone();
    if name == "Psalms" && spans.iter().all(|s| s.chapter == first.chapter) {
        name = "Psalm".into();
    }
    format!("{name} {}", parts.join(", "))
}

/// The verses of the spans: (chapter, verse, text).
pub fn verses(bible: &Bible, spans: &[Span]) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    for s in spans {
        let ch = &bible.books[s.book].chapters[s.chapter - 1];
        for v in s.first..=s.last.min(ch.len()) {
            let t = &ch[v - 1];
            if !t.is_empty() {
                out.push((s.chapter, v, t.clone()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kjv() -> Bible {
        (*load("KJV").unwrap()).clone()
    }

    #[test]
    fn a_broken_xml_bible_says_what_is_wrong() {
        let e = import_bytes(b"<bible><b n=\"Genesis\"><c n=\"1\"><v n=\"1\">x</c></b></bible>", "x").unwrap_err();
        assert!(format!("{e}").contains("expected `</v>`"), "{e}");
    }

    #[test]
    fn a_bible_is_read_once_and_then_kept() {
        let first = load("KJV").unwrap();
        let again = load("KJV").unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &again), "the second request uses the copy already read");
        assert!(load("NoSuchBible").is_err());
    }

    #[test]
    fn builtin_kjv_is_complete() {
        let b = kjv();
        assert_eq!(b.books.len(), 66);
        assert_eq!(b.books[42].name, "John");
        assert!(b.books[42].chapters[2][15].starts_with("For God so loved the world"));
        let n: usize = b.books.iter().flat_map(|b| &b.chapters).map(|c| c.len()).sum();
        assert_eq!(n, 31102);
    }

    #[test]
    fn completion_understands_books_aliases_and_multiple_passages() {
        let b = kjv();
        assert!(suggest(&b, "joh", 8).contains(&"John ".into()));
        assert_eq!(suggest(&b, "jn3:16", 8)[0], "John 3:16");
        assert_eq!(suggest(&b, "1 cor 13:4", 8)[0], "1 Corinthians 13:4");
        assert_eq!(suggest(&b, "john 3:16;gen 1:1", 8)[0], "john 3:16; Genesis 1:1");
        assert_eq!(suggest(&b, "John 3:16;Genesis 1:1-3", 8)[0], "John 3:16; Genesis 1:1-3");
        for text in suggest(&b, "John 3:", 8) { assert!(parse_refs(&b, &text).is_ok()); }
        assert!(suggest(&b, "John 99:1", 8).is_empty());
        assert!(suggest(&b, "John 3:999", 8).is_empty());
        assert!(suggest(&b, "", 8).is_empty());
        assert!(suggest(&b, "j", 2).len() <= 2);
        let spans = parse_refs(&b, "john 3:16;genesis 1:1").unwrap();
        assert_eq!(verses_full(&b, &spans).len(), 2);
        assert_eq!(label_all(&b, &spans), "John 3:16; Genesis 1:1");
    }

    #[test]
    fn references() {
        let b = kjv();
        let r = |s: &str| label(&b, &parse_ref(&b, s).unwrap());
        assert_eq!(r("John 3:16-18"), "John 3:16-18");
        assert_eq!(r("jn 3:16"), "John 3:16");
        assert_eq!(r("Jhn 3.16"), "John 3:16");
        assert_eq!(r("1 cor 13:4-7"), "1 Corinthians 13:4-7");
        assert_eq!(r("I John 1:9"), "1 John 1:9");
        assert_eq!(r("Ps 23"), "Psalm 23");
        assert_eq!(r("Ps 23-24"), "Psalms 23-24");
        assert_eq!(r("psalm 23:1-3, 6"), "Psalm 23:1-3, 6");
        assert_eq!(r("Gen 1:31-2:3"), "Genesis 1:31, 2:1-3");
        assert_eq!(r("Rev 22:21"), "Revelation 22:21");
        assert_eq!(r("Ruth 2:3–6"), "Ruth 2:3-6");
        assert_eq!(r("Song of Solomon 2:4"), "Song of Solomon 2:4");
        assert_eq!(r("Isaiah 40:31"), "Isaiah 40:31");
        assert_eq!(r("Jonah 1:17"), "Jonah 1:17");
        assert!(parse_ref(&b, "John 30:1").is_err());
        assert!(parse_ref(&b, "Hezekiah 1:1").is_err());
        assert_eq!(verses(&b, &parse_ref(&b, "John 3:16-18").unwrap()).len(), 3);
        let multi = parse_refs(&b, "John 3:16; Rom 8:28-29; Ps 23:1; 24:1").unwrap();
        assert_eq!(label_all(&b, &multi), "John 3:16; Romans 8:28-29; Psalms 23:1, 24:1");
        assert_eq!(verses_full(&b, &multi).len(), 5);
        assert_eq!(label_all(&b, &parse_refs(&b, "John 3:16; 4:2").unwrap()), "John 3:16, 4:2");
        let (hits, total) = search(&b, "so loved the world", 10);
        assert!(total >= 1 && hits.iter().any(|h| h.0 == 42 && h.1 == 3 && h.2 == 16));
        let (hits, _) = search(&b, "love one another", 50);
        assert_eq!((hits[0].0, hits[0].1, hits[0].2), (42, 13, 34), "exact phrase first: John 13:34");
        assert!(!hits.iter().any(|h| h.0 == 4 && h.1 == 21 && h.2 == 15), "“beloved” isn't “love”");
    }

    #[test]
    fn imports_common_formats() {
        let thiago = r#"[{"abbrev":"gn","name":"Genesis","chapters":[["In the beginning.","And the earth."]]}]"#;
        let b = &import_bytes(thiago.as_bytes(), "en_kjv").unwrap()[0];
        assert_eq!((b.abbrev.as_str(), b.books[0].chapters[0][1].as_str()), ("KJV", "And the earth."));

        let rows = r#"{"translation":"Test Version","abbreviation":"TV","verses":[
            {"book_name":"John","book":43,"chapter":3,"verse":16,"text":"For God so loved"},
            {"book_name":"John","book":43,"chapter":3,"verse":17,"text":"For God sent not"}]}"#;
        let b = &import_bytes(rows.as_bytes(), "x").unwrap()[0];
        assert_eq!(b.abbrev, "TV");
        let j = find_book(b, "John").unwrap();
        assert_eq!(b.books[j].chapters[2][16], "For God sent not");

        let freeshow = r#"["id1",{"name":"FS Bible","metadata":{"abbreviation":"FSB"},"books":[{"number":1,"name":"Genesis","chapters":[{"number":1,"verses":[{"number":1,"text":"In the beginning"}]}]}]}]"#;
        let b = &import_bytes(freeshow.as_bytes(), "x").unwrap()[0];
        assert_eq!((b.name.as_str(), b.abbrev.as_str()), ("FS Bible", "FSB"));

        let zef = r#"<?xml version="1.0"?><XMLBIBLE biblename="Zef Test"><BIBLEBOOK bnumber="43" bname="John"><CHAPTER cnumber="3"><VERS vnumber="16">For God <STYLE>so</STYLE> loved<NOTE>a note</NOTE> the world</VERS></CHAPTER></BIBLEBOOK></XMLBIBLE>"#;
        let b = &import_bytes(zef.as_bytes(), "nkjv").unwrap()[0];
        assert_eq!(b.abbrev, "NKJV");
        assert_eq!(b.books[0].name, "John");
        assert_eq!(b.books[0].chapters[2][15], "For God so loved the world");

        let osis = r#"<osis><osisText osisIDWork="OSIS Test"><div type="book" osisID="John"><chapter osisID="John.3"><verse osisID="John.3.16">For God so loved &amp; gave</verse><verse sID="John.3.17" osisID="John.3.17"/>For God sent<verse eID="John.3.17"/></chapter></div></osisText></osis>"#;
        let b = &import_bytes(osis.as_bytes(), "x").unwrap()[0];
        let j = find_book(b, "John").unwrap();
        assert_eq!(b.books[j].chapters[2][15], "For God so loved & gave");
        assert_eq!(b.books[j].chapters[2][16], "For God sent");

        let opensong = r#"<bible><b n="Genesis"><c n="1"><v n="1">In the beginning</v><v n="2">And the earth</v></c></b></bible>"#;
        let b = &import_bytes(opensong.as_bytes(), "esv").unwrap()[0];
        assert_eq!(b.books[0].name, "Genesis");
        assert_eq!(b.books[0].chapters[0][1], "And the earth");

        // Compressed: gzip, and a zip holding a JSON file.
        let gz = encode_stored(&b.clone()).unwrap();
        assert_eq!(decode_stored(&gz).unwrap(), *b);
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.start_file::<_, ()>("bibles/nkjv.json", zip::write::FileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, thiago.as_bytes()).unwrap();
        let zipped = z.finish().unwrap().into_inner();
        let b = &import_bytes(&zipped, "download").unwrap()[0];
        assert_eq!(b.abbrev, "NKJV");
    }
}
