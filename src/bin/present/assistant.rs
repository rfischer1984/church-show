//! AI assistant connection (MCP), for Claude and ChatGPT (Codex). `present --mcp` is a small helper the assistant starts: it speaks MCP
//! (JSON-RPC, one message a line) on stdin/stdout and passes each tool call to the Church Show
//! that is open on this computer. The open app listens on 127.0.0.1 only, on a port it picks, and
//! writes the port and a random key to `assistant-access.json` in its settings folder (readable by
//! this user only). The app does the work (`native/assistant.rs`), so team services sync as usual.
//!
//! Settings → Advanced → AI assistants: nothing works until "Let AI assistants see and change services"
//! is on; the run-the-show tools also need "Let them run the show".

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What a tool needs switched on in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Reads only.
    Read,
    /// Changes services, slides or songs.
    Change,
    /// Puts things on the screens.
    Run,
}

/// One tool: name, what it needs, description, input schema.
pub struct Tool {
    pub name: &'static str,
    pub need: Need,
    pub about: &'static str,
    pub input: fn() -> Value,
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required })
}
fn none() -> Value {
    obj(json!({}), &[])
}
const SERVICE: &str = "The service or playlist: its id from list_services, or its exact name.";
const ITEM: &str = "The item's number from get_service (section headings are numbered too).";

