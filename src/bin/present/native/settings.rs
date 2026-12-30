//! The native Settings window: the same sections, rows and behavior as the regular
//! workspace's. It edits a copy of the settings (as JSON, with the same names the
//! regular workspace uses) and saves them the same way on Save.

mod lanes;
pub(super) mod pending;
pub(super) mod quick;
mod templates;

use super::{AlertScreen, ClLine, LaneSetupRow, Mailbox, OutRow, Peer, QaRow, SettingsData, TemplateRow, Workspace};
use lanes::lane_rows;
use templates::fill_templates;
use slint::{Model, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

type Ui = Arc<crate::ui::Ui>;

/// Runs a change on the draft, then shows the result (`true`: redraw the lists too).
type Edit = Rc<dyn Fn(bool, &dyn Fn(&mut Work))>;

/// The same color dots as the regular workspace.
/// The Settings window's pages (the numbers settings.slint uses).
pub(super) mod page {
    pub const SCREENS: i32 = 1;
    pub const AUDIO: i32 = 2;
    pub const ACCOUNT: i32 = 5;
    pub const ABOUT: i32 = 6;
    pub const SERVICES: i32 = 7;
    pub const ALERTS: i32 = 8;
    pub const STAGE: i32 = 9;
    pub const VMIX: i32 = 10;
    pub const LANES: i32 = 11;
    /// Not in the list of pages: Edit Questions in the Trivia folder opens it.
    pub const TRIVIA: i32 = 15;
}

/// Opens Settings at a page.
pub(super) fn open_at(ws: &Workspace, page: i32) {
    ws.invoke_open_settings();
    ws.global::<SettingsData>().set_section(page);
}

const SWATCHES: [&str; 8] = ["#4f8dff", "#a46bff", "#ff8a1f", "#ffd23f", "#2ec4d6", "#ff5fb7", "#e8e8ee", "#8f7a5a"];

/// Settings being changed (kept until Save or Cancel).
struct Work {
    draft: serde_json::Value,
    /// Looks to choose from: (name, path) — themes, then presentations.
    styles: Vec<(String, String)>,
    /// What Settings shows beside the settings (folders, displays, network, NDI).
    info: serde_json::Value,
    /// Fields that don't hold a valid value yet.
    bad: std::collections::BTreeSet<String>,
    /// Settings → Lanes as changed here (every lane, removed ones too); written with Save.
    lanes: Vec<crate::lanelist::LaneDef>,
    /// The settings and lanes as they were when Settings opened (or last saved): Save writes only what changed
    /// since, onto what's saved now, so a change made elsewhere meanwhile (sync, Account, Skip this version) stays.
    base: serde_json::Value,
    lanes_base: Vec<crate::lanelist::LaneDef>,
}

/// A Bible verse choice, as the regular workspace stores it.
fn pref<T: serde::de::DeserializeOwned>(prefs: &serde_json::Value, key: &str) -> Option<T> {
    prefs.get(format!("op.sc.{key}")).and_then(|v| v.as_str()).and_then(|s| serde_json::from_str(s).ok())
}
pub(super) fn set_pref(prefs: &mut serde_json::Value, key: &str, v: serde_json::Value) {
    if !prefs.is_object() {
        *prefs = serde_json::json!({});
    }
    prefs[format!("op.sc.{key}")] = v.to_string().into();
}

/// The verse options and look chosen for Bible verses (shared with the regular workspace).
pub(super) fn verse_choices(ui: &Ui) -> (churchshow::scripture::Options, Option<String>) {
    let prefs = ui.native_scripture_prefs();
    let d = churchshow::scripture::Options::default();
    let o = churchshow::scripture::Options {
        per_slide: pref::<usize>(&prefs, "per").unwrap_or(d.per_slide).clamp(1, 10),
        numbers: pref(&prefs, "nums").unwrap_or(d.numbers),
        reference: pref(&prefs, "refline").unwrap_or(d.reference),
        version: pref(&prefs, "ver").unwrap_or(d.version),
    };
    let style = pref::<String>(&prefs, "style").filter(|s| !s.is_empty());
    (o, style)
}

/// Sets `a.b.0.c` in a JSON value.
fn set_path(v: &mut serde_json::Value, key: &str, value: serde_json::Value) {
    let mut cur = v;
    let parts: Vec<&str> = key.split('.').collect();
    for (n, part) in parts.iter().enumerate() {
        let last = n + 1 == parts.len();
        let next = match part.parse::<usize>() {
            Ok(i) => cur.get_mut(i),
            Err(_) => {
                if !cur.is_object() {
                    *cur = serde_json::json!({});
                }
                if last {
                    cur[*part] = value;
                    return;
                }
                cur.get_mut(*part)
            }
        };
        let Some(next) = next else { return };
        if last {
            *next = value;
            return;
        }
        cur = next;
    }
}

fn s(v: &serde_json::Value) -> SharedString {
    v.as_str().unwrap_or("").into()
}

fn style_index(w: &Work, path: &serde_json::Value) -> i32 {
    path.as_str().and_then(|p| w.styles.iter().position(|s| s.1 == p)).map_or(0, |i| i as i32 + 1)
}

/// Field `field` ("name", "look", "lane") of screen `id` in the draft: the main screen keeps its
/// own as `main_<field>`, the others in `outputs`.
fn screen_field<'a>(d: &'a serde_json::Value, id: &str, field: &str) -> Option<&'a serde_json::Value> {
    if id == crate::settings::MAIN_SCREEN {
        return d.get(format!("main_{field}"));
    }
    d["outputs"].as_array()?.iter().find(|o| o["id"] == id)?.get(field)
}

