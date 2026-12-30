//! What AI assistants (Claude, ChatGPT) can do in the open app (`crate::assistant` is the
//! connection). Every change goes through the same code the workspace uses: `oplist::update`
//! (team services go to the team through `teams::queue_changes`), service clips for slide words,
//! looks like Edit Look…. Never changes a service that is on the screens, nor a team service the
//! user can't edit. Item and slide numbers start at 1.

use crate::assistant::{Need, tool};
use crate::oplist::{Entry, List};
use crate::ui::Ui;
use crate::Ev;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

type Out = Result<String, String>;

/// Starts the connection (Settings decides per call whether it may be used).
pub(super) fn start(ui: Arc<Ui>, proxy: crate::proxy::Proxy) {
    let handler = move |name: &str, args: &Value| -> Out {
        let need = tool(name).map(|t| t.need).ok_or_else(|| format!("There's no tool called “{name}”."))?;
        let st = ui.native_settings();
        if !st.assistant_access {
            return Err("AI assistants are switched off in Church Show. Turn on Settings → Advanced → AI assistants → “Let AI assistants see and change services”, then try again.".into());
        }
        if need == Need::Run && !st.assistant_run_show {
            return Err("Running the show is switched off for AI assistants. Turn on Settings → Advanced → AI assistants → “Let them run the show” to allow it.".into());
        }
        let out = run(&ui, &proxy, name, args);
        if need == Need::Change && let Ok(done) = &out {
            println!("assistant: {done}");
            let _ = proxy.send_event(Ev::AssistantChanged(format!("AI assistant: {}", first_line(done))));
        }
        out
    };
    if let Err(e) = crate::assistant::listen(Box::new(handler)) {
        eprintln!("warning: AI assistants can't connect: {e}");
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or_default()
}

fn run(ui: &Arc<Ui>, proxy: &crate::proxy::Proxy, name: &str, a: &Value) -> Out {
    match name {
        "list_services" => Ok(pretty(&list_services(ui))),
        "get_service" => get_service(ui, &find(text(a, "service")?)?),
        "get_slides" => get_slides(ui, a),
        "search_library" => search_library(ui, a),
        "get_song" => song(ui, text(a, "song")?).map(|s| pretty(&json!({ "id": s.id, "title": s.title, "author": s.author, "ccli": s.ccli, "copyright": s.copyright, "order": s.order, "lyrics": s.lyrics }))),
        "bible_lookup" => bible_lookup(ui, a),
        "list_looks" => Ok(pretty(&json!({
            "looks": looks(ui).into_iter().map(|(name, _)| name).collect::<Vec<_>>(),
            "bibles": ui.native_bibles().into_iter().map(|(abbrev, name)| json!({ "abbrev": abbrev, "name": name })).collect::<Vec<_>>(),
        }))),
        "get_live" => Ok(pretty(&live(ui))),
        "create_service" => create_service(ui, a),
        "rename_service" => {
            let l = changeable(ui, text(a, "service")?)?;
            let new = text(a, "name")?.trim();
            ui.native_playlist_change("rename", json!({ "playlist": l.id, "name": new })).map_err(plain)?;
            Ok(format!("Renamed “{}” to “{new}”.", l.label()))
        }
        "add_item" => add_item(ui, a),
        "move_item" => {
            let l = changeable(ui, text(a, "service")?)?;
            let (from, to) = (item_no(&l, a, "item")?, number(a, "to")?);
            anyhow_ok(ui.native_service_change(&l.id, |l| {
                let e = l.items.remove(from);
                l.items.insert((to.max(1) - 1).min(l.items.len()), e);
                Ok(())
            }))?;
            Ok(format!("Moved “{}” in “{}” to number {}.", l.items[from].name, l.label(), to.max(1).min(l.items.len())))
        }
        "remove_item" => {
            let l = changeable(ui, text(a, "service")?)?;
            let k = item_no(&l, a, "item")?;
            if l.items[k].is_section() {
                return Err(format!("Item {} is the heading of the section “{}”, not an item. remove_section takes out a heading; to empty a section, take out its items.", k + 1, l.items[k].name));
            }
            anyhow_ok(ui.native_service_change(&l.id, |l| Ok(drop(l.items.remove(k)))))?;
            Ok(format!("Took “{}” out of “{}”.", l.items[k].name, l.label()))
        }
        "remove_section" => {
            let l = changeable(ui, text(a, "service")?)?;
            let name = text(a, "section")?;
            let key = section_key(&l, name)?;
            anyhow_ok(ui.native_service_change(&l.id, |l| l.remove_section(&key)))?;
            Ok(format!("Took the heading “{}” out of “{}”. Its items are now in the section above.", name.trim(), l.label()))
        }
        "add_section" => {
            let l = changeable(ui, text(a, "service")?)?;
            let new = text(a, "name")?.trim().to_string();
            let after = a["after"].as_str().filter(|s| !s.trim().is_empty()).map(|s| section_key(&l, s)).transpose()?;
            anyhow_ok(ui.native_service_change(&l.id, |l| l.add_section(&new, crate::oplist::SectionKind::guess(&new), after.as_deref())))?;
            Ok(format!("Added the section “{new}” to “{}”.", l.label()))
        }
        "rename_section" => {
            let l = changeable(ui, text(a, "service")?)?;
            let key = section_key(&l, text(a, "section")?)?;
            let new = text(a, "name")?.trim().to_string();
            anyhow_ok(ui.native_service_change(&l.id, |l| l.set_section(&key, Some(&new), None, None, None)))?;
            Ok(format!("Renamed the section “{}” to “{new}” in “{}”.", text(a, "section")?, l.label()))
        }
        "set_section_look" => {
            let l = changeable(ui, text(a, "service")?)?;
            let key = section_key(&l, text(a, "section")?)?;
            let look = text(a, "look")?;
            let path = if look.eq_ignore_ascii_case("none") { String::new() } else { look_path(ui, look)? };
            anyhow_ok(ui.native_service_change(&l.id, |l| l.set_section_template(&key, &path)))?;
            Ok(format!("The section “{}” in “{}” now uses {}.", text(a, "section")?, l.label(), if path.is_empty() { "the slides' own look".to_string() } else { format!("the look “{look}”") }))
        }
        "set_item_look" => set_item_look(ui, a),
        "set_slide_text" => set_slide_text(ui, a),
        "set_item_background" => set_item_background(ui, a),
        "set_slide_background" => set_slide_background(ui, a),
        "add_media" => add_media(ui, a),
        "create_folder" => {
            let name = text(a, "name")?.trim().to_string();
            ui.native_new_media_folder(&name, false).map_err(plain)?;
            Ok(format!("Made the media folder “{name}”. add_media puts files in it."))
        }
        "update_song" => update_song(ui, a),
        "create_song" => create_song(ui, a),
        "show_item" => {
            let l = find(text(a, "service")?)?;
            let k = item_no(&l, a, "item")?;
            if l.items[k].is_section() {
                return Err("That's a section heading. Pick an item under it.".into());
            }
            // Remote and playlists count items without the headings.
            let nth = l.items[..k].iter().filter(|e| !e.is_section()).count();
            proxy.send_event(Ev::OpenItem { src: format!("op:{}", l.id), item: nth }).map_err(|_| "Church Show is closing.".to_string())?;
            Ok(format!("Put “{}” from “{}” on the screens.", l.items[k].name, l.label()))
        }
        "next_slide" => cmd(proxy, crate::Cmd::Next, "Went to the next slide."),
        "previous_slide" => cmd(proxy, crate::Cmd::Prev, "Went to the previous slide."),
        "clear" => {
            let (c, said) = match text(a, "what")? {
                "slide" => (crate::Cmd::ClearSlide, "Cleared the words."),
                "media" => (crate::Cmd::HideMedia, "Cleared the picture or video."),
                "audio" => (crate::Cmd::ClearAudio, "Stopped the audio."),
                "all" => (crate::Cmd::ClearAll, "Cleared the screens."),
                other => return Err(format!("“{other}” isn't something to clear. Use slide, media, audio or all.")),
            };
            cmd(proxy, c, said)
        }
        _ => Err(format!("There's no tool called “{name}”.")),
    }
}

fn cmd(proxy: &crate::proxy::Proxy, c: crate::Cmd, said: &str) -> Out {
    proxy.send_event(Ev::Cmd(c)).map_err(|_| "Church Show is closing.".to_string())?;
    Ok(said.into())
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// Errors from the shared code, said plainly (they're written for the operator already).
fn plain(e: anyhow::Error) -> String {
    let s = e.to_string();
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str() + if s.ends_with(['.', '!', '?']) { "" } else { "." },
        None => "That didn't work.".into(),
    }
}
fn anyhow_ok<T>(r: anyhow::Result<T>) -> Result<T, String> {
    r.map_err(plain)
}

fn text<'a>(a: &'a Value, key: &str) -> Result<&'a str, String> {
    a[key].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| format!("Say which {}.", key.replace('_', " ")))
}
fn number(a: &Value, key: &str) -> Result<usize, String> {
    a[key].as_u64().map(|n| n as usize).or_else(|| a[key].as_str().and_then(|s| s.trim().parse().ok())).ok_or_else(|| format!("Give the {key} as a number."))
}

