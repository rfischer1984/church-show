//! The native Scripture window — it works like the regular workspace's: choose a
//! book, chapter and verses (or type a reference, or words to search for), see
//! the first slide, choose how verses are shown, then show them, add them to a
//! playlist or presentation, save them to the library, or copy the text.

use super::menus::{self, item, line, open_menu};
use super::{ScBook, ScLine, ScNum, ScriptureData, State, Workspace, png_pixels};
use crate::Ev;
use crate::proxy::Proxy;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

type Ui = Arc<crate::ui::Ui>;

#[derive(Default)]
struct Sc {
    /// Installed Bibles: (abbreviation, name).
    bibles: Vec<(String, String)>,
    /// The chosen Bible's books: (name, verses in each chapter).
    books: Vec<(String, Vec<usize>)>,
    book: Option<usize>,
    chapter: Option<usize>,
    v1: Option<usize>,
    v2: Option<usize>,
    /// The passage found ({label, abbrev, book, spans, rows}).
    look: Option<serde_json::Value>,
    /// Styles: (name, path).
    styles: Vec<(String, String)>,
    /// Bumped on every lookup; a stale answer is dropped.
    request: u64,
}

fn abbrev(sc: &Sc, d: &ScriptureData) -> String {
    sc.bibles.get(d.get_bible_index() as usize).map(|b| b.0.clone()).unwrap_or_else(|| "KJV".into())
}

/// The passage as the regular workspace describes it (Bible, reference, how it's shown, style).
fn spec(sc: &Sc, d: &ScriptureData) -> serde_json::Value {
    let template = (d.get_style() as usize).checked_sub(1).and_then(|i| sc.styles.get(i)).map(|s| s.1.clone());
    serde_json::json!({
        "bible": abbrev(sc, d),
        "reference": d.get_query().trim(),
        "options": { "per_slide": d.get_per(), "numbers": d.get_numbers(), "reference": d.get_reference(), "version": d.get_version() },
        "template": template,
    })
}
fn src(sc: &Sc, d: &ScriptureData) -> String {
    format!("scripture:{}", spec(sc, d))
}
/// "John 3:16-18 (KJV)", or just the reference when the slides don't show the version.
fn names(sc: &Sc, d: &ScriptureData) -> (String, String) {
    let Some(l) = &sc.look else { return (String::new(), String::new()) };
    let label = l["label"].as_str().unwrap_or("").to_string();
    let full = format!("{label} ({})", l["abbrev"].as_str().unwrap_or(""));
    let short = if d.get_reference() && d.get_version() { full.clone() } else { label };
    (full, short)
}

fn render_books(sc: &Sc, d: &ScriptureData) {
    let q = d.get_book_filter().trim().to_lowercase();
    let rows: Vec<ScBook> = sc.books.iter().enumerate().filter(|(_, (n, _))| q.is_empty() || n.to_lowercase().contains(&q)).map(|(i, (n, c))| ScBook { name: n.as_str().into(), chapters: c.len() as i32, index: i as i32 }).collect();
    d.set_books(ModelRc::new(VecModel::from(rows)));
    d.set_book(sc.book.map_or(-1, |b| b as i32));
}

fn render_grid(sc: &Sc, d: &ScriptureData) {
    let Some((name, chapters)) = sc.book.and_then(|b| sc.books.get(b)) else {
        d.set_grid(ModelRc::default());
        return;
    };
    match sc.chapter {
        None => {
            d.set_grid_chapters(true);
            d.set_grid_label(format!("{} — CHAPTER", name.to_uppercase()).into());
            d.set_grid(ModelRc::new(VecModel::from((1..=chapters.len()).map(|n| ScNum { n: n as i32, state: 0 }).collect::<Vec<_>>())));
        }
        Some(c) => {
            let n = chapters.get(c - 1).copied().unwrap_or(0);
            let (lo, hi) = (sc.v1.unwrap_or(0), sc.v2.or(sc.v1).unwrap_or(0));
            d.set_grid_chapters(false);
            d.set_grid_label(format!("{} {c} — VERSES", name.to_uppercase()).into());
            d.set_grid(ModelRc::new(VecModel::from(
                (1..=n).map(|v| ScNum { n: v as i32, state: if v == lo || v == hi { 1 } else if lo > 0 && v > lo && v < hi { 2 } else { 0 } }).collect::<Vec<_>>(),
            )));
        }
    }
}