/// As `screen_field`, to change (a field the screen doesn't have yet is added).
fn screen_field_mut<'a>(d: &'a mut serde_json::Value, id: &str, field: &str) -> Option<&'a mut serde_json::Value> {
    if id == crate::settings::MAIN_SCREEN {
        return Some(&mut d[format!("main_{field}")]);
    }
    Some(&mut d["outputs"].as_array_mut()?.iter_mut().find(|o| o["id"] == id)?[field])
}

/// The draft's screens, the main one first (id, name).
fn screens(d: &serde_json::Value) -> Vec<(String, String)> {
    let main = d["main_name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Main").to_string();
    std::iter::once((crate::settings::MAIN_SCREEN.to_string(), main))
        .chain(d["outputs"].as_array().into_iter().flatten().map(|o| (s(&o["id"]).to_string(), s(&o["name"]).to_string())))
        .collect()
}

/// The changelog as lines, each tagged with its release (0 = newest).
fn changelog() -> Vec<ClLine> {
    // From the first release on (the notes above it are for whoever makes releases).
    let c = churchshow::CHANGELOG;
    let mut rel = -1;
    md_lines(c.find("\n## ").map_or(c, |i| &c[i..]))
        .into_iter()
        .map(|mut l| {
            if l.kind == 0 {
                rel += 1;
            }
            l.rel = rel;
            l
        })
        .collect()
}

thread_local! {
    /// Releases open in About's changelog (the newest starts open).
    static CL_OPEN: std::cell::RefCell<std::collections::HashSet<i32>> = std::cell::RefCell::new([0].into_iter().collect());
}

/// Releases listed before "Show all releases".
const CL_RECENT: i32 = 5;

/// The changelog as shown: the newest releases' headings (all of them after Show All),
/// the lines of open ones, and a row to show the rest (`rel` -1, kind 4).
fn changelog_shown() -> Vec<ClLine> {
    let all = changelog();
    let total = all.iter().filter(|l| l.kind == 0).count() as i32;
    CL_OPEN.with_borrow(|open| {
        let show_all = open.contains(&-1);
        let mut v: Vec<ClLine> = all
            .into_iter()
            .filter(|l| show_all || l.rel < CL_RECENT)
            .filter(|l| l.kind == 0 || open.contains(&l.rel))
            .map(|mut l| {
                l.open = open.contains(&l.rel);
                l
            })
            .collect();
        if total > CL_RECENT {
            let text = if show_all { "Show fewer releases".to_string() } else { format!("Show all {total} releases") };
            v.push(ClLine { kind: 4, text: text.into(), rel: -1, open: show_all, ..Default::default() });
        }
        v
    })
}

/// Changelog-style Markdown (## release — date, ### section, - bullet) as lines.
pub(super) fn md_lines(text: &str) -> Vec<ClLine> {
    let clean = |t: &str| t.replace("**", "").replace('`', "");
    text
        .lines()
        .filter_map(|line| {
            if line.starts_with("# ") || line.trim().is_empty() {
                None
            } else if let Some(r) = line.strip_prefix("## ") {
                let (v, date) = r.split_once(" — ").unwrap_or((r, ""));
                Some(ClLine { kind: 0, text: v.into(), date: date.into(), ..Default::default() })
            } else if let Some(r) = line.strip_prefix("### ") {
                Some(ClLine { kind: 1, text: r.to_uppercase().into(), ..Default::default() })
            } else if let Some(r) = line.strip_prefix("- ") {
                Some(ClLine { kind: 2, text: clean(r).into(), ..Default::default() })
            } else {
                Some(ClLine { kind: 3, text: clean(line).into(), ..Default::default() })
            }
        })
        .collect()
}