// ---------------------------------------------------------------- Services

fn find(key: &str) -> Result<List, String> {
    let lists = crate::oplist::read();
    let key = key.trim().trim_start_matches("op:");
    lists
        .iter()
        .find(|l| l.id == key)
        .or_else(|| lists.iter().find(|l| l.name.eq_ignore_ascii_case(key) || l.label().eq_ignore_ascii_case(key)))
        .cloned()
        .ok_or_else(|| format!("There's no service or playlist called “{key}”. list_services shows them."))
}

fn team(id: &str) -> bool {
    crate::teams::team_of(id).is_some()
}
fn can_edit(id: &str) -> bool {
    !team(id) || crate::teams::can_edit_service(id)
}

/// The service is on the screens: Present is on, and Main shows it or another screen shows it or one of
/// its lanes. With Present off, an NDI output still runs on standby, so running alone says nothing.
fn is_live(state: &Value, id: &str) -> bool {
    let src = format!("op:{id}");
    let lane = format!("lane:{id}#");
    let shows = |v: &Value| v["src"].as_str().is_some_and(|s| s == src || s.starts_with(&lane));
    // Another screen counts only while its output is running (as for updates in ui.rs).
    let running = |c: &Value| state["outputs"].as_array().is_some_and(|o| o.iter().any(|o| o["id"] == c["id"] && o["running"].as_bool() == Some(true)));
    state["output"].as_bool() == Some(true) && (shows(state) || state["channels"].as_array().is_some_and(|c| c.iter().any(|c| shows(c) && running(c))))
}