/// What's typed changed: nothing can be shown or added until it's looked up again.
fn invalidate(s: &mut Sc, d: &ScriptureData) {
    s.look = None;
    s.request += 1;
    REQUEST.with(|r| r.set(s.request));
    d.set_ready(false);
    d.set_count("".into());
    d.set_preview(Default::default());
}

/// Looks up what's typed (or searches the words) and shows it.
fn refresh(ui: &Ui, ws: &Workspace, sc: &Rc<RefCell<Sc>>) {
    let d = ws.global::<ScriptureData>();
    let q = d.get_query().trim().to_string();
    let mut s = sc.borrow_mut();
    s.request += 1;
    // Any picture still being drawn is for an older passage now.
    REQUEST.with(|r| r.set(s.request));
    let off = |d: &ScriptureData| {
        d.set_ready(false);
        d.set_preview(Default::default());
        d.set_count("".into());
    };
    if q.is_empty() {
        s.look = None;
        off(&d);
        d.set_error("".into());
        d.set_lines(ModelRc::default());
        d.set_empty_note("Type a reference like John 3:16-18, several separated by “;”, or words to search for. Or choose a book on the left.".into());
        return;
    }
    let bible = abbrev(&s, &d);
    match ui.native_bible_lookup(&bible, &q) {
        Ok(r) => {
            d.set_error("".into());
            let rows: Vec<serde_json::Value> = r["rows"].as_array().cloned().unwrap_or_default();
            let mut lines = vec![ScLine { kind: 0, reference: "".into(), text: format!("{} ({}) · {} verse{}", r["label"].as_str().unwrap_or(""), r["abbrev"].as_str().unwrap_or(""), rows.len(), if rows.len() == 1 { "" } else { "s" }).into() }];
            let multi_book = rows.iter().map(|x| x[0].as_str().unwrap_or("")).collect::<std::collections::HashSet<_>>().len() > 1;
            let (mut last_b, mut last_c) = (None::<String>, None::<i64>);
            for x in &rows {
                let (bk, c, v, t) = (x[0].as_str().unwrap_or(""), x[1].as_i64().unwrap_or(0), x[2].as_i64().unwrap_or(0), x[3].as_str().unwrap_or(""));
                if multi_book && last_b.as_deref() != Some(bk) {
                    lines.push(ScLine { kind: 0, reference: "".into(), text: bk.into() });
                } else if last_c.is_some_and(|l| l != c) {
                    lines.push(ScLine { kind: 0, reference: "".into(), text: format!("Chapter {c}").into() });
                }
                last_b = Some(bk.to_string());
                last_c = Some(c);
                lines.push(ScLine { kind: 1, reference: format!("{c}:{v}").into(), text: t.into() });
            }
            d.set_lines(ModelRc::new(VecModel::from(lines)));
            let n = rows.len().div_ceil(d.get_per().max(1) as usize);
            d.set_count(format!("{n} slide{}", if n == 1 { "" } else { "s" }).into());
            d.set_ready(true);
            // The book, chapter and verses typed show in the grid too.
            if let Some(b) = r["book"].as_u64().map(|b| b as usize).filter(|b| *b < s.books.len()) {
                s.book = Some(b);
            }
            let spans = r["spans"].as_array().cloned().unwrap_or_default();
            if spans.len() == 1 {
                let sp = &spans[0];
                s.chapter = sp["chapter"].as_u64().map(|c| c as usize);
                s.v1 = sp["first"].as_u64().map(|v| v as usize);
                s.v2 = sp["last"].as_u64().map(|v| v as usize);
            }
            s.look = Some(r);
            render_books(&s, &d);
            render_grid(&s, &d);
            preview(ui, ws, &s, &d);
        }
        Err(e) => {
            s.look = None;
            off(&d);
            // What was shown before goes (like the regular workspace).
            d.set_lines(ModelRc::new(VecModel::<ScLine>::default()));
            d.set_count("".into());
            // Not a reference: search the words instead.
            if !q.chars().any(|c| c.is_ascii_digit()) && q.chars().count() >= 3 {
                match ui.native_bible_search(&bible, &q) {
                    Ok((hits, total)) => {
                        d.set_error("".into());
                        let mut lines = vec![ScLine {
                            kind: 0,
                            reference: "".into(),
                            text: if total == 0 { format!("No verses with “{q}”") } else { format!("{total} verse{} with “{q}”{}", if total == 1 { "" } else { "s" }, if total > hits.len() { format!(" (first {})", hits.len()) } else { String::new() }) }.into(),
                        }];
                        lines.extend(hits.iter().map(|h| ScLine { kind: 2, reference: format!("{} {}:{}", h[0].as_str().unwrap_or(""), h[1], h[2]).into(), text: h[3].as_str().unwrap_or("").into() }));
                        d.set_lines(ModelRc::new(VecModel::from(lines)));
                    }
                    Err(e) => d.set_error(e.to_string().into()),
                }
            } else {
                d.set_error(e.to_string().into());
            }
        }
    }
}