pub const TOOLS: &[Tool] = &[
    Tool { name: "list_services", need: Need::Read, about: "Lists the services and playlists: id, name, date, team, whether you can change it and whether it's on screen now.", input: none },
    Tool {
        name: "get_service",
        need: Need::Read,
        about: "A service's items in order, numbered, with their section, kind (song, passage, presentation, media, …) and look.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE } }), &["service"]),
    },
    Tool {
        name: "get_slides",
        need: Need::Read,
        about: "The slides of one item in a service: number, group (Verse 1, Chorus, …) and words.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "item": { "type": "integer", "description": ITEM } }), &["service", "item"]),
    },
    Tool {
        name: "search_library",
        need: Need::Read,
        about: "Finds songs, presentations and media files in the library by name (empty query lists them). With kind media or any it also lists the media folders.",
        input: || obj(json!({ "query": { "type": "string" }, "kind": { "type": "string", "enum": ["song", "presentation", "media", "any"] } }), &[]),
    },
    Tool { name: "get_song", need: Need::Read, about: "A library song: title, author, CCLI, words and order.", input: || obj(json!({ "song": { "type": "string", "description": "Song id or exact title." } }), &["song"]) },
    Tool {
        name: "bible_lookup",
        need: Need::Read,
        about: "The verses for a reference like \"John 3:16-18\" in one of the Bibles on this computer.",
        input: || obj(json!({ "reference": { "type": "string" }, "bible": { "type": "string", "description": "Abbreviation (KJV, …). Default: the one Scripture uses." } }), &["reference"]),
    },
    Tool { name: "list_looks", need: Need::Read, about: "The looks (templates) that items and sections can use, and the Bibles on this computer.", input: none },
    Tool { name: "get_live", need: Need::Read, about: "What's on the screens now: the service, item and slide, and whether the screens are on.", input: none },
    Tool {
        name: "create_service",
        need: Need::Change,
        about: "Makes a new service with the usual sections. With a date it goes where new dated services go (the team library, if one is chosen).",
        input: || obj(json!({ "name": { "type": "string" }, "date": { "type": "string", "description": "YYYY-MM-DD" }, "time": { "type": "string", "description": "HH:MM" } }), &["name"]),
    },
    Tool { name: "rename_service", need: Need::Change, about: "Renames a service or playlist.", input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "name": { "type": "string" } }), &["service", "name"]) },
    Tool {
        name: "add_item",
        need: Need::Change,
        about: "Adds a song, Bible passage, presentation or media file to a service. Leave out section and position unless the user names a place: Church Show then puts it where the church keeps that kind (songs in Worship, passages in Message). The answer says which section it went into. A picture or video added just before a song or passage works as its background: clicked, it stays up and the next slides' words show over it.",
        input: || obj(json!({
            "service": { "type": "string", "description": SERVICE },
            "kind": { "type": "string", "enum": ["song", "passage", "presentation", "media"] },
            "what": { "type": "string", "description": "Song title or id, Bible reference, presentation name, or media file name." },
            "bible": { "type": "string", "description": "For a passage: Bible abbreviation. Default: the one Scripture uses." },
            "section": { "type": "string", "description": "Section heading name to add it to." },
            "position": { "type": "integer", "description": "Item number to insert before (instead of a section)." }
        }), &["service", "kind", "what"]),
    },
    Tool {
        name: "move_item",
        need: Need::Change,
        about: "Moves an item (or a section heading) to another place in the same service.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "item": { "type": "integer", "description": ITEM }, "to": { "type": "integer", "description": "The item number it should have afterwards." } }), &["service", "item", "to"]),
    },
    Tool { name: "remove_item", need: Need::Change, about: "Takes an item out of a service (the song or presentation stays in the library). Section headings aren't items: remove_section takes those out.", input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "item": { "type": "integer", "description": ITEM } }), &["service", "item"]) },
    Tool {
        name: "remove_section",
        need: Need::Change,
        about: "Takes a section heading out of a service. Its items stay and join the section above. Only when the user asks to remove that section.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "section": { "type": "string", "description": "Section heading name." } }), &["service", "section"]),
    },
    Tool {
        name: "add_section",
        need: Need::Change,
        about: "Adds a section heading (Worship, Message, …) to a service, at the end or after another section.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "name": { "type": "string" }, "after": { "type": "string", "description": "Name of the section it goes after." } }), &["service", "name"]),
    },
    Tool {
        name: "rename_section",
        need: Need::Change,
        about: "Renames a section heading.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "section": { "type": "string" }, "name": { "type": "string" } }), &["service", "section", "name"]),
    },
    Tool {
        name: "set_section_look",
        need: Need::Change,
        about: "Sets the look every item in a section is shown in (a name from list_looks), or \"none\" for the slides' own look.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "section": { "type": "string" }, "look": { "type": "string" } }), &["service", "section", "look"]),
    },
    Tool {
        name: "set_item_look",
        need: Need::Change,
        about: "Sets the look of a song or presentation in a service: a name from list_looks, \"default\" (Use Default Look), or \"own\" (Edit Look…: makes this item's own look slide, which you can then style in Church Show).",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "item": { "type": "integer", "description": ITEM }, "look": { "type": "string" } }), &["service", "item", "look"]),
    },
    Tool {
        name: "set_slide_text",
        need: Need::Change,
        about: "Changes the words on one slide of a presentation or Bible passage. In a service this changes the service's own copy; the library presentation and the Bible stay as they are. Song words come from the song: use update_song.",
        input: || obj(json!({
            "service": { "type": "string", "description": SERVICE },
            "item": { "type": "integer", "description": ITEM },
            "slide": { "type": "integer", "description": "Slide number from get_slides." },
            "text": { "type": "string", "description": "The new words; a line break starts a new line." }
        }), &["service", "item", "slide", "text"]),
    },
    Tool {
        name: "set_item_background",
        need: Need::Change,
        about: "Puts a picture or video behind every slide of a song, Bible passage or presentation in a service (Set Background… on the item); slides with a picture or video of their own keep it. \"none\" takes the background off. Pictures and videos: search_library with kind media.",
        input: || obj(json!({
            "service": { "type": "string", "description": SERVICE },
            "item": { "type": "integer", "description": ITEM },
            "background": { "type": "string", "description": "A picture or video name from search_library, or \"none\"." }
        }), &["service", "item", "background"]),
    },
    Tool {
        name: "set_slide_background",
        need: Need::Change,
        about: "Puts a picture or video behind one slide of a presentation or Bible passage; its words stay on top. In a service this changes the service's own copy; the library presentation stays as it is. For every slide of an item use set_item_background.",
        input: || obj(json!({
            "service": { "type": "string", "description": SERVICE },
            "item": { "type": "integer", "description": ITEM },
            "slide": { "type": "integer", "description": "Slide number from get_slides." },
            "background": { "type": "string", "description": "A picture or video name from search_library." }
        }), &["service", "item", "slide", "background"]),
    },
    Tool {
        name: "update_song",
        need: Need::Change,
        about: "Changes a library song. This changes it in every service that uses it. Words: a line with only a section name (Verse 1, Chorus) starts a section; a blank line starts a new slide.",
        input: || obj(json!({
            "song": { "type": "string", "description": "Song id or exact title." },
            "title": { "type": "string" }, "author": { "type": "string" }, "ccli": { "type": "string" }, "copyright": { "type": "string" },
            "lyrics": { "type": "string" },
            "order": { "type": "string", "description": "Order sections are sung in, like \"V1 C V2 C B C\"." }
        }), &["song"]),
    },
    Tool {
        name: "create_song",
        need: Need::Change,
        about: "Adds a new song to the library (Lyrics). Refuses a title that is already there: use update_song to change that song. Words: a line with only a section name (Verse 1, Chorus) starts a section; a blank line starts a new slide.",
        input: || obj(json!({
            "title": { "type": "string" }, "author": { "type": "string" }, "ccli": { "type": "string" }, "copyright": { "type": "string" },
            "lyrics": { "type": "string" },
            "order": { "type": "string", "description": "Order sections are sung in, like \"V1 C V2 C B C\"." }
        }), &["title"]),
    },
    Tool {
        name: "add_media",
        need: Need::Change,
        about: "Adds a picture, video, PDF or audio file on this computer to the Media library (like Import in Media), so add_item and the background tools can use it. Pictures, videos and PDFs go in the folder you name, or in the Library's own folder; audio goes in Audio.",
        input: || obj(json!({
            "file": { "type": "string", "description": "The file's full path on this computer, like /Users/me/Pictures/Advent.jpg." },
            "folder": { "type": "string", "description": "A media folder's name from search_library's media_folders. Leave it out for the Library's own folder." }
        }), &["file"]),
    },
    Tool {
        name: "create_folder",
        need: Need::Change,
        about: "Makes a new folder in the Media library (like New Folder in Media). add_media puts files in it.",
        input: || obj(json!({ "name": { "type": "string", "description": "1 to 80 characters; not the name of a folder that's already there." } }), &["name"]),
    },
    Tool {
        name: "show_item",
        need: Need::Run,
        about: "Puts an item of a service on the screens (its first slide). Turns nothing on: the screens show it only if Present is on.",
        input: || obj(json!({ "service": { "type": "string", "description": SERVICE }, "item": { "type": "integer", "description": ITEM } }), &["service", "item"]),
    },
    Tool { name: "next_slide", need: Need::Run, about: "Goes to the next slide on the screens.", input: none },
    Tool { name: "previous_slide", need: Need::Run, about: "Goes to the previous slide on the screens.", input: none },
    Tool {
        name: "clear",
        need: Need::Run,
        about: "Clears the screens: \"slide\" (the words), \"media\" (picture or video), \"audio\", or \"all\".",
        input: || obj(json!({ "what": { "type": "string", "enum": ["slide", "media", "audio", "all"] } }), &["what"]),
    },
];