/// A service that may be changed now, or why not.
fn changeable(ui: &Arc<Ui>, key: &str) -> Result<List, String> {
    let l = find(key)?;
    if !can_edit(&l.id) {
        return Err(format!("You can only view “{}” in the team library, so it can't be changed. A team owner can give you Can edit.", l.label()));
    }
    if is_live(&ui.native_state(), &l.id) {
        return Err(format!("“{}” is on the screens right now, so it can't be changed. Try again after it's off the screens.", l.label()));
    }
    Ok(l)
}

fn item_no(l: &List, a: &Value, key: &str) -> Result<usize, String> {
    let n = number(a, key)?;
    (1..=l.items.len()).contains(&n).then(|| n - 1).ok_or_else(|| format!("“{}” has items 1 to {}; there's no number {n}. get_service shows them.", l.label(), l.items.len()))
}

fn section_key(l: &List, name: &str) -> Result<String, String> {
    l.sections()
        .into_iter()
        .find(|s| s.at.is_some() && s.name.trim().eq_ignore_ascii_case(name.trim()))
        .map(|s| s.key())
        .ok_or_else(|| format!("“{}” has no section called “{name}”. Its sections: {}.", l.label(), l.headings().join(", ")))
}

fn list_services(ui: &Arc<Ui>) -> Value {
    let state = ui.native_state();
    Value::Array(
        crate::oplist::read()
            .iter()
            .filter(|l| l.presentation().is_none())
            .map(|l| json!({
                "id": l.id,
                "name": l.label(),
                "kind": if l.is_service() { "service" } else { "playlist" },
                "date": l.date, "time": l.time,
                "team_library": team(&l.id),
                "can_change": can_edit(&l.id),
                "on_screens_now": is_live(&state, &l.id),
                "items": l.items.iter().filter(|e| !e.is_section()).count(),
            }))
            .collect(),
    )
}

/// What an item is, in words.
fn kind(e: &Entry) -> &'static str {
    let src = e.src.as_str();
    match () {
        _ if e.is_section() => "section",
        _ if src.starts_with("song:") => "song",
        _ if src.starts_with("scripture:") => "passage",
        _ if src.starts_with("trivia:") => "trivia",
        _ if src.starts_with("media:") => "media",
        _ if src.starts_with("qr:") => "QR code",
        _ if src.starts_with("countdown:") => "countdown",
        _ if src.starts_with("file:") && churchshow::doc::is_native_path(Path::new(&src[5..])) => "presentation",
        _ => "other",
    }
}

/// The look an item uses: its own template, if any (a song carries it in its source).
fn item_look(e: &Entry) -> Option<String> {
    if e.is_section() {
        return e.extra.get("template")?.as_str().map(str::to_string);
    }
    match e.src.strip_prefix("song:") {
        Some(j) => serde_json::from_str::<crate::deck::SongSpec>(j).ok()?.template,
        None => e.extra.get("template")?.as_str().map(str::to_string),
    }
}

fn look_name(ui: &Arc<Ui>, path: &str) -> String {
    looks(ui)
        .into_iter()
        .find(|(_, p)| p == path)
        .map(|(n, _)| n)
        .or_else(|| ui.native_is_service_clip(Path::new(path)).then(|| "its own look".to_string()))
        .unwrap_or_else(|| Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
}

fn get_service(ui: &Arc<Ui>, l: &List) -> Out {
    let mut section = String::new();
    let items: Vec<Value> = l
        .items
        .iter()
        .enumerate()
        .map(|(i, e)| {
            if e.is_section() {
                section = e.name.clone();
            }
            let mut v = json!({ "number": i + 1, "name": crate::oplist::item_kind_name(e), "kind": kind(e) });
            if e.is_section() {
                v["for"] = section_for(e.section_kind()).into();
            }
            if !e.is_section() && !section.is_empty() {
                v["section"] = section.clone().into();
            }
            if let Some(look) = item_look(e) {
                v["look"] = look_name(ui, &look).into();
            }
            if let Some(bg) = e.extra.get("background").and_then(Value::as_str) {
                v["background"] = Path::new(bg).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default().into();
            }
            v
        })
        .collect();
    Ok(pretty(&json!({ "id": l.id, "name": l.label(), "date": l.date, "time": l.time, "can_change": can_edit(&l.id), "items": items })))
}

fn get_slides(ui: &Arc<Ui>, a: &Value) -> Out {
    let l = find(text(a, "service")?)?;
    let k = item_no(&l, a, "item")?;
    let e = &l.items[k];
    if e.is_section() {
        return Err("That's a section heading; it has no slides.".into());
    }
    let (_, _, slides) = ui.native_deck(&e.src).map_err(plain)?;
    let rows: Vec<Value> = slides.iter().enumerate().map(|(i, s)| json!({ "slide": i + 1, "group": s.group, "words": s.text })).collect();
    Ok(pretty(&json!({ "item": e.name, "kind": kind(e), "slides": rows })))
}

fn create_service(ui: &Arc<Ui>, a: &Value) -> Out {
    let name = text(a, "name")?.trim();
    let date = a["date"].as_str().filter(|d| !d.is_empty());
    let time = a["time"].as_str().filter(|t| !t.is_empty());
    if let Some(d) = date {
        chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| format!("“{d}” isn't a date like 2026-12-13."))?;
    }
    if let Some(t) = time {
        chrono::NaiveTime::parse_from_str(t, "%H:%M").map_err(|_| format!("“{t}” isn't a time like 10:30."))?;
    }
    let id = ui.native_service_create(name, date, time, crate::oplist::Start::Sections, None, crate::teams::default_team()).map_err(plain)?;
    let place = if team(&id) { "in the team library" } else { "on this computer" };
    Ok(format!("Made the service “{name}” {place}. Its id is {id}."))
}