/// The first slide, drawn on a worker.
fn preview(ui: &Ui, ws: &Workspace, s: &Sc, d: &ScriptureData) {
    let (ui, weak, src, request) = (ui.clone(), ws.as_weak(), src(s, d), s.request);
    std::thread::spawn(move || {
        let Some(px) = ui.native_thumb(&src, 0, 600).ok().and_then(|png| png_pixels(&png)) else { return };
        let _ = slint::invoke_from_event_loop(move || {
            // Only the latest passage's picture.
            if REQUEST.with(|r| r.get()) != request {
                return;
            }
            if let Some(ws) = weak.upgrade() {
                ws.global::<ScriptureData>().set_preview(slint::Image::from_rgba8(px));
            }
        });
    });
}
thread_local! {
    static REQUEST: Rc<std::cell::Cell<u64>> = Rc::new(std::cell::Cell::new(0));
}

/// Stores how verses are shown (shared with the regular workspace).
fn store_options(ui: &Ui, s: &Sc, d: &ScriptureData) {
    let mut prefs = ui.native_scripture_prefs();
    let style = (d.get_style() as usize).checked_sub(1).and_then(|i| s.styles.get(i)).map(|s| s.1.clone()).unwrap_or_default();
    super::settings::set_pref(&mut prefs, "per", d.get_per().into());
    super::settings::set_pref(&mut prefs, "nums", d.get_numbers().into());
    super::settings::set_pref(&mut prefs, "refline", d.get_reference().into());
    super::settings::set_pref(&mut prefs, "ver", d.get_version().into());
    super::settings::set_pref(&mut prefs, "style", style.into());
    super::settings::set_pref(&mut prefs, "bible", abbrev(s, d).into());
    let _ = ui.native_set_scripture_prefs(&prefs);
}

fn load_bible(ui: &Ui, s: &mut Sc, d: &ScriptureData) {
    let a = abbrev(s, d);
    s.books = ui.native_bible_chapters(&a).unwrap_or_default();
    s.book = None;
    s.chapter = None;
    s.v1 = None;
    s.v2 = None;
    render_books(s, d);
    render_grid(s, d);
}

/// Copies text to the clipboard.
pub(super) fn copy_to_clipboard(text: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        return arboard::Clipboard::new().and_then(|mut c| c.set_text(text)).map_err(std::io::Error::other);
    }
    #[cfg(not(windows))]
    copy_with_command(text)
}

#[cfg(not(windows))]
fn copy_with_command(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(target_os = "macos")]
    // pbcopy reads UTF-8 only when told; otherwise “quotes” and accents come out garbled.
    let mut child = std::process::Command::new("pbcopy").env("LANG", "en_US.UTF-8").env("LC_CTYPE", "UTF-8").stdin(std::process::Stdio::piped()).spawn()?;
    #[cfg(not(target_os = "macos"))]
    let mut child = std::process::Command::new("xclip").args(["-selection", "clipboard"]).stdin(std::process::Stdio::piped()).spawn()?;
    child.stdin.take().map(|mut i| i.write_all(text.as_bytes())).transpose()?;
    child.wait().map(|_| ())
}