pub fn tool(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

const INSTRUCTIONS: &str = "Church Show is the church's presentation app. These tools read and change its services (lists of \
songs, Bible passages, presentations and media, under section headings). Item numbers come from get_service and change when \
items are added, moved or removed: read the service again after a change. Each section heading in get_service says what \
the section is \"for\": put songs in Worship and Bible readings in Message unless the user asks otherwise, and keep the \
church's sections (clearing a service means taking out its items, not its headings). For a background behind the words, \
use set_item_background (one item), set_slide_background (one slide), or add the picture or video as its own item just \
before the slides it goes under. add_media brings a picture or video from this computer into the library first, and \
create_folder makes a media folder for it. The service on the screens can't be \
changed. Team services can be changed only where the user can edit them.";

/// Where the open app says how to reach it.
pub fn access_path() -> PathBuf {
    churchshow::platform::app_dir().join("assistant-access.json")
}

// ---------------------------------------------------------------- In the app

/// What the app does with one tool call: Ok(text) or Err(plain reason).
pub type Handler = dyn Fn(&str, &Value) -> Result<String, String> + Send + Sync;

/// Starts listening on 127.0.0.1 and writes the access file. Calls run one at a time.
pub fn listen(handler: Box<Handler>) -> anyhow::Result<()> {
    listen_at(&access_path(), handler).map(|_| ())
}

fn listen_at(file: &Path, handler: Box<Handler>) -> anyhow::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let key = crate::remote::random_hex(32);
    write_private(file, &serde_json::to_vec(&json!({ "port": port, "key": key }))?)?;
    std::thread::Builder::new().name("assistant".into()).spawn(move || {
        for conn in listener.incoming().flatten() {
            if let Err(e) = serve_one(conn, &key, &*handler) {
                eprintln!("assistant: {e}");
            }
        }
    })?;
    Ok(port)
}