// ---------------------------------------------------------------- Library

fn song(ui: &Arc<Ui>, key: &str) -> Result<churchshow::library::Song, String> {
    let key = key.trim();
    let found = ui.native_songs(key).map_err(plain)?;
    if let Some(s) = found.iter().find(|s| s.id == key || s.title.eq_ignore_ascii_case(key)) {
        return Ok(s.clone());
    }
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(format!("No song called “{key}” is in the library. search_library finds songs.")),
        many => Err(format!("Several songs match “{key}”: {}. Use the exact title or the id.", many.iter().take(10).map(|s| format!("{} ({})", s.title, s.id)).collect::<Vec<_>>().join(", "))),
    }
}

/// Presentations: (name, src).
fn presentations(ui: &Arc<Ui>) -> Vec<(String, String)> {
    let lib = ui.native_library();
    let mut out = Vec::new();
    for l in lib["libraries"].as_array().into_iter().flatten() {
        for p in l["presentations"].as_array().into_iter().flatten() {
            out.push((p["name"].as_str().unwrap_or_default().to_string(), p["src"].as_str().unwrap_or_default().to_string()));
        }
    }
    out.retain(|(n, s)| !n.is_empty() && s.starts_with("file:"));
    out
}

/// Media files: (name, path, kind).
fn media(ui: &Arc<Ui>) -> Vec<(String, String, String)> {
    let lib = ui.native_library();
    let mut out: Vec<(String, String, String)> = Vec::new();
    for bin in lib["media"].as_array().into_iter().flatten().chain(lib["audio"].as_array().into_iter().flatten()) {
        for m in bin["items"].as_array().into_iter().flatten() {
            let path = m["path"].as_str().unwrap_or_default().to_string();
            if !path.is_empty() && !out.iter().any(|o| o.1 == path) {
                out.push((m["name"].as_str().unwrap_or_default().to_string(), path, m["kind"].as_str().unwrap_or_default().to_string()));
            }
        }
    }
    out
}

/// A media file by its exact name, or the only one whose name contains `what`: (name, path, kind).
fn media_file(ui: &Arc<Ui>, what: &str) -> Result<(String, String, String), String> {
    let all = media(ui);
    let m = all.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(what.trim())).or_else(|| match all.iter().filter(|(n, _, _)| matches(n, what.trim())).collect::<Vec<_>>().as_slice() {
        [one] => Some(*one),
        _ => None,
    });
    m.cloned().ok_or_else(|| format!("No media file called “{what}” is in the library. search_library finds them."))
}

/// A picture or video for a background.
fn background_file(ui: &Arc<Ui>, what: &str) -> Result<(String, String), String> {
    let (name, path, kind) = media_file(ui, what)?;
    match kind.as_str() {
        "image" | "video" => Ok((name, path)),
        k => Err(format!("“{name}” is {}; a background must be a picture or video.", if k == "audio" { "audio" } else { "a PDF" })),
    }
}

/// Your own media folders: (id, name). "media" is the Library's own folder.
fn media_folders(ui: &Arc<Ui>) -> Vec<(String, String)> {
    ui.native_library()["media"].as_array().into_iter().flatten()
        .filter_map(|b| Some((b["id"].as_str()?.to_string(), b["name"].as_str()?.to_string())))
        .filter(|(id, name)| id != "media" && !name.is_empty())
        .collect()
}

/// A file on this computer into the Media library.
fn add_media(ui: &Arc<Ui>, a: &Value) -> Out {
    let raw = text(a, "file")?.trim();
    let file = match raw.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(|h| Path::new(&h).join(rest)).unwrap_or_else(|| raw.into()),
        None => raw.into(),
    };
    if !file.is_absolute() {
        return Err(format!("“{raw}” isn't a full path. Give the whole path, like /Users/me/Pictures/Advent.jpg."));
    }
    let wanted = a["folder"].as_str().map(str::trim).filter(|f| !f.is_empty());
    let (folder, folder_name) = match wanted {
        None => ("media".to_string(), None),
        // The Library's own folders sort files by type: a file asked for there goes in the Library's folder.
        Some(f) if crate::ui::BUILT_IN_FOLDERS.iter().any(|b| b.eq_ignore_ascii_case(f)) => ("media".to_string(), None),
        Some(f) => {
            let all = media_folders(ui);
            let found = all.iter().find(|(_, n)| n.eq_ignore_ascii_case(f));
            match found {
                Some((id, n)) => (id.clone(), Some(n.clone())),
                None if all.is_empty() => return Err(format!("There's no media folder called “{f}”. create_folder makes one.")),
                None => return Err(format!("There's no media folder called “{f}”. The folders are: {}. create_folder makes a new one.", all.iter().map(|(_, n)| format!("“{n}”")).collect::<Vec<_>>().join(", "))),
            }
        }
    };
    let (kind, dest) = ui.native_add_media_file(&file, &folder).map_err(plain)?;
    let name = dest.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let place = match (kind.as_str(), folder_name) {
        ("audio", _) => "Audio".to_string(),
        (_, Some(n)) => format!("the media folder “{n}”"),
        (_, None) => "the Media library".to_string(),
    };
    Ok(format!("Added “{name}” to {place}. Use the name “{name}” with add_item or the background tools."))
}