/// Import a Bible… (the Scripture window's menu, File → Import Bible…).
pub(super) fn import_bible(ui: &Ui, ws: &Workspace) {
    ws.set_status("Choose a Bible file (.json, .xml, .zip or .gz)…".into());
    let ui2 = ui.clone();
    menus::background(ws, move || ui2.native_bible_import(), move |ws, r| match r {
        Ok(added) if added.is_empty() => {}
        Ok(added) => {
            ws.invoke_open_scripture(false);
            ws.set_status(format!("Added {}", added.join(", ")).into());
        }
        Err(e) => super::fail(ws, format!("Couldn't import that Bible: {e}")),
    });
}

/// The completion for what's typed in a reference field ("Jo" → "John"), if there is one.
pub(super) fn completion(ui: &Ui, abbrev: &str, q: &str) -> Option<String> {
    let lower = q.to_lowercase();
    ui.native_bible_suggest(abbrev, q).into_iter().find(|t| t.to_lowercase().starts_with(&lower) && t.chars().count() > q.chars().count()).map(|full| {
        let rest: String = full.chars().skip(q.chars().count()).collect();
        format!("{q}{rest}")
    })
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    {
        // Completing a reference after a short pause (like the regular workspace).
        let (ui, weak) = (ui.clone(), ws.as_weak());
        let timer = Rc::new(slint::Timer::default());
        ws.global::<ScriptureData>().on_suggest(move |q| {
            let (ui, weak) = (ui.clone(), weak.clone());
            timer.start(slint::TimerMode::SingleShot, Duration::from_millis(120), move || {
                let Some(ws) = weak.upgrade() else { return };
                let d = ws.global::<ScriptureData>();
                if d.get_query() != q || q.trim().chars().count() < 2 { return; }
                let abbrev = d.get_bibles().row_data(d.get_bible_index().max(0) as usize).map(|b| b.split(" — ").next().unwrap_or("").to_string()).unwrap_or_default();
                if let Some(full) = completion(&ui, &abbrev, &q) {
                    d.set_sugg_for_bytes(q.len() as i32);
                    d.set_sugg_bytes(full.len() as i32);
                    d.set_sugg_for(q.clone());
                    d.set_sugg(full.into());
                }
            });
        });
    }
    let sc = Rc::new(RefCell::new(Sc::default()));
    let d = ws.global::<ScriptureData>();
    // Opening: the Bible chosen last, how verses are shown, and (from below) the passage picked.
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        ws.on_open_scripture(move |with_passage| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let mut s = sc.borrow_mut();
            s.bibles = ui.native_bibles();
            let prefs = ui.native_scripture_prefs();
            let chosen: Option<String> = prefs.get("op.sc.bible").and_then(|v| v.as_str()).and_then(|v| serde_json::from_str(v).ok());
            d.set_bibles(ModelRc::new(VecModel::from(s.bibles.iter().map(|(a, n)| SharedString::from(format!("{a} — {n}"))).collect::<Vec<_>>())));
            d.set_bible_index(chosen.and_then(|c| s.bibles.iter().position(|b| b.0.eq_ignore_ascii_case(&c))).unwrap_or(0) as i32);
            s.styles = ui.native_styles().into_iter().map(|(n, p)| (n.trim_start_matches("Template: ").to_string(), p)).collect();
            d.set_styles(ModelRc::new(VecModel::from(std::iter::once("Default look".to_string()).chain(s.styles.iter().map(|s| s.0.clone())).map(SharedString::from).collect::<Vec<_>>())));
            let (o, style) = super::settings::verse_choices(&ui);
            d.set_per(o.per_slide as i32);
            d.set_numbers(o.numbers);
            d.set_reference(o.reference);
            d.set_version(o.version);
            d.set_style(style.and_then(|p| s.styles.iter().position(|x| x.1 == p)).map_or(0, |i| i as i32 + 1));
            d.set_book_filter("".into());
            load_bible(&ui, &mut s, &d);
            if with_passage {
                let title = ws.get_scripture_title().to_string();
                d.set_query(title.rsplit_once(" (").map(|(r, _)| r.to_string()).unwrap_or(title).into());
            }
            drop(s);
            d.set_open(true);
            refresh(&ui, &ws, &sc);
        });
    }
    {
        let weak = ws.as_weak();
        d.on_close(move || {
            if let Some(ws) = weak.upgrade() {
                ws.global::<ScriptureData>().set_open(false);
            }
        });
    }
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        d.on_bible_changed(move || {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            {
                let mut s = sc.borrow_mut();
                load_bible(&ui, &mut s, &d);
                store_options(&ui, &s, &d);
            }
            refresh(&ui, &ws, &sc);
        });
    }
    {
        let (sc, weak) = (sc.clone(), ws.as_weak());
        d.on_filter_changed(move || {
            if let Some(ws) = weak.upgrade() {
                render_books(&sc.borrow(), &ws.global::<ScriptureData>());
            }
        });
    }
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        d.on_book_click(move |b| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            // The cursor goes to the reference field (like the regular workspace).
            d.set_focus_seq(d.get_focus_seq() + 1);
            let one_chapter = {
                let mut s = sc.borrow_mut();
                let b = b.max(0) as usize;
                let Some((name, chapters)) = s.books.get(b).cloned() else { return };
                s.book = Some(b);
                s.chapter = None;
                s.v1 = None;
                s.v2 = None;
                // The passage shown before is gone until a chapter is picked.
                invalidate(&mut s, &d);
                d.set_query(format!("{name} ").into());
                if chapters.len() == 1 {
                    s.chapter = Some(1);
                }
                render_books(&s, &d);
                render_grid(&s, &d);
                chapters.len() == 1
            };
            if one_chapter {
                let name = sc.borrow().books[b.max(0) as usize].0.clone();
                d.set_query(format!("{name} 1").into());
                refresh(&ui, &ws, &sc);
            }
        });
    }
    // Typing: looked up after a short pause (Enter at once).
    let typing = Rc::new(slint::Timer::default());
    {
        let (ui, sc, weak, typing) = (ui.clone(), sc.clone(), ws.as_weak(), typing.clone());
        d.on_query_edited(move || {
            let Some(ws) = weak.upgrade() else { return };
            invalidate(&mut sc.borrow_mut(), &ws.global::<ScriptureData>());
            let (ui, sc, weak) = (ui.clone(), sc.clone(), weak.clone());
            typing.start(slint::TimerMode::SingleShot, Duration::from_millis(250), move || {
                if let Some(ws) = weak.upgrade() {
                    refresh(&ui, &ws, &sc);
                }
            });
        });
    }
    {
        let (ui, sc, weak, typing) = (ui.clone(), sc.clone(), ws.as_weak(), typing.clone());
        d.on_query_accepted(move || {
            typing.stop();
            if let Some(ws) = weak.upgrade() {
                refresh(&ui, &ws, &sc);
            }
        });
    }
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        d.on_num_click(move |n, shift| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            {
                let mut s = sc.borrow_mut();
                let Some(name) = s.book.and_then(|b| s.books.get(b)).map(|b| b.0.clone()) else { return };
                let n = n.max(1) as usize;
                match s.chapter {
                    None => {
                        s.chapter = Some(n);
                        s.v1 = None;
                        s.v2 = None;
                        d.set_query(format!("{name} {n}").into());
                    }
                    Some(c) => {
                        match (shift, s.v1) {
                            (true, Some(v1)) => {
                                s.v2 = Some(n.max(v1));
                                s.v1 = Some(n.min(v1));
                            }
                            _ => {
                                s.v1 = Some(n);
                                s.v2 = None;
                            }
                        }
                        let (a, b) = (s.v1.unwrap_or(n), s.v2.unwrap_or(0));
                        d.set_query(if b > a { format!("{name} {c}:{a}-{b}") } else { format!("{name} {c}:{a}") }.into());
                    }
                }
                render_grid(&s, &d);
            }
            refresh(&ui, &ws, &sc);
        });
    }
    {
        let (sc, weak) = (sc.clone(), ws.as_weak());
        d.on_back_to_chapters(move || {
            let Some(ws) = weak.upgrade() else { return };
            let mut s = sc.borrow_mut();
            s.chapter = None;
            render_grid(&s, &ws.global::<ScriptureData>());
        });
    }
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        d.on_hit_click(move |reference, add| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let cur = d.get_query().trim().to_string();
            // ⌘: add it to the reference typed (when that's a reference).
            let is_ref = sc.borrow().look.is_some() && cur.chars().any(|c| c.is_ascii_digit());
            d.set_query(if add && is_ref { format!("{cur}; {reference}") } else { reference.to_string() }.into());
            refresh(&ui, &ws, &sc);
        });
    }
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        d.on_options_changed(move || {
            let Some(ws) = weak.upgrade() else { return };
            store_options(&ui, &sc.borrow(), &ws.global::<ScriptureData>());
            refresh(&ui, &ws, &sc);
        });
    }
    {
        let (sc, proxy, weak) = (sc.clone(), proxy.clone(), ws.as_weak());
        d.on_show_now(move || {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let s = sc.borrow();
            if s.look.is_none() {
                return;
            }
            let _ = proxy.send_event(Ev::Open { src: src(&s, &d), slide: 0 });
            d.set_open(false);
            ws.set_status(format!("{} is live", names(&s, &d).0).into());
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        d.on_screens(move |x, y| {
            if let Some(ws) = weak.upgrade() {
                menus::open_screens_menu(&ui, &ws, &state, x, y, super::submenu::Target::Scripture, "Scripture");
            }
        });
    }
    {
        let (ui, state, sc, weak) = (ui.clone(), state.clone(), sc.clone(), ws.as_weak());
        d.on_add_playlist(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let s = sc.borrow();
            if s.look.is_some() {
                super::places::open_at(&ws, &state, x, y, super::places::putting(&ui, &state, vec![(names(&s, &d).1, src(&s, &d))]));
            }
        });
    }
    {
        let (ui, sc, state, weak) = (ui.clone(), sc.clone(), state.clone(), ws.as_weak());
        d.on_add_presentation(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let s = sc.borrow();
            if s.look.is_none() {
                return;
            }
            presentation_menu(&ui, &ws, &state, x, y, src(&s, &d), names(&s, &d).0);
        });
    }
    {
        let (ui, sc, state, weak) = (ui.clone(), sc.clone(), state.clone(), ws.as_weak());
        d.on_save_to_library(move || {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let spec = spec(&sc.borrow(), &d);
            match ui.native_scripture_save(spec) {
                Ok((_, name)) => {
                    menus::fill(&ui, &ws, &state, false);
                    ws.set_status(format!("Saved “{name}” to your library").into());
                }
                Err(e) => super::fail(&ws, e.to_string()),
            }
        });
    }
    {
        let (sc, weak) = (sc.clone(), ws.as_weak());
        d.on_copy_text(move || {
            let Some(ws) = weak.upgrade() else { return };
            let s = sc.borrow();
            let Some(l) = &s.look else { return };
            let mut out = format!("{} ({})\n", l["label"].as_str().unwrap_or(""), l["abbrev"].as_str().unwrap_or(""));
            let mut last_b = None::<String>;
            for x in l["rows"].as_array().into_iter().flatten() {
                let bk = x[0].as_str().unwrap_or("").to_string();
                if last_b.as_ref() != Some(&bk) {
                    out.push_str(&format!("\n{bk} {}\n", x[1]));
                    last_b = Some(bk);
                }
                out.push_str(&format!("{} {}\n", x[2], x[3].as_str().unwrap_or("")));
            }
            match copy_to_clipboard(out.trim_end()) {
                Ok(()) => ws.set_status("Copied".into()),
                Err(e) => super::fail(&ws, format!("Couldn't copy: {e}")),
            }
        });
    }
    {
        let (ui, sc, state, weak) = (ui.clone(), sc.clone(), state.clone(), ws.as_weak());
        d.on_verses_menu(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            // Like the regular workspace: Show Now, then every place it can go.
            let mut items = vec![item("Show Now", |ws: &Workspace| ws.global::<ScriptureData>().invoke_show_now()), line()];
            let (name, pl_name, source) = { let s = sc.borrow(); if s.look.is_none() { return; } let (n, p) = names(&s, &d); (n, p, src(&s, &d)) };
            items.extend(menus::words_items(&ui, &ws, &state, name, pl_name, source));
            open_menu(&ws, x, y, items);
        });
    }
    {
        let (ui, sc, weak) = (ui.clone(), sc.clone(), ws.as_weak());
        d.on_bible_more(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let d = ws.global::<ScriptureData>();
            let a = abbrev(&sc.borrow(), &d);
            let mut items = vec![{
                let ui = ui.clone();
                item("Import a Bible…", move |ws: &Workspace| import_bible(&ui, ws))
            }];
            if !ui.native_bible_builtin(&a) {
                let ui = ui.clone();
                items.push(line());
                items.push(item(&format!("Remove “{a}”…"), move |ws: &Workspace| {
                    let a2 = a.clone();
                    menus::ask(ws, &format!("Remove the {a2} Bible from Church Show?"), "Remove", move |ws| match ui.native_bible_remove(&a2) {
                        Ok(()) => ws.invoke_open_scripture(false),
                        Err(e) => super::fail(ws, e.to_string()),
                    });
                }));
            }
            open_menu(&ws, x, y, items);
        });
    }
}