/// Writes a file only this user can read (the key in it lets a program change services).
pub(crate) fn write_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(bytes)?;
    std::fs::rename(&tmp, file)
}

pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn serve_one(conn: TcpStream, key: &str, handler: &Handler) -> anyhow::Result<()> {
    anyhow::ensure!(conn.peer_addr()?.ip().is_loopback(), "not from this computer");
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new((&conn).take(4 << 20)).read_line(&mut line)?;
    let req: Value = serde_json::from_str(&line)?;
    let reply = if !same(req["key"].as_str().unwrap_or_default().as_bytes(), key.as_bytes()) {
        json!({ "error": true, "text": "Church Show didn't recognize this helper. Close the assistant and open it again." })
    } else {
        match handler(req["tool"].as_str().unwrap_or_default(), &req["args"]) {
            Ok(text) => json!({ "error": false, "text": text }),
            Err(text) => json!({ "error": true, "text": text }),
        }
    };
    let mut out = serde_json::to_vec(&reply)?;
    out.push(b'\n');
    (&conn).write_all(&out)?;
    Ok(())
}

// ---------------------------------------------------------------- The helper (`present --mcp`)

/// Runs the MCP helper on stdin/stdout until the assistant closes it.
pub fn run_helper() -> anyhow::Result<()> {
    let file = access_path();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = answer(&line, &|tool, args| call_app(&file, tool, args)) {
            writeln!(stdout, "{reply}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

/// One tool call, passed to the open app.
fn call_app(file: &Path, tool: &str, args: &Value) -> (bool, String) {
    const NOT_OPEN: &str = "Church Show isn't open on this computer. Open it, then try again.";
    let Ok(access) = std::fs::read(file).map_err(|_| ()).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| ())) else {
        return (true, NOT_OPEN.into());
    };
    let (Some(port), Some(key)) = (access["port"].as_u64(), access["key"].as_str()) else { return (true, NOT_OPEN.into()) };
    let go = || -> std::io::Result<Value> {
        let conn = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port as u16).into(), Duration::from_secs(3))?;
        conn.set_read_timeout(Some(Duration::from_secs(120)))?;
        let mut req = serde_json::to_vec(&json!({ "key": key, "tool": tool, "args": args }))?;
        req.push(b'\n');
        (&conn).write_all(&req)?;
        let mut line = String::new();
        BufReader::new((&conn).take(32 << 20)).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    match go() {
        Ok(v) => (v["error"].as_bool() != Some(false), v["text"].as_str().unwrap_or_default().to_string()),
        Err(_) => (true, NOT_OPEN.into()),
    }
}