fn matches(name: &str, q: &str) -> bool {
    q.is_empty() || name.to_lowercase().contains(&q.to_lowercase())
}

fn search_library(ui: &Arc<Ui>, a: &Value) -> Out {
    let q = a["query"].as_str().unwrap_or_default().trim();
    let k = a["kind"].as_str().unwrap_or("any");
    let mut out = json!({});
    if matches!(k, "song" | "any") {
        out["songs"] = ui.native_songs(q).map_err(plain)?.iter().take(100).map(|s| json!({ "id": s.id, "title": s.title, "author": s.author })).collect();
    }
    if matches!(k, "presentation" | "any") {
        out["presentations"] = presentations(ui).into_iter().filter(|(n, _)| matches(n, q)).take(100).map(|(n, _)| Value::from(n)).collect();
    }
    if matches!(k, "media" | "any") {
        out["media"] = media(ui).into_iter().filter(|(n, _, _)| matches(n, q)).take(100).map(|(n, _, kind)| json!({ "name": n, "kind": kind })).collect();
        out["media_folders"] = media_folders(ui).into_iter().map(|(_, n)| Value::from(n)).collect();
    }
    Ok(pretty(&out))
}

pub(super) fn default_bible(ui: &Arc<Ui>) -> Option<String> {
    let prefs = ui.native_scripture_prefs();
    let chosen: Option<String> = prefs.get("op.sc.bible").and_then(|v| v.as_str()).and_then(|v| serde_json::from_str(v).ok());
    let bibles = ui.native_bibles();
    chosen.and_then(|c| bibles.iter().find(|b| b.0.eq_ignore_ascii_case(&c)).map(|b| b.0.clone())).or_else(|| bibles.first().map(|b| b.0.clone()))
}

fn bible(ui: &Arc<Ui>, a: &Value) -> Result<String, String> {
    match a["bible"].as_str().filter(|b| !b.trim().is_empty()) {
        Some(b) => ui.native_bibles().into_iter().find(|x| x.0.eq_ignore_ascii_case(b.trim())).map(|x| x.0).ok_or_else(|| format!("There's no Bible “{b}” on this computer. list_looks shows them.")),
        None => default_bible(ui).ok_or_else(|| "There's no Bible on this computer yet. Add one in Scripture first.".to_string()),
    }
}

fn bible_lookup(ui: &Arc<Ui>, a: &Value) -> Out {
    let abbrev = bible(ui, a)?;
    let v = ui.native_bible_lookup(&abbrev, text(a, "reference")?).map_err(plain)?;
    let verses: Vec<String> = v["rows"].as_array().into_iter().flatten().map(|r| format!("{} {}:{} {}", r[0].as_str().unwrap_or_default(), r[1], r[2], r[3].as_str().unwrap_or_default())).collect();
    Ok(format!("{} ({abbrev})\n{}", v["label"].as_str().unwrap_or_default(), verses.join("\n")))
}

/// The looks: (name, path).
fn looks(ui: &Arc<Ui>) -> Vec<(String, String)> {
    ui.native_styles().into_iter().map(|(n, p)| (n.trim_start_matches("Template: ").to_string(), p)).collect()
}

fn look_path(ui: &Arc<Ui>, name: &str) -> Result<String, String> {
    let all = looks(ui);
    all.iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        .map(|(_, p)| p.clone())
        .ok_or_else(|| format!("There's no look called “{name}”. The looks: {}.", all.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(", ")))
}

fn live(ui: &Arc<Ui>) -> Value {
    // Only what's shown: the state also holds the Remote's PIN, which stays in the app.
    let s = ui.native_state();
    let service = s["src"].as_str().and_then(|src| src.strip_prefix("op:")).and_then(crate::oplist::find).map(|l| l.label());
    let item = s["item"].as_u64().and_then(|i| s["items"].get(i as usize)).and_then(|v| v.as_str()).map(str::to_string);
    let words = s["src"].as_str().filter(|src| !src.is_empty()).and_then(|src| {
        let (_, _, slides) = ui.native_deck(src).ok()?;
        Some(slides.get(s["shown"].as_u64()? as usize)?.text.clone())
    });
    json!({
        "screens_on": s["output"].as_bool() == Some(true),
        "showing": s["title"], "service": service, "item": item,
        "slide": s["at"].as_u64().map(|n| n + 1), "slides": s["count"],
        "words": if s["cleared"].as_bool() == Some(true) { None } else { words },
        "words_cleared": s["cleared"], "black": s["black"],
        "media": s["media"]["name"], "audio": s["audio"],
    })
}

// ---------------------------------------------------------------- Changes

/// A passage as a show source, shown the way Settings → Scripture says: (its name, the source).
pub(super) fn passage_src(ui: &Arc<Ui>, abbrev: &str, what: &str) -> Result<(String, String), String> {
    let found = ui.native_bible_lookup(abbrev, what).map_err(plain)?;
    let label = found["label"].as_str().unwrap_or(what).to_string();
    let (o, style) = super::settings::verse_choices(ui);
    let spec = json!({
        "bible": abbrev, "reference": what,
        "options": { "per_slide": o.per_slide, "numbers": o.numbers, "reference": o.reference, "version": o.version },
        "template": style,
    });
    let name = if o.reference && o.version { format!("{label} ({abbrev})") } else { label };
    Ok((name, format!("scripture:{spec}")))
}