fn fill(g: &SettingsData, w: &Work) {
    let d = &w.draft;
    g.set_lane_rows(ModelRc::new(VecModel::from(lane_rows(d, &w.lanes, &w.styles))));
    quick::fill(g, w);
    g.set_main_template(style_index(w, &d["main_template"]));
    let info = &w.info;
    let state = &info["state"];
    // General
    g.set_presentations_folder(s(&d["presentations_folder"]));
    g.set_library_dir(s(&info["library_dir"]));
    g.set_settings_path(s(&info["path"]));
    // Screens
    let names = |first: &[&str]| -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(first.iter().map(|f| SharedString::from(*f)).chain(w.styles.iter().map(|s| SharedString::from(s.0.as_str()))).collect::<Vec<_>>()))
    };
    g.set_styles(names(&["Same as the slides"]));
    let displays: Vec<String> = state["screens"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    let out_displays: Vec<SharedString> = std::iter::once("A window".to_string()).chain(displays.iter().cloned()).map(SharedString::from).collect();
    g.set_displays(ModelRc::new(VecModel::from(out_displays)));
    let mut main_displays: Vec<String> = vec!["Automatic (last display)".into(), "A window".into()];
    main_displays.extend(displays.iter().cloned());
    let screen = d["output_screen"].as_u64().map(|n| n as usize);
    if let Some(n) = screen.filter(|n| *n >= displays.len()) {
        main_displays.push(format!("Display {} · disconnected", n + 1));
    }
    let main_display = if d["main_window"].as_bool() == Some(true) {
        1
    } else {
        match screen {
            None => 0,
            Some(n) if n < displays.len() => n as i32 + 2,
            Some(_) => main_displays.len() as i32 - 1,
        }
    };
    g.set_main_displays(ModelRc::new(VecModel::from(main_displays.into_iter().map(SharedString::from).collect::<Vec<_>>())));
    g.set_main_display(main_display);
    g.set_main_name(d["main_name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Main").into());
    g.set_main_color(d["main_color"].as_str().filter(|n| !n.is_empty()).unwrap_or("#4f8dff").into());
    g.set_main_color_value(d["main_color"].as_str().and_then(super::hex).unwrap_or(slint::Color::from_rgb_u8(0x4f, 0x8d, 0xff)));
    let ml = &d["main_look"];
    g.set_main_media(ml["media"].as_bool() != Some(false));
    g.set_main_backgrounds(ml["backgrounds"].as_bool() != Some(false));
    g.set_main_text(ml["text"].as_bool() != Some(false));
    let outs: Vec<OutRow> = d["outputs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|o| OutRow {
            kind: s(&o["kind"]),
            name: s(&o["name"]),
            enabled: o["enabled"].as_bool() != Some(false),
            color: o["color"].as_str().filter(|c| !c.is_empty()).unwrap_or("#a46bff").into(),
            color_value: o["color"].as_str().and_then(super::hex).unwrap_or(slint::Color::from_rgb_u8(0xa4, 0x6b, 0xff)),
            display: match o["display"].as_u64() {
                None => 0,
                Some(n) if (n as usize) < displays.len() => n as i32 + 1,
                Some(_) => displays.len() as i32 + 1,
            },
            displays: {
                let mut v: Vec<SharedString> = std::iter::once("A window".to_string()).chain(displays.iter().cloned()).map(SharedString::from).collect();
                if let Some(n) = o["display"].as_u64().filter(|n| *n as usize >= displays.len()) {
                    v.push(format!("Display {} · disconnected", n + 1).into());
                }
                ModelRc::new(VecModel::from(v))
            },
            own: o["own"].as_bool() == Some(true),
            transparent: o["transparent"].as_bool() == Some(true),
            live_stream: o["live_stream"].as_bool() == Some(true),
            style: style_index(w, &o["look"]["template"]),
            media: o["look"]["media"].as_bool() != Some(false),
            backgrounds: o["look"]["backgrounds"].as_bool() != Some(false),
            text: o["look"]["text"].as_bool() != Some(false),
        })
        .collect();
    g.set_outputs(ModelRc::new(VecModel::from(outs)));
    g.set_ndi_ok(info["ndi"]["ok"].as_bool() == Some(true));
    g.set_ndi_error(info["ndi"]["error"].as_str().filter(|e| e.starts_with("NDI was found")).unwrap_or("").into());
    g.set_output_at_launch(d["output_at_launch"].as_bool() == Some(true));
    g.set_ignore_backgrounds(d["ignore_backgrounds"].as_bool() == Some(true));
    g.set_service_log(d["service_log"].as_bool() == Some(true));
    // Audio
    g.set_volume(d["volume"].as_i64().unwrap_or(100) as i32);
    // Network
    g.set_share(d["network_share"].as_bool() == Some(true));
    g.set_peer_visible(d["peer_visible"].as_bool() == Some(true));
    g.set_mobile_visible(d["mobile_visible"].as_bool() == Some(true));
    g.set_mobile_now(state["mobile"].as_bool() == Some(true));
    g.set_computer_name(s(&d["computer_name"]));
    g.set_mac_name(s(&info["mac_name"]));
    let manual = info["network"]["manual"].as_array().cloned().unwrap_or_default();
    let peers: Vec<Peer> = d["manual_peers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let a = a.as_str().unwrap_or("");
            let st = manual.iter().find(|m| m["address"] == a);
            let (note, ok) = match st {
                None => ("Save to start looking", false),
                Some(m) if m["found"].as_bool() == Some(true) => ("Connected", true),
                Some(m) if m["resolved"].as_bool() == Some(true) => ("Waiting for an answer — check that sharing is on there and the firewall allows UDP port 47810", false),
                Some(_) => ("Can't find that address", false),
            };
            Peer { address: a.into(), note: note.into(), ok }
        })
        .collect();
    g.set_peers(ModelRc::new(VecModel::from(peers)));
    g.set_remote_at_launch(d["remote_at_launch"].as_bool() == Some(true));
    g.set_remote_port(d["remote_port"].as_u64().map(|p| p.to_string()).unwrap_or_default().into());
    g.set_remote_pin(s(&d["remote_pin"]));
    let remote = &state["remote"];
    g.set_remote_running(match remote["url"].as_str() {
        Some(url) => format!("{url}{}", remote["pin"].as_str().map(|p| format!(" · PIN {p}")).unwrap_or_default()).into(),
        None => SharedString::default(),
    });
    // Media
    g.set_store_dir(s(&info["store_dir"]));
    g.set_copy_media(d["copy_media"].as_bool() == Some(true));
    g.set_hw_accel(d["hardware_acceleration"].as_bool() != Some(false));
    g.set_hw_note(super::gpu::note().into());
    g.set_auto_download(d["auto_download"].as_bool() == Some(true));
    g.set_auto_update(d["auto_update"].as_bool() != Some(false));
    g.set_auto_check(d["check_automatically"].as_bool() == Some(true));
    g.set_show_quick_actions(d["show_quick_actions"].as_bool() != Some(false));
    g.set_assistant_access(d["assistant_access"].as_bool() == Some(true));
    g.set_assistant_run_show(d["assistant_run_show"].as_bool() == Some(true));
    g.set_assistant_helper(assistant_helper().into());
}