/// "Add to presentation…" (like the regular workspace): the presentation open in Edit ("After
/// this slide in …"), the one shown ("End of …"), the other Church Show presentations, then New Presentation….
fn presentation_menu(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, x: f32, y: f32, src: String, name: String) {
    let mut items = vec![("#Add to presentation".to_string(), None)];
    items.extend(presentation_items(ui, ws, state, src, name));
    open_menu(ws, x, y, items);
}

/// The presentations words can go into (see `presentation_menu`), then New Presentation….
pub(super) fn presentation_items(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: String, name: String) -> Vec<(String, Option<menus::Then>)> {
    let lib = ui.native_library();
    let mut items = Vec::new();
    let (editing, shown) = {
        let st = state.borrow();
        let editing = st.edit.as_ref().filter(|_| ws.get_editing()).and_then(|d| Some((d["name"].as_str()?.to_string(), d["path"].as_str()?.to_string()))).filter(|(_, p)| p.to_ascii_lowercase().ends_with(".bcog"));
        let row = st.current.as_deref().map(super::presentations::row_of);
        let shown = row.as_deref().and_then(|c| c.strip_prefix("file:")).filter(|p| p.to_ascii_lowercase().ends_with(".bcog") && editing.as_ref().is_none_or(|e| e.1 != *p)).map(str::to_string);
        (editing, shown)
    };
    if let Some((ename, _)) = &editing {
        let (src, name) = (src.clone(), name.clone());
        items.push(item(&format!("After this slide in “{ename}”"), move |ws: &Workspace| {
            ws.invoke_ed_action("addsource".into(), serde_json::json!({ "src": src, "name": name }).to_string().into());
        }));
    }
    let all: Vec<(String, String)> = lib["libraries"].as_array().into_iter().flatten().flat_map(|l| l["presentations"].as_array().cloned().unwrap_or_default()).filter_map(|p| Some((p["name"].as_str()?.to_string(), p["path"].as_str()?.to_string()))).filter(|(_, p)| p.to_ascii_lowercase().ends_with(".bcog")).collect();
    let mut ordered: Vec<(String, String, bool)> = Vec::new();
    if let Some(p) = shown.as_ref().and_then(|s| all.iter().find(|(_, p)| p == s)) {
        ordered.push((p.0.clone(), p.1.clone(), true));
    }
    for (n, p) in &all {
        if Some(p) == shown.as_ref() || editing.as_ref().is_some_and(|e| e.1 == *p) {
            continue;
        }
        ordered.push((n.clone(), p.clone(), false));
    }
    for (pname, path, end) in ordered {
        let (ui, state, src, name) = (ui.clone(), state.clone(), src.clone(), name.clone());
        let label = if end { format!("End of “{pname}”") } else { pname.clone() };
        items.push(item(&label, move |ws: &Workspace| match ui.native_pres_add(&path, &src) {
            Ok(n) => {
                ui.invalidate(&format!("file:{path}"));
                menus::fill(&ui, ws, &state, true);
                ws.set_status(format!("Added {name} to the end of “{pname}” ({n} slide{})", if n == 1 { "" } else { "s" }).into());
            }
            Err(e) => super::fail(ws, e.to_string()),
        }));
    }
    let (ui, state) = (ui.clone(), state.clone());
    items.push(item("New Presentation…", move |ws: &Workspace| {
        menus::prompt(ws, "Name for the new presentation:", &name, move |ws, new_name| {
            let new_name = new_name.trim().to_string();
            if new_name.is_empty() { return; }
            match ui.native_new_presentation(&src, &new_name) {
                Ok(_) => {
                    menus::fill(&ui, ws, &state, false);
                    ws.set_status(format!("New presentation “{new_name}”").into());
                }
                Err(e) => super::fail(ws, e.to_string()),
            }
        });
    }));
    items
}