pub(super) fn song_src(ui: &Arc<Ui>, song: churchshow::library::Song) -> Result<String, String> {
    let template = ui.native_pref("lyrics_style").filter(|s| !s.is_empty());
    let lines = ui.native_pref("lyrics_lines").and_then(|l| l.parse().ok()).filter(|l| [2, 3, 4, 6].contains(l)).unwrap_or(4);
    serde_json::to_string(&crate::deck::SongSpec { song, template, lines, parts: Vec::new() }).map(|j| format!("song:{j}")).map_err(|e| e.to_string())
}

fn add_item(ui: &Arc<Ui>, a: &Value) -> Out {
    let l = changeable(ui, text(a, "service")?)?;
    let what = text(a, "what")?.trim();
    let (name, src) = match text(a, "kind")? {
        "song" => {
            let s = song(ui, what)?;
            (s.title.clone(), song_src(ui, s)?)
        }
        "passage" => passage_src(ui, &bible(ui, a)?, what)?,
        "presentation" => {
            let all = presentations(ui);
            let p = all.iter().find(|(n, _)| n.eq_ignore_ascii_case(what)).or_else(|| match all.iter().filter(|(n, _)| matches(n, what)).collect::<Vec<_>>().as_slice() {
                [one] => Some(*one),
                _ => None,
            });
            p.cloned().ok_or_else(|| format!("No presentation called “{what}” is in the library. search_library finds them."))?
        }
        "media" => {
            let (n, path, _) = media_file(ui, what)?;
            (n, format!("media:{path}"))
        }
        other => return Err(format!("“{other}” isn't a kind of item. Use song, passage, presentation or media.")),
    };
    if a.get("position").is_some_and(|p| !p.is_null()) {
        let at = number(a, "position")?;
        anyhow_ok(ui.native_service_change(&l.id, |l| {
            for (name, src) in crate::deck::split_passages(&name, &src) {
                let at = (at.max(1) - 1).min(l.items.len());
                l.items.insert(at, Entry::new(&name, &src));
            }
            Ok(())
        }))?;
    } else {
        let key = match a["section"].as_str().filter(|s| !s.trim().is_empty()) {
            Some(s) => format!("{}#{}", l.id, section_key(&l, s)?),
            None => l.id.clone(),
        };
        anyhow_ok(ui.native_playlist_add(&key, &name, &src))?;
    }
    let now = find(&l.id)?;
    Ok(format!("Added “{name}” to {}“{}”.{}", landed(&l, &now).map(|s| format!("the section “{}” of ", s.name)).unwrap_or_default(), l.label(),
        landed(&l, &now).map(|s| misplaced(text(a, "kind").unwrap_or_default(), s.kind)).unwrap_or_default()))
}

/// The section a new item went into: where `now` first differs from `before`.
fn landed(before: &List, now: &List) -> Option<crate::oplist::Section> {
    let at = (0..now.items.len()).find(|&i| before.items.get(i) != Some(&now.items[i]))?;
    now.sections().into_iter().find(|s| s.at.is_some() && s.items.contains(&at))
}

/// A note when an item went into a section meant for something else.
fn misplaced(kind: &str, section: crate::oplist::SectionKind) -> String {
    use crate::oplist::SectionKind::{Message, Worship};
    match (kind, section) {
        ("passage", Worship) => " That section is for songs; readings usually go in Message. move_item can move it.".into(),
        ("song", Message) => " That section is for readings and the sermon; songs usually go in Worship. move_item can move it.".into(),
        _ => String::new(),
    }
}

/// What a kind of section holds, in get_service.
fn section_for(kind: crate::oplist::SectionKind) -> &'static str {
    use crate::oplist::SectionKind::*;
    match kind {
        Worship => "songs",
        Message => "Bible readings and the sermon",
        Announcements => "announcements",
        Loop => "slides that go round before or after the service",
        Other => "anything",
    }
}

fn set_item_look(ui: &Arc<Ui>, a: &Value) -> Out {
    let l = changeable(ui, text(a, "service")?)?;
    let k = item_no(&l, a, "item")?;
    let e = l.items[k].clone();
    if !l.is_service() {
        return Err("Looks are for items in a service, not a playlist.".into());
    }
    let is_song = e.src.starts_with("song:");
    if !is_song && kind(&e) != "presentation" {
        return Err(format!("“{}” is a {}; only songs and presentations have a look of their own. set_section_look sets the look of a whole section.", e.name, kind(&e)));
    }
    let look = text(a, "look")?.trim();
    let (path, said) = if look.eq_ignore_ascii_case("default") {
        let default = if is_song { ui.native_pref("lyrics_style").filter(|s| !s.is_empty()) } else { None };
        (default, "the default look".to_string())
    } else if look.eq_ignore_ascii_case("own") {
        let p = match item_look(&e).filter(|t| ui.native_is_service_clip(Path::new(t)) && !crate::teams::is_cache_path(Path::new(t))) {
            Some(own) => own,
            None => ui.native_look_of(&e.src, &e.name, 0).map_err(plain)?.display().to_string(),
        };
        (Some(p), "its own look (style it in Church Show: right-click the item, Edit Look…)".to_string())
    } else {
        (Some(look_path(ui, look)?), format!("the look “{look}”"))
    };
    let saved = if let Some(j) = e.src.strip_prefix("song:") {
        let mut spec: crate::deck::SongSpec = serde_json::from_str(j).map_err(|_| "This song item can't be read. Remove it and add the song again.".to_string())?;
        spec.template = path.clone();
        let json = serde_json::to_string(&spec).map_err(|e| e.to_string())?;
        ui.native_playlist_change("update", json!({ "playlist": l.id, "index": k, "name": e.name, "src": format!("song:{json}") }))
    } else {
        ui.native_service_change(&l.id, |l| l.set_item_template(k, path.as_deref()))
    };
    saved.map_err(plain)?;
    ui.invalidate(&format!("op:{}", l.id));
    Ok(format!("“{}” in “{}” now uses {said}.", e.name, l.label()))
}