/// The program Claude and ChatGPT start (this one, with --mcp).
fn assistant_helper() -> String {
    std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
}

/// What Settings → Advanced copies for each app.
fn assistant_setup(app: &str, exe: &str) -> String {
    match app {
        "claude-app" => serde_json::to_string_pretty(&serde_json::json!({ "mcpServers": { "church-show": { "command": exe, "args": ["--mcp"] } } })).unwrap_or_default(),
        "claude-code" => format!("claude mcp add --scope user church-show -- \"{exe}\" --mcp"),
        _ => format!("codex mcp add church-show -- \"{exe}\" --mcp"),
    }
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, _mail: &Arc<Mailbox>) {
    {
        let weak = ws.as_weak();
        ws.global::<SettingsData>().on_copy_service_log(move || {
            let Some(ws) = weak.upgrade() else { return };
            let said = |text: &str| ws.global::<SettingsData>().set_service_log_said(text.into());
            let copied = match crate::servicelog::newest() {
                Ok(Some(text)) => super::scripture::copy_to_clipboard(&text),
                Ok(None) => return said("There's no service log yet. Church Show writes one while you present with this turned on."),
                Err(e) => Err(e),
            };
            said(&match copied {
                Ok(()) => format!("Copied at {}. Paste it into a message.", chrono::Local::now().format("%-I:%M:%S %p")),
                Err(e) => format!("The service log couldn't be copied ({e}). It's also a file: choose Show Log Files in the menu under your profile picture."),
            });
        });
    }
    {
        let weak = ws.as_weak();
        ws.global::<SettingsData>().on_assistant_copy(move |app| {
            let copied = super::scripture::copy_to_clipboard(&assistant_setup(&app, &assistant_helper()));
            if let Some(ws) = weak.upgrade() {
                ws.set_status(if copied.is_ok() { "Copied. Paste it where Settings says." } else { "Couldn't copy. The helper's path is shown under the buttons." }.into());
            }
        });
    }
    super::services::wire_settings(ws);
    super::remote::wire(ws);
    super::templates::wire(ws);
    let work: Rc<RefCell<Option<Work>>> = Rc::new(RefCell::new(None));
    let g = ws.global::<SettingsData>();
    // About doesn't change while the app runs.
    g.set_version(env!("CARGO_PKG_VERSION").into());
    g.set_stage(churchshow::version_label().trim_start_matches(env!("CARGO_PKG_VERSION")).trim().to_uppercase().into());
    g.set_changelog(ModelRc::new(VecModel::from(changelog_shown())));
    {
        let weak = ws.as_weak();
        g.on_cl_toggle(move |rel| {
            CL_OPEN.with_borrow_mut(|open| {
                if !open.remove(&rel) {
                    open.insert(rel);
                }
            });
            if let Some(ws) = weak.upgrade() {
                ws.global::<SettingsData>().set_changelog(ModelRc::new(VecModel::from(changelog_shown())));
            }
        });
    }
    {
        let (ui, work, weak) = (ui.clone(), work.clone(), ws.as_weak());
        ws.on_open_settings(move || {
            let Some(ws) = weak.upgrade() else { return };
            // Already open (the menu, a shortcut, a link from another page): changes being made stay.
            if ws.get_settings_open() && work.borrow().is_some() {
                return;
            }
            let styles = ui.native_styles().into_iter().map(|(n, p)| (n.trim_start_matches("Template: ").to_string(), p)).collect();
            let draft = serde_json::to_value(ui.native_settings()).unwrap_or_default();
            let lanes = crate::lanelist::read_all();
            let w = Work { base: draft.clone(), lanes_base: lanes.clone(), draft, styles, info: ui.native_settings_info(), bad: Default::default(), lanes };
            let g = ws.global::<SettingsData>();
            fill(&g, &w);
            super::remote::fill(&ws);
            g.set_dirty(false);
            g.set_just_saved(false);
            g.set_ask_close(false);
            g.set_service_log_said("".into());
            g.set_note("".into());
            g.set_confirm("".into());
            g.set_peer_addr("".into());
            *work.borrow_mut() = Some(w);
            pending::clear();
            // The pages with files of their own show what's saved again.
            super::screens_settings::fill_alert_settings(&ws);
            super::vmixui::fill(&ws);
            super::services::fill_settings(&ws);
            super::services::fill_trivia(&ws);
            fill_templates(&ui, &g);
            ws.set_settings_open(true);
            super::templates::open(&ws);
            if g.get_section() == page::ACCOUNT {
                super::teams::show_account_team(&ui, &ws);
            }
        });
    }
    // Runs `f` on the draft, then shows the result (`refill`: redraw the lists too).
    let edit = {
        let (work, weak) = (work.clone(), ws.as_weak());
        move |refill: bool, f: &dyn Fn(&mut Work)| {
            let Some(ws) = weak.upgrade() else { return };
            let mut g = work.borrow_mut();
            let Some(w) = g.as_mut() else { return };
            f(w);
            let sd = ws.global::<SettingsData>();
            sd.set_dirty(true);
            sd.set_just_saved(false);
            sd.set_note("".into());
            sd.set_confirm("".into());
            if refill {
                fill(&sd, w);
            }
        }
    };
    let edit: Edit = Rc::new(edit);
    {
        let edit = edit.clone();
        g.on_change(move |key, value| {
            let key = key.to_string();
            let value = value.to_string();
            // Typing in a field: keep the field as it is (no redraw while typing).
            let typed = key.ends_with("name") || matches!(key.as_str(), "transition" | "remote_port" | "remote_pin");
            edit(!typed, &|w| {
                let v = if let Some(n) = value.strip_prefix("#style") {
                    let n: usize = n.parse().unwrap_or(0);
                    n.checked_sub(1).and_then(|i| w.styles.get(i)).map_or(serde_json::Value::Null, |s| s.1.clone().into())
                } else if value == "#bad" {
                    w.bad.insert(key.clone());
                    return;
                } else if let Some(raw) = value.strip_prefix('=') {
                    // Typed in a field: the text as it is (as long as the regular workspace allows;
                    // longer is marked as a problem rather than cut).
                    let most = if key == "main_name" { 40 } else if key == "remote_pin" { 12 } else if key.ends_with(".name") || key == "computer_name" { 60 } else { usize::MAX };
                    if raw.chars().count() > most {
                        w.bad.insert(key.clone());
                        return;
                    }
                    w.bad.remove(&key);
                    serde_json::Value::String(raw.to_string())
                } else {
                    match serde_json::from_str(&value) {
                        Ok(v) => v,
                        Err(_) => {
                            w.bad.insert(key.clone());
                            return;
                        }
                    }
                };
                w.bad.remove(&key);
                set_path(&mut w.draft, &key, v);
            });
        });
    }
    {
        let edit = edit.clone();
        g.on_main_display_picked(move |i| {
            edit(true, &|w| {
                w.draft["main_window"] = (i == 1).into();
                let n = (i as i64) - 2;
                let displays = w.info["state"]["screens"].as_array().map_or(0, |a| a.len()) as i64;
                if i <= 1 {
                    w.draft["output_screen"] = serde_json::Value::Null;
                } else if n < displays {
                    w.draft["output_screen"] = n.into();
                }
            });
        });
    }
    {
        let weak = ws.as_weak();
        g.on_pick_folder(move |key| {
            let (weak, key) = (weak.clone(), key.to_string());
            let prompt = if key == "presentations_folder" { "Choose where Church Show keeps your presentations:" } else { "Choose a folder:" };
            // The folder dialog waits, so it runs on a worker.
            std::thread::spawn(move || {
                let Some(p) = churchshow::platform::choose_folder(prompt) else { return };
                let value = serde_json::Value::String(p.display().to_string()).to_string();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ws) = weak.upgrade() {
                        ws.global::<SettingsData>().invoke_change(key.into(), value.into());
                    }
                });
            });
        });
    }
    {
        let edit = edit.clone();
        g.on_add_output(move |kind| {
            let kind = kind.to_string();
            edit(true, &|w| {
                let outs = w.draft["outputs"].as_array().cloned().unwrap_or_default();
                let n = outs.iter().filter(|o| o["kind"] == kind.as_str()).count() + 1;
                let used: Vec<String> = std::iter::once(w.draft["main_color"].clone()).chain(outs.iter().map(|o| o["color"].clone())).filter_map(|c| c.as_str().map(str::to_string)).collect();
                let color = SWATCHES.iter().find(|c| !used.iter().any(|u| u == *c)).unwrap_or(&SWATCHES[1]);
                let ndi = kind == "ndi";
                let name = if ndi { if n > 1 { format!("Live Stream {n}") } else { "Live Stream".into() } } else { format!("Screen {}", n + 1) };
                let id = format!("o{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()));
                let o = serde_json::json!({ "id": id, "color": color, "name": name, "kind": kind, "display": null, "own": false, "transparent": ndi, "enabled": true,
                    "look": { "template": null, "media": !ndi, "backgrounds": !ndi, "text": true } });
                match w.draft["outputs"].as_array_mut() {
                    Some(a) => a.push(o),
                    None => w.draft["outputs"] = serde_json::json!([o]),
                }
            });
        });
    }
    {
        let (edit, weak) = (edit.clone(), ws.as_weak());
        g.on_remove_output(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            // Asks first (like the regular workspace).
            let name = ws.global::<SettingsData>().get_outputs().row_data(i as usize).map(|o| o.name.to_string()).unwrap_or_default();
            let edit = edit.clone();
            super::menus::ask(&ws, &format!("Remove “{name}”?"), "Remove", move |_| {
                edit(true, &|w| {
                    if let Some(a) = w.draft["outputs"].as_array_mut().filter(|a| (i as usize) < a.len()) {
                        a.remove(i as usize);
                    }
                });
            });
        });
    }
    {
        // A custom screen color from the color well.
        let weak = ws.as_weak();
        g.on_custom_color(move |key, h, s, v| {
            let c = slint::Color::from_hsva(h, s.clamp(0.0, 1.0), v.clamp(0.0, 1.0), 1.0);
            if let Some(ws) = weak.upgrade() {
                ws.global::<SettingsData>().invoke_change(key, format!("=#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue()).into());
            }
        });
    }
    {
        let (edit, weak) = (edit.clone(), ws.as_weak());
        g.on_add_peer(move || {
            let Some(ws) = weak.upgrade() else { return };
            let sd = ws.global::<SettingsData>();
            let v = sd.get_peer_addr().trim().to_string();
            if v.is_empty() {
                return;
            }
            if v.contains(char::is_whitespace) {
                sd.set_note("Type one IP address or name, like 10.0.20.15.".into());
                return;
            }
            edit(true, &|w| {
                let mut list: Vec<serde_json::Value> = w.draft["manual_peers"].as_array().cloned().unwrap_or_default();
                list.retain(|a| !a.as_str().is_some_and(|a| a.eq_ignore_ascii_case(&v)));
                list.push(v.clone().into());
                w.draft["manual_peers"] = list.into();
            });
            sd.set_peer_addr("".into());
            sd.set_note("Press Save to start looking for it".into());
        });
    }
    {
        let edit = edit.clone();
        g.on_remove_peer(move |i| {
            edit(true, &|w| {
                if let Some(a) = w.draft["manual_peers"].as_array_mut().filter(|a| (i as usize) < a.len()) {
                    a.remove(i as usize);
                }
            });
        });
    }
    {
        let work = work.clone();
        g.on_show_library(move || {
            if let Some(w) = work.borrow().as_ref() {
                churchshow::platform::reveal(std::path::Path::new(w.info["store_dir"].as_str().unwrap_or("")));
            }
        });
    }
    {
        let weak = ws.as_weak();
        g.on_get_ndi(move || {
            // The official, free NDI Tools download page (installing needs the user's OK and password).
            churchshow::platform::open("https://ndi.video/tools/");
            if let Some(ws) = weak.upgrade() {
                ws.set_status("Opening the NDI Tools download page — install it, then come back here.".into());
            }
        });
    }
    templates::wire(ui, ws, &work);
    lanes::wire(ws, &work, &edit);
    quick::wire(ws, &edit);
    {
        let weak = ws.as_weak();
        {
            let weak = weak.clone();
            g.on_discard(move || {
                if let Some(ws) = weak.upgrade() {
                    pending::clear();
                    ws.global::<SettingsData>().set_ask_close(false);
                    ws.set_settings_open(false);
                }
            });
        }
        // Closing (Close, the X, Escape, a click outside) with unsaved changes asks first: Save, Don't Save
        // or Keep Editing. Closing again while it asks keeps editing.
        g.on_cancel(move || {
            if let Some(ws) = weak.upgrade() {
                let sd = ws.global::<SettingsData>();
                if sd.get_ask_close() {
                    sd.set_ask_close(false);
                } else if sd.get_dirty() {
                    sd.set_ask_close(true);
                } else {
                    ws.set_settings_open(false);
                }
            }
        });
    }
    {
        let (ui, work, weak) = (ui.clone(), work.clone(), ws.as_weak());
        g.on_save(move || {
            let Some(ws) = weak.upgrade() else { return };
            let sd = ws.global::<SettingsData>();
            let mut g = work.borrow_mut();
            let Some(w) = g.as_mut() else { return };
            if w.bad.contains("remote_port") {
                return sd.set_note("The port needs a number, like 1025.".into());
            }
            // Too long for the regular workspace's fields.
            if w.bad.contains("main_name") {
                return sd.set_note("The screen's name can be at most 40 letters.".into());
            }
            if w.bad.contains("remote_pin") {
                return sd.set_note("The PIN can be at most 12 characters.".into());
            }
            if w.bad.iter().any(|k| k.ends_with(".name") || k == "computer_name") {
                return sd.set_note("Names can be at most 60 letters.".into());
            }
            // Only what changed here, laid onto the settings as they are now.
            let mut now = serde_json::to_value(ui.native_settings()).unwrap_or_default();
            if let (Some(now), Some(draft), Some(base)) = (now.as_object_mut(), w.draft.as_object(), w.base.as_object()) {
                for (k, v) in draft {
                    if base.get(k) != Some(v) {
                        now.insert(k.clone(), v.clone());
                    }
                }
            }
            let new: crate::settings::Settings = match serde_json::from_value(now) {
                Ok(s) => s,
                Err(e) => return sd.set_note(format!("Settings couldn't be saved ({e}). Close Settings without saving and try again.").into()),
            };
            // Checked before anything is written, so a bad value never leaves the lanes saved and the rest not.
            if let Err(e) = new.clone().validate() {
                return sd.set_note(e.into());
            }
            if let Err(e) = pending::check() {
                return sd.set_note(e.into());
            }
            // The lanes first (screens may be ticked into a lane added here), merged with any change synced meanwhile.
            if w.lanes != w.lanes_base {
                let merged = crate::lanelist::merge(&w.lanes_base, &w.lanes, &crate::lanelist::read_all());
                if let Err(e) = crate::lanelist::save(&merged) {
                    return sd.set_note(format!("The lanes couldn't be saved ({e}). Nothing was changed; try Save again.").into());
                }
                w.lanes = merged;
            }
            let gpu_on = new.hardware_acceleration && w.base["hardware_acceleration"].as_bool() == Some(false);
            match ui.native_settings_save(new) {
                // Settings stays open; the footer says it's saved.
                Ok(restart) => {
                    super::quick::paint(&ui, &ws);
                    // Alerts, Stage, Services and Streaming, which keep their own files.
                    if let Err(e) = pending::commit() {
                        return sd.set_note(format!("Some changes couldn't be saved ({e}). Try Save again.").into());
                    }
                    // What's saved is the new starting point.
                    w.draft = serde_json::to_value(ui.native_settings()).unwrap_or_default();
                    w.base = w.draft.clone();
                    w.lanes_base = w.lanes.clone();
                    // Turned on again: the graphics card gets another try at the next start.
                    if gpu_on {
                        super::gpu::retry();
                    }
                    if restart {
                        ws.set_status("Settings saved. Some changes take effect after Church Show restarts.".into());
                    }
                    // Main's and the lanes' templates restyle services: their slides are made again.
                    ui.invalidate("op:");
                    sd.set_dirty(false);
                    sd.set_just_saved(true);
                    sd.set_note(if restart { "Saved. Some changes take effect after Church Show restarts." } else { "" }.into());
                    if !restart {
                        ws.set_status("Settings saved".into());
                    }
                }
                Err(e) => sd.set_note(e.to_string().into()),
            }
        });
    }
    {
        // Save on the close question: saves, then closes (stays open, saying why, if it can't save).
        let weak = ws.as_weak();
        g.on_save_and_close(move || {
            let Some(ws) = weak.upgrade() else { return };
            let sd = ws.global::<SettingsData>();
            sd.set_ask_close(false);
            sd.invoke_save();
            if !sd.get_dirty() {
                ws.set_settings_open(false);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn assistant_setup_lines_start_the_helper_with_mcp() {
        let exe = "/Applications/Church Show.app/Contents/MacOS/present";
        let app: serde_json::Value = serde_json::from_str(&super::assistant_setup("claude-app", exe)).unwrap();
        assert_eq!(app["mcpServers"]["church-show"]["command"], exe);
        assert_eq!(app["mcpServers"]["church-show"]["args"][0], "--mcp");
        assert_eq!(super::assistant_setup("claude-code", exe), format!("claude mcp add --scope user church-show -- \"{exe}\" --mcp"));
        assert_eq!(super::assistant_setup("codex", exe), format!("codex mcp add church-show -- \"{exe}\" --mcp"));
    }

    #[test]
    fn verse_choices_round_trip_like_the_regular_workspace() {
        let mut prefs = serde_json::json!({});
        super::set_pref(&mut prefs, "per", 2.into());
        super::set_pref(&mut prefs, "style", "/x/Top Third.bcog".into());
        assert_eq!(prefs["op.sc.per"], "2");
        assert_eq!(super::pref::<usize>(&prefs, "per"), Some(2));
        assert_eq!(super::pref::<String>(&prefs, "style").as_deref(), Some("/x/Top Third.bcog"));
    }

    #[test]
    fn dotted_names_set_nested_settings() {
        let mut d = serde_json::json!({ "outputs": [{ "look": { "media": true } }], "main_look": {} });
        super::set_path(&mut d, "outputs.0.look.media", false.into());
        super::set_path(&mut d, "main_look.template", "/x.bcog".into());
        assert_eq!(d["outputs"][0]["look"]["media"], false);
        assert_eq!(d["main_look"]["template"], "/x.bcog");
    }
}