/// The reply to one MCP message (None for notifications). `call` runs a tool: (is error, text).
fn answer(line: &str, call: &dyn Fn(&str, &Value) -> (bool, String)) -> Option<Value> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } })),
    };
    let id = msg.get("id").cloned()?;
    let ok = |result: Value| Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    match msg["method"].as_str().unwrap_or_default() {
        "initialize" => ok(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "church-show", "title": "Church Show", "version": env!("CARGO_PKG_VERSION") },
            "instructions": INSTRUCTIONS,
        })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({ "tools": TOOLS.iter().map(|t| json!({
            "name": t.name,
            "description": t.about,
            "inputSchema": (t.input)(),
            "annotations": { "readOnlyHint": t.need == Need::Read, "destructiveHint": matches!(t.name, "remove_item" | "remove_section") },
        })).collect::<Vec<_>>() })),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or_default();
            let args = msg["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
            let (error, text) = if tool(name).is_some() { call(name, &args) } else { (true, format!("There's no tool called “{name}”.")) };
            ok(json!({ "content": [{ "type": "text", "text": text }], "isError": error }))
        }
        m => Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("Method not found: {m}") } })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_has_a_unique_name_and_an_object_schema() {
        let mut names = std::collections::HashSet::new();
        for t in TOOLS {
            assert!(names.insert(t.name), "{} twice", t.name);
            let s = (t.input)();
            assert_eq!(s["type"], "object", "{}", t.name);
            for r in s["required"].as_array().unwrap() {
                assert!(s["properties"].get(r.as_str().unwrap()).is_some(), "{}: {r} required but not described", t.name);
            }
        }
    }

    #[test]
    fn the_helper_answers_initialize_list_and_calls_and_ignores_notifications() {
        let call = |name: &str, args: &Value| (false, format!("{name} {}", args["x"]));
        let init = answer(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#, &call).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(answer(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, &call).is_none());
        let list = answer(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#, &call).unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), TOOLS.len());
        let got = answer(r#"{"jsonrpc":"2.0","id":"a","method":"tools/call","params":{"name":"get_live","arguments":{"x":5}}}"#, &call).unwrap();
        assert_eq!(got["id"], "a");
        assert_eq!(got["result"]["content"][0]["text"], "get_live 5");
        assert_eq!(got["result"]["isError"], false);
        let unknown = answer(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"format_disk"}}"#, &call).unwrap();
        assert_eq!(unknown["result"]["isError"], true);
        let bad = answer(r#"{"jsonrpc":"2.0","id":4,"method":"resources/list"}"#, &call).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
    }

    #[test]
    fn calls_reach_the_app_with_the_key_and_are_refused_without_it() {
        let dir = std::env::temp_dir().join(format!("cs-assistant-{}", std::process::id()));
        let file = dir.join("assistant-access.json");
        listen_at(&file, Box::new(|tool, args| if tool == "fail" { Err("no".into()) } else { Ok(format!("{tool}:{}", args["n"])) })).unwrap();
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
        assert_eq!(call_app(&file, "list_services", &json!({ "n": 2 })), (false, "list_services:2".into()));
        assert_eq!(call_app(&file, "fail", &json!({})), (true, "no".into()));
        // A wrong key.
        let mut access: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        access["key"] = "0000".into();
        let forged = dir.join("forged.json");
        std::fs::write(&forged, access.to_string()).unwrap();
        let (error, text) = call_app(&forged, "list_services", &json!({}));
        assert!(error && text.contains("didn't recognize"), "{text}");
        // No app open.
        let (error, text) = call_app(&dir.join("missing.json"), "list_services", &json!({}));
        assert!(error && text.contains("isn't open"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