fn set_slide_text(ui: &Arc<Ui>, a: &Value) -> Out {
    let l = changeable(ui, text(a, "service")?)?;
    let k = item_no(&l, a, "item")?;
    let e = l.items[k].clone();
    let n = number(a, "slide")?;
    let words = a["text"].as_str().ok_or("Give the new words as text.")?.replace("\r\n", "\n");
    if kind(&e) == "song" {
        return Err("Song words come from the song in the library: use update_song (it changes the song in every service that uses it).".into());
    }
    let (src, note) = slide_copy(ui, &l, k, &e)?;
    let (_, _, slides) = ui.native_deck(&src).map_err(plain)?;
    let slide = slides.get(n.max(1) - 1).ok_or_else(|| format!("“{}” has slides 1 to {}; there's no slide {n}.", e.name, slides.len()))?;
    let path = src.strip_prefix("file:").ok_or("This item can't be changed slide by slide.")?;
    ui.native_set_slide_text(path, &slide.uuid, &words).map_err(|e| format!("Can't change slide {n}: {}", plain(e)))?;
    ui.invalidate(&format!("op:{}", l.id));
    Ok(format!("Changed the words on slide {n} of “{}” in “{}”.{note}", e.name, l.label()))
}

/// The presentation file to change one slide of item `k`, and a note for the answer. In a service
/// it's the service's own copy (like Edit Slide Without Showing); in a plain playlist a presentation
/// is changed where it is, like Edit there.
fn slide_copy(ui: &Arc<Ui>, l: &List, k: usize, e: &Entry) -> Result<(String, &'static str), String> {
    match kind(e) {
        "song" => return Err("A song's slides come from the song in the library and can't be changed one by one. set_item_background puts a background behind all of them.".into()),
        "presentation" | "passage" => {}
        k => return Err(format!("“{}” is a {k}; it has no slides to change one by one.", e.name)),
    }
    Ok(if l.is_service() {
        let (clip, new) = super::service_clips::clip_for(ui, &e.src, &e.name).map_err(plain)?;
        if clip != e.src {
            ui.native_playlist_change("update", json!({ "playlist": l.id, "index": k, "name": e.name, "src": clip })).map_err(plain)?;
        }
        (clip, if new { " This service now has its own copy; the original doesn't change." } else { "" })
    } else if kind(e) == "presentation" {
        (e.src.clone(), " This changed the presentation itself, everywhere it's used.")
    } else {
        return Err("In a playlist a Bible passage can't be changed slide by slide. Put it in a service, or change the reference.".into());
    })
}

fn set_item_background(ui: &Arc<Ui>, a: &Value) -> Out {
    let l = changeable(ui, text(a, "service")?)?;
    let k = item_no(&l, a, "item")?;
    let e = l.items[k].clone();
    match kind(&e) {
        "song" | "passage" | "presentation" => {}
        k => return Err(format!("“{}” is {}; only songs, Bible passages and presentations have slides to put a background behind.", e.name, if k == "media" { "a picture or video itself".to_string() } else { format!("a {k}") })),
    }
    let bg = text(a, "background")?;
    let (path, said) = if bg.trim().eq_ignore_ascii_case("none") {
        (None, format!("“{}” in “{}” no longer has a background.", e.name, l.label()))
    } else {
        let (name, path) = background_file(ui, bg)?;
        (Some(path), format!("“{name}” is now the background of “{}” in “{}”.", e.name, l.label()))
    };
    anyhow_ok(ui.native_service_change(&l.id, |l| l.set_item_background(k, path.as_deref())))?;
    ui.invalidate(&format!("op:{}", l.id));
    Ok(said)
}

fn set_slide_background(ui: &Arc<Ui>, a: &Value) -> Out {
    let l = changeable(ui, text(a, "service")?)?;
    let k = item_no(&l, a, "item")?;
    let e = l.items[k].clone();
    let n = number(a, "slide")?;
    let (name, media) = background_file(ui, text(a, "background")?)?;
    let (src, note) = slide_copy(ui, &l, k, &e)?;
    let (_, _, slides) = ui.native_deck(&src).map_err(plain)?;
    let slide = slides.get(n.max(1) - 1).ok_or_else(|| format!("“{}” has slides 1 to {}; there's no slide {n}.", e.name, slides.len()))?;
    let path = src.strip_prefix("file:").ok_or("This item can't be changed slide by slide.")?;
    ui.native_pres_media_at(path, &media, Some(&slide.uuid)).map_err(|e| format!("Can't change slide {n}: {}", plain(e)))?;
    ui.invalidate(&format!("op:{}", l.id));
    Ok(format!("“{name}” is now behind slide {n} of “{}” in “{}”.{note}", e.name, l.label()))
}

/// Copies the song fields the assistant gave onto `s`, as long as Lyrics allows (too long: said, not cut).
fn song_fields(s: &mut churchshow::library::Song, a: &Value) -> Result<(), String> {
    for (key, field, most) in [("title", &mut s.title, 200), ("author", &mut s.author, 200), ("ccli", &mut s.ccli, 40), ("copyright", &mut s.copyright, 300), ("order", &mut s.order, 300)] {
        if let Some(v) = a[key].as_str() {
            if v.trim().chars().count() > most {
                return Err(format!("The {key} can be at most {most} letters."));
            }
            *field = v.trim().to_string();
        }
    }
    if let Some(words) = a["lyrics"].as_str() {
        s.lyrics = words.replace("\r\n", "\n");
    }
    if s.title.is_empty() {
        return Err("A song needs a title.".into());
    }
    Ok(())
}

fn update_song(ui: &Arc<Ui>, a: &Value) -> Out {
    let mut s = song(ui, text(a, "song")?)?;
    let old = s.title.clone();
    song_fields(&mut s, a)?;
    ui.native_song_save(&s).map_err(plain)?;
    // Services show the song as it is now.
    ui.invalidate("op:");
    Ok(format!("Saved the song “{old}”. Every service that uses it shows the change."))
}

/// A new library song, saved the way Lyrics → New song saves one (empty id).
fn create_song(ui: &Arc<Ui>, a: &Value) -> Out {
    let mut s = churchshow::library::Song::default();
    song_fields(&mut s, a)?;
    if let Some(same) = ui.native_all_songs().map_err(plain)?.into_iter().find(|o| same_title(&o.title, &s.title)) {
        return Err(format!("A song called “{}” is already in the library. Use update_song to change it.", same.title));
    }
    ui.native_song_save(&s).map_err(plain)?;
    Ok(format!("Added the song “{}” to the library.", s.title))
}

fn same_title(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_live_on_main_only_while_presenting_or_when_a_screen_plays_its_lane() {
        let s = json!({ "src": "op:abc", "output": false, "channels": [] });
        assert!(!is_live(&s, "abc"));
        let s = json!({ "src": "op:abc", "output": true, "channels": [] });
        assert!(is_live(&s, "abc"));
        assert!(!is_live(&s, "ab"));
        let s = json!({ "src": "", "output": true, "channels": [{ "id": "foyer", "src": "lane:abc#2@foyer" }], "outputs": [{ "id": "foyer", "running": true }] });
        assert!(is_live(&s, "abc"));
        assert!(!is_live(&s, "xyz"));
        // A screen whose output is off still remembers the service: that isn't on the screens.
        let s = json!({ "src": "op:abc", "output": false, "channels": [{ "id": "stream", "src": "op:abc" }], "outputs": [{ "id": "stream", "running": false }] });
        assert!(!is_live(&s, "abc"));
        // NDI stays connected on standby after Present is turned off.
        let mut s = json!({ "src": "op:abc", "output": false, "channels": [{ "id": "stream", "src": "op:abc" }], "outputs": [{ "id": "stream", "running": true }] });
        assert!(!is_live(&s, "abc"));
        s["output"] = true.into();
        assert!(is_live(&s, "abc"));
    }

    #[test]
    fn items_say_what_they_are() {
        assert_eq!(kind(&Entry::new("A", "song:{}")), "song");
        assert_eq!(kind(&Entry::new("John 3:16", "scripture:{}")), "passage");
        assert_eq!(kind(&Entry::new("Deck", "file:/x/Deck.bcog")), "presentation");
        assert_eq!(kind(&Entry::new("Old", "file:/x/Old.pro")), "other");
        assert_eq!(kind(&Entry::new("Bg", "media:/x/bg.jpg")), "media");
        assert_eq!(kind(&crate::oplist::section("Worship")), "section");
    }

    #[test]
    fn new_songs_need_a_title_that_fits() {
        let mut s = churchshow::library::Song::default();
        assert_eq!(song_fields(&mut s, &json!({ "title": "  " })), Err("A song needs a title.".to_string()));
        assert!(song_fields(&mut s, &json!({ "title": "x".repeat(201) })).is_err());
        song_fields(&mut s, &json!({ "title": " Break Every Chain ", "lyrics": "Verse 1\r\nA\r\n" })).unwrap();
        assert_eq!((s.title.as_str(), s.lyrics.as_str(), s.id.as_str()), ("Break Every Chain", "Verse 1\nA\n", ""));
        assert!(same_title("break every chain ", "Break Every Chain"));
        assert!(!same_title("Break Every Chain (Live)", "Break Every Chain"));
    }

    #[test]
    fn an_add_reports_the_section_it_went_into() {
        let before = List { items: vec![crate::oplist::section("Worship"), Entry::new("A", "song:{}"), crate::oplist::section("Message")], ..Default::default() };
        let mut now = before.clone();
        now.items.insert(1, Entry::new("John 1:1", "scripture:{}"));
        assert_eq!(landed(&before, &now).map(|s| s.name), Some("Worship".to_string()));
        now.items.push(Entry::new("Luke 2:1", "scripture:{}"));
        let before = now.clone();
        now.items.push(Entry::new("Luke 2:2", "scripture:{}"));
        assert_eq!(landed(&before, &now).map(|s| s.name), Some("Message".to_string()));
        assert!(misplaced("passage", crate::oplist::SectionKind::Worship).contains("Message"));
        assert!(misplaced("passage", crate::oplist::SectionKind::Message).is_empty());
        assert!(misplaced("song", crate::oplist::SectionKind::Other).is_empty());
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(plain(anyhow::anyhow!("that playlist isn't there any more")), "That playlist isn't there any more.");
        assert_eq!(plain(anyhow::anyhow!("Done!")), "Done!");
    }
}
