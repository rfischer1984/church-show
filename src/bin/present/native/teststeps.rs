//! Testing: OPENPRESENTER_NATIVE_STEPS="pick:<src>;slide:<n>;menu:<id>;press:<button>;…"
//! runs one step every 2 seconds, pressing the window's own buttons and menus (see `run`).

use super::*;
use super::vmixui;

/// One test step.
pub(super) fn run(ui: &Arc<crate::ui::Ui>, ws: &Workspace, proxy: &crate::proxy::Proxy, step: &str) {
    if super::teams::smoke_step(ws, step) {
        return;
    }
    match step.split_once(':') {
        Some(("pick", src)) => ws.invoke_pick(src.into(), 1),
        Some(("team-library", name)) => {
            let data = ws.global::<TeamsData>();
            if let Some(index) = data.get_libraries().iter().position(|label| label == name) {
                data.invoke_pick_library(index as i32);
            }
        }
        Some(("team-service", id)) | Some(("team-context", id)) => {
            let source = format!("op:{id}");
            let entries = ws.get_entries();
            if let Some(index) = entries.iter().position(|entry| entry.src == source) {
                if step.starts_with("team-context:") {
                    ws.invoke_ctx_open("entry".into(), source.into(), 210.0, 230.0);
                } else {
                    ws.invoke_entry_click(index as i32);
                }
            }
        }
        Some(("team-menu", label)) => {
            if let Some(index) = ws.get_ctx_items().iter().position(|item| item.label.starts_with(label)) {
                ws.invoke_ctx_run(index as i32);
            }
        }
        Some(("team-draft", text)) => ws.global::<TeamsData>().set_draft(text.into()),
        Some(("press", "team-post")) => ws.global::<TeamsData>().invoke_post(),
        Some(("press", "team-close")) => ws.global::<TeamsData>().invoke_close_panel(),
        Some(("press", "team-apply")) => ws.global::<TeamsData>().invoke_apply_live(),
        Some(("press", "black")) => ws.invoke_go_black(),
        // press:audio-pause / press:audio-fade: the Playing box's Pause and Fade out.
        Some(("press", "audio-pause")) => ws.invoke_audio_pause(),
        Some(("press", "audio-fade")) => ws.invoke_audio_fade(),
        Some(("press", "send-live")) => ws.set_send_live(!ws.get_send_live()),
        Some(("press", "resume")) => ws.invoke_resume(),
        Some(("press", "loop-opts")) => ws.set_loop_opts_open(true),
        // deftrans:effect,secs (Loop Options' default transition)
        Some(("deftrans", v)) => { let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); if n.len() == 2 { ws.invoke_set_default_transition(n[0], n[1]); } }
        Some(("press", "next")) => ws.invoke_next(),
        Some(("press", "previous")) => ws.invoke_previous(),
        Some(("press", "add-list")) => ws.invoke_add_open(1, "words".into(), 400.0, 300.0),
        // menu-dump: the open menu's items, on stderr.
        Some(("deck", "dump")) => {
            if let Some(l) = crate::oplist::read_personal().first() {
                for e in super::playlists::listed_items(&ui.native_library(), &l.id) {
                    eprintln!("stored: {}", e["src"].as_str().unwrap_or("").chars().take(60).collect::<String>());
                }
            }
            for (k, e) in crate::oplist::read_personal().iter().take(1).flat_map(|l| ui.native_deck(&format!("op:{}", l.id)).ok().map(|d| d.2)).flat_map(|d| d.iter().cloned().collect::<Vec<_>>()).enumerate() {
                eprintln!("slide {k}: item {} {}", e.item, e.source.chars().take(60).collect::<String>());
            }
        }
        // slides:dump: the slides in the middle, with the item each is in.
        Some(("slides", "dump")) => {
            let current = ws.get_selected_src().to_string();
            for (i, s) in ui.native_deck(&current).map(|d| d.2).unwrap_or_default().iter().enumerate() {
                eprintln!("slide {i}: item {} {:?} {}", s.item, s.text, s.source.rsplit('/').next().unwrap_or_default());
            }
        }
        Some(("entries", "dump")) => {
            for (i, e) in ws.get_entries().iter().enumerate() {
                eprintln!("entry {i}: kind {} {} own={} {:?} [{}]", e.kind, e.icon, e.own, e.name, e.src.chars().take(70).collect::<String>());
            }
        }
        Some(("menu", "dump")) => eprintln!("menu: {:?}", ws.get_ctx_items().iter().map(|i| i.label.to_string()).collect::<Vec<_>>()),
        // addpick:<name or n>: picks that place in the add list (the names go to stderr).
        Some(("addpick", name)) => {
            let t: Vec<String> = ws.get_targets().iter().map(|t| t.name.to_string()).collect();
            eprintln!("targets: {t:?}");
            if let Some(i) = name.parse::<usize>().ok().or_else(|| t.iter().position(|n| n == name)) {
                ws.invoke_add_pick(i as i32);
            }
        }
        // lanedo:<what>,<value>: a lane bar button (screens.rs lane_do). pvpick:<screen id>: previews that screen.
        Some(("lanedo", v)) => { let (a, b) = v.split_once(',').unwrap_or((v, "")); ws.invoke_lane_do(a.into(), b.into()); }
        Some(("pvpick", id)) => ws.invoke_pv_pick(id.into()),
        // tpledit:<path> opens a template from Settings → Templates; tplname:<name> types its name in the Add bar;
        // press:tpl-save presses its Save; press:tpl-list prints the templates' names on stderr.
        Some(("tpledit", path)) => ws.global::<SettingsData>().invoke_tpl_edit(path.into()),
        Some(("tplname", name)) => ws.set_ed_template_name(name.into()),
        Some(("press", "tpl-save")) => ws.invoke_ed_template_save(),
        Some(("press", "tpl-list")) => eprintln!("templates: {:?} editing={} section={} open={}", ui.native_templates().iter().map(|t| t["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>(), ws.get_editing(), ws.global::<SettingsData>().get_section(), ws.get_settings_open()),
        // thumbs:<px>: the slide size slider.
        Some(("thumbs", px)) => ws.set_thumb_width(px.parse::<f32>().unwrap_or(200.0)),
        // wheel:x,y,dy: scrolls at that point (window points), like a mouse wheel.
        Some(("wheel", v)) => {
            let n: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
            if n.len() == 3 {
                ws.window().dispatch_event(slint::platform::WindowEvent::PointerScrolled { position: slint::LogicalPosition::new(n[0], n[1]), delta_x: 0.0, delta_y: n[2] });
            }
        }
        // notch:x,y,lines: mouse wheel notches at that point (window points), through the smooth glide.
        Some(("notch", v)) => {
            let n: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
            if n.len() == 3 {
                super::wheel::cursor(slint::LogicalPosition::new(n[0], n[1]));
                super::wheel::notch(ws, (0.0, n[2]));
            }
        }
        Some(("press", "remote-lyrics")) => ws.set_remote_lyrics(!ws.get_remote_lyrics()),
        Some(("itemtoggle", n)) => ws.invoke_item_toggle(n.parse().unwrap_or(0)),
        Some(("press", "pv-menu")) => ws.set_pv_open(!ws.get_pv_open()),
        // themepick:n: picks card n in the template window and presses its button.
        Some(("themepick", n)) => { ws.set_theme_pick(n.parse().unwrap_or(0)); ws.invoke_theme_done(true); }
        Some(("press", "clear-slide")) => ws.invoke_clear_slide(),
        Some(("press", "clear-media")) => ws.invoke_clear_media(),
        Some(("press", "clear-all")) => ws.invoke_clear_all(),
        Some(("lane-view-menu", target)) => {
            ws.invoke_ctx_open("slide-view".into(), "".into(), 630.0, 100.0);
            let rows = ws.get_ctx_items();
            assert_eq!(rows.row_count(), 2);
            let tiles = rows.row_data(0).unwrap();
            let list = rows.row_data(1).unwrap();
            assert_eq!((tiles.label.as_str(), list.label.as_str()), ("Tiles", "List"));
            assert_eq!((tiles.icon.as_str(), list.icon.as_str()), ("grid_view", "list"));
            assert!(tiles.checkable && list.checkable);
            assert_eq!((tiles.checked, list.checked), (!ws.get_lane_list_view(), ws.get_lane_list_view()));
            ws.invoke_ctx_run(i32::from(target == "list"));
        }
        Some(("press", "slide-view")) => ws.invoke_toggle_slide_view(),
        Some(("slide", n)) => ws.invoke_show_slide(n.parse().unwrap_or(0)),
        // ctxrow:<name>: right-clicks that row on the left (its menu opens at 200,300).
        Some(("ctxrow", name)) => {
            let entries = ws.get_entries();
            if let Some(e) = (0..entries.row_count()).filter_map(|i| entries.row_data(i)).find(|e| e.name == name) {
                ws.invoke_ctx_open("entry".into(), e.src, 200.0, 300.0);
            }
        }
        // row:<name> (or <name>@<n>, the n-th with that name): clicks that row on the left.
        Some(("row", r)) => {
            let (name, nth) = r.rsplit_once('@').and_then(|(a, b)| Some((a, b.parse::<usize>().ok()?))).unwrap_or((r, 1));
            let entries = ws.get_entries();
            if let Some(i) = (0..entries.row_count()).filter(|i| entries.row_data(*i).is_some_and(|e| e.name == name)).nth(nth.saturating_sub(1)) {
                ws.invoke_entry_click(i as i32);
            }
        }
        Some(("menu", id)) => {
            let _ = proxy.send_event(Ev::Menu(id.into()));
        }
        // The Go live button and its question (vMix). vmix:port,<n>; vmix:test; vmix:pick,<role>,<n> (the n-th input vMix listed);
        // vmix:section,<name> (adds a table row); press:golive; press:golive-menu; nudge:yes|no
        Some(("vmix", v)) => {
            let g = ws.global::<SettingsData>();
            let p: Vec<&str> = v.split(',').collect();
            match p.as_slice() {
                ["port", n] => g.invoke_vm_port_edit((*n).into()),
                ["host", h] => g.invoke_vm_host_edit((*h).into()),
                ["test"] => g.invoke_vm_test_now(),
                ["software", s] => { let s = match *s { "obs" => crate::vmix::Software::Obs, "off" => crate::vmix::Software::Off, _ => crate::vmix::Software::Vmix }; let _ = crate::vmix::change(|c| c.software = s); vmixui::fill(ws); }
                ["pick", role, n] => {
                    let i = crate::vmix::handle().inputs().get(n.parse::<usize>().unwrap_or(usize::MAX)).map(|i| crate::vmix::InputRef { key: i.key.clone(), title: i.title.clone() });
                    vmixui::set_role(ws, role, i);
                }
                ["section", name] => g.invoke_vm_row_add((*name).into()),
                ["shows", i, what] => {
                    let (i, s) = (i.parse::<usize>().unwrap_or(0), crate::vmix::Shows::parse(what));
                    let _ = crate::vmix::change(|c| if let Some(r) = c.rows.get_mut(i) { r.shows = s });
                    vmixui::fill(ws);
                }
                _ => eprintln!("native test step not understood: {step}"),
            }
        }
        Some(("press", "vmix-settings")) => super::settings::open_at(ws, super::settings::page::VMIX),
        Some(("press", "alert-add")) => ws.global::<SettingsData>().invoke_alert_add(),
        Some(("alerts", "count")) => eprintln!("alerts saved={} shown={} dirty={}", crate::alerts::read().kinds.len(), ws.global::<SettingsData>().get_alert_kinds().row_count(), ws.global::<SettingsData>().get_dirty()),
        Some(("settings", n)) => super::settings::open_at(ws, n.parse().unwrap_or(0)),
        Some(("lanetab", id)) => ws.invoke_lane_tab(id.into()),
        Some(("press", "edit-lanes")) => ws.invoke_edit_lanes(),
        Some(("press", "golive")) => ws.invoke_go_live_click(),
        Some(("press", "golive-menu")) => ws.invoke_go_live_menu(ws.window().size().width as f32 / ws.window().scale_factor() - 300.0, 52.0),
        Some(("nudge", a)) => ws.invoke_nudge_answer(a == "yes"),
        // updnotes:<versions>: the update window with that many versions' notes (to see long notes fit).
        Some(("updnotes", n)) => {
            let mut notes = Vec::new();
            for v in 0..n.parse::<usize>().unwrap_or(6) {
                notes.push(ClLine { kind: 0, text: format!("0.{}.0 alpha", 40 - v).into(), date: "".into(), rel: 0, open: true });
                for b in 0..9 {
                    notes.push(ClLine { kind: 2, text: format!("Improved something about number {b} that takes a whole line or even two lines of the window to say in plain words, so it wraps.").into(), date: "".into(), rel: 0, open: true });
                }
            }
            ws.set_upd_title("Church Show 0.40.3 is available".into());
            ws.set_upd_sub(format!("You have {}.", crate::updates::current_version()).into());
            ws.set_upd_notes(ModelRc::new(VecModel::from(notes)));
            ws.set_upd_can_skip(true);
            ws.set_upd_buttons(ModelRc::new(VecModel::from(super::updates::buttons(crate::updates::Kind::Available, ui.live()))));
            ws.set_upd_open(true);
        }
        // section:<name>: the operator starts that section of the open service (as Start This Section's Lanes does), so the running section moves.
        Some(("section", name)) => {
            if let Some(list) = crate::oplist::sorted().into_iter().find(|l| l.is_service() && l.sections().iter().any(|s| s.name == name))
                && let Some(s) = list.sections().into_iter().find(|s| s.name == name)
            {
                let _ = proxy.send_event(Ev::LaneSection { list: list.id.clone(), key: s.key() });
            }
        }
        // timeslides:<n>: shows slides 0 and 1 in turn n times and says on stderr how long the window thread took (vMix must never add to it).
        Some(("timeslides", n)) => {
            let n: i32 = n.parse().unwrap_or(20);
            let t = std::time::Instant::now();
            for i in 0..n {
                ws.invoke_show_slide(i % 2);
            }
            let line = format!("timeslides {n} slide changes took {:?}
", t.elapsed());
            eprint!("{line}");
            // The app has no console on Windows: a test can name a file for these lines.
            if let Some(p) = std::env::var_os("OPENPRESENTER_STEP_LOG") {
                use std::io::Write;
                let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| f.write_all(line.as_bytes()));
            }
        }
        Some(("press", "quit-cancel")) => ws.invoke_quit_cancel(),
        // New Service: open it, pick a day (0–14), press Create Service.
        Some(("press", "new-service")) => ws.invoke_new_playlist(),
        Some(("svcday", n)) => ws.invoke_svc_pick_day(n.parse().unwrap_or(0)),
        Some(("svclib", n)) => ws.invoke_svc_pick_library(n.parse().unwrap_or(0)),
        Some(("svctime", t)) => ws.set_svc_time(t.into()),
        Some(("press", "create-service")) => ws.invoke_add_name_done(),
        Some(("focus", "filter")) => ws.invoke_focus_filter(),
        Some(("upd", act)) => ws.invoke_upd_act(match act {
            "later" => UpdAct::Later,
            "hide" => UpdAct::Hide,
            "skip" => UpdAct::Skip,
            "now" => UpdAct::InstallNow,
            "quit" => UpdAct::InstallOnQuit,
            "cancel" => UpdAct::Cancel,
            "retry" => UpdAct::Retry,
            _ => UpdAct::None,
        }),
        // acct:signin|email|password, acct:password|old|new, acct:add|name|email, acct:user|email|act
        Some(("acct", rest)) => {
            let p: Vec<&str> = rest.split('|').collect();
            let g = ws.global::<SettingsData>();
            match p.as_slice() {
                ["signin", email, pw] => {
                    g.set_acct_in_email((*email).into());
                    g.set_acct_in_pw((*pw).into());
                    g.invoke_acct_sign_in();
                }
                ["password", old, new] => {
                    g.set_acct_pw_old((*old).into());
                    g.set_acct_pw_new((*new).into());
                    g.set_acct_pw_rep((*new).into());
                    g.invoke_acct_change_password();
                }
                ["add", name, email] => {
                    g.set_acct_new_name((*name).into());
                    g.set_acct_new_email((*email).into());
                    g.invoke_acct_add();
                }
                ["user", email, act] => {
                    let id = g.get_acct_users().iter().find(|u| u.email == *email).map(|u| u.id.clone()).unwrap_or_default();
                    let act = match *act {
                        "off" => AcctUserAct::TurnOff,
                        "on" => AcctUserAct::TurnOn,
                        "admin" => AcctUserAct::MakeAdmin,
                        "unadmin" => AcctUserAct::RemoveAdmin,
                        _ => AcctUserAct::Reset,
                    };
                    g.invoke_acct_user(id, act);
                }
                ["signout"] => g.invoke_acct_sign_out(),
                ["server", url] => { ws.global::<ServerSetup>().set_address((*url).into()); ws.global::<ServerSetup>().invoke_connect(); }
                ["scroll", px] => g.set_test_scroll(px.parse::<f32>().unwrap_or(0.0)),
                _ => eprintln!("native test step not understood: {step}"),
            }
        }
        Some(("press", "quit-discard")) => ws.invoke_quit_discard(),
        Some(("press", "loop-options")) => ws.set_loop_opts_open(true),
        Some(("press", "present")) => ws.invoke_present(!ws.get_presenting()),
        Some(("playvideo", path)) => { let _ = proxy.send_event(Ev::Media { path: path.into(), kind: churchshow::media::MediaKind::Video }); }
        Some(("videowait", v)) => ws.invoke_set_videos_wait(v == "on"),
        Some(("seek", v)) => ws.invoke_seek_video(v.parse().unwrap_or(0.0)),
        // vol:<0–1>: the video's volume bar; press:video-mute: its speaker button.
        Some(("vol", v)) => ws.invoke_video_level_set(v.parse().unwrap_or(1.0)),
        Some(("press", "video-mute")) => ws.invoke_video_mute(),
        Some(("press", "pause")) => ws.invoke_pause(),
        Some(("press", "menu-state")) => { let _ = proxy.send_event(Ev::Menu("test_menu_state".into())); }
        Some(("press", "esc")) => { ws.invoke_close_top(); eprintln!("sync open: {}, undo offered: {}", ws.get_sync_open(), ws.get_undo_label() != "" && ws.get_undo_text() == ws.get_status()); }
        Some(("press", "video-state")) => { let _ = proxy.send_event(Ev::Menu("test_video_state".into())); }
        Some(("press", "ready-check")) => ws.invoke_ready_check(),
        Some(("press", "ready-go")) => ws.invoke_ready_go_clicked(),
        // Multiview: press:multiview opens its window; mvbig:N shows tile N big (-1: the grid); mvmove:from,to drags;
        // mvsnap:<file> saves its picture; press:mv-state prints the tiles; press:mv-close closes it.
        Some(("press", "multiview")) => ws.invoke_open_multiview(),
        Some(("mvbig", n)) => multiview::test_step(ws, "big", n),
        Some(("mvmove", v)) => multiview::test_step(ws, "move", v),
        Some(("mvkey", k)) => multiview::test_step(ws, "key", k),
        Some(("mvclear", id)) => multiview::test_step(ws, "clear", id),
        Some(("mvsnap", f)) => multiview::test_step(ws, "snap", f),
        Some(("press", "mv-state")) => multiview::test_step(ws, "state", ""),
        Some(("press", "mv-titlebar-close")) => multiview::test_step(ws, "press-close", ""),
        Some(("press", "mv-full")) => multiview::test_step(ws, "press-full", ""),
        Some(("press", "mv-just-hide")) => multiview::test_step(ws, "just-hide", ""),
        Some(("press", "mv-close")) => multiview::test_step(ws, "close", ""),
        Some(("press", "live-state")) => {
            let s = ui.native_state();
            let pv = ws.get_pv_choices().iter().find(|c| c.selected).map(|c| c.id.to_string()).unwrap_or_default();
            eprintln!("live: now={:?} slide_on={} media_on={} state={:?} stage={} black={} main_index={} shown={} pv={} next_to={} next={:?} next_sub={:?} next_pic={}", ws.get_now_title().to_string(), ws.get_lit_slide(), ws.get_lit_media(), ws.get_live_state().to_string(), s["stage"], s["black"], s["index"], s["shown"], ws.get_pv_name(), super::live::steer(&s, &pv), ws.get_next_text().to_string(), ws.get_next_sub().to_string(), ws.get_next_picture().size().width);
        }
        Some(("press", "ready-state")) => eprintln!("ready: dot={} auto={} open={} presenting={} chip={:?} go={:?} cards={:?}", ws.get_ready_dot(), crate::settings::Settings::load().auto_check, ws.get_ready_open(), ws.get_presenting(), ws.get_ready_chip().to_string(), ws.get_ready_go().to_string(), ws.get_ready_cards().iter().map(|c| (c.level, c.title.to_string(), c.detail.to_string(), c.fix.to_string())).collect::<Vec<_>>()),
        Some(("readyfix", n)) => ws.invoke_ready_fix(n.parse().unwrap_or(0)),
        Some(("press", "edit")) => ws.invoke_edit(),
        Some(("press", "ed-add-text")) => ws.invoke_ed_add_text(),
        Some(("press", "ed-new-slide")) => ws.invoke_ed_new_slide(),
        Some(("press", "ed-duplicate")) => ws.invoke_ed_duplicate_slide(),
        Some(("press", "ed-bold")) => ws.invoke_ed_toggle_bold(),
        Some(("press", "ed-save")) => ws.invoke_ed_save(),
        Some(("press", "ed-done")) => ws.invoke_ed_done(),
        Some(("edslide", n)) => {
            let n: usize = n.parse().unwrap_or(0);
            if let Some(s) = ws.get_ed_slides().row_data(n) { ws.invoke_ed_pick_slide(s.cue); }
        }
        Some(("edbox", n)) => {
            let n: usize = n.parse().unwrap_or(0);
            if let Some(b) = ws.get_ed_boxes().row_data(n) { ws.invoke_ed_select_box(b.element); }
        }
        // edmove:dx,dy (slide points) for the selected box.
        Some(("edmove", d)) => {
            let (dx, dy) = d.split_once(',').map(|(a, b)| (a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0))).unwrap_or((0.0, 0.0));
            let sel = ws.get_ed_selected();
            if let Some(b) = ws.get_ed_boxes().iter().find(|b| b.element == sel) { ws.invoke_ed_box_frame(sel, b.x + dx, b.y + dy, b.w, b.h); }
        }
        Some(("edtext", t)) => ws.invoke_ed_text_edited(t.into()),
        Some(("tab", n)) => { let n = n.parse().unwrap_or(0); ws.set_tab(n); ws.invoke_tab_changed(n); }
        Some(("bible", q)) => { ws.set_bible_query(q.into()); ws.invoke_bible_find(); }
        // Scripture pane: a book by its place, or typing (search as you type).
        Some(("book", n)) => ws.invoke_book_click(n.parse().unwrap_or(0)),
        Some(("bibletype", q)) => { ws.set_bible_query(q.into()); ws.invoke_bible_query_edited(); }
        // verse:n, verse:n+ (⌘), verse:n> (Shift)
        Some(("verse", n)) => { ws.invoke_verse_click(n.trim_end_matches(['+', '>']).parse().unwrap_or(0), n.ends_with('+'), n.ends_with('>')); ws.invoke_verse_release(); }
        Some(("songq", q)) => { ws.set_song_query(q.into()); ws.invoke_songs_find(); }
        Some(("song", n)) => { if let Some(s) = ws.get_songs().row_data(n.parse().unwrap_or(0)) { ws.invoke_song_click(s.id); } }
        Some(("media", n)) => { if let Some(m) = ws.get_media().iter().filter(|m| m.kind == 1).nth(n.parse().unwrap_or(0)) { ws.invoke_media_click(m.path); } }
        Some(("press", "add")) => ws.invoke_add_open(0, "words".into(), 400.0, 300.0),
        // mouse:down|move|up|click|dbl|rdown|rup,x,y (window points) — real pointer events.
        Some(("mouse", m)) => {
            use slint::platform::{PointerEventButton, WindowEvent};
            let p: Vec<&str> = m.split(',').collect();
            if p.len() == 3 {
                let position = slint::LogicalPosition::new(p[1].parse().unwrap_or(0.0), p[2].parse().unwrap_or(0.0));
                let ev = match p[0] {
                    "down" => WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
                    "rdown" => WindowEvent::PointerPressed { position, button: PointerEventButton::Right },
                    "rup" => WindowEvent::PointerReleased { position, button: PointerEventButton::Right },
                    "up" => WindowEvent::PointerReleased { position, button: PointerEventButton::Left },
                    // One click (press and release together).
                    "click" => {
                        ws.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
                        WindowEvent::PointerReleased { position, button: PointerEventButton::Left }
                    }
                    // A quick double-click.
                    "dbl" => {
                        for _ in 0..2 {
                            ws.window().dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
                            ws.window().dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
                        }
                        WindowEvent::PointerMoved { position }
                    }
                    _ => WindowEvent::PointerMoved { position },
                };
                ws.window().dispatch_event(ev);
            }
        }
        // key:<text> — a key press and release. With modifiers: key:ctrl+z, key:ctrl+shift+z,
        // key:shift+right, key:ctrl+alt+left (ctrl, shift and alt; ctrl is ⌘ on a Mac).
        Some(("key", k)) => {
            use slint::platform::WindowEvent;
            use slint::platform::Key;
            let mut parts: Vec<&str> = k.split('+').collect();
            // A key that is "+" itself ("key:ctrl++").
            let key = if k.ends_with('+') && parts.len() > 1 { parts.pop(); parts.pop(); "+" } else { parts.pop().unwrap_or("") };
            let text: SharedString = match key {
                "right" => Key::RightArrow.into(),
                "left" => Key::LeftArrow.into(),
                "up" => Key::UpArrow.into(),
                "down" => Key::DownArrow.into(),
                "return" | "enter" => Key::Return.into(),
                "tab" => Key::Tab.into(),
                "esc" => Key::Escape.into(),
                "delete" => Key::Delete.into(),
                "backspace" => Key::Backspace.into(),
                "f1" => Key::F1.into(),
                "f2" => Key::F2.into(),
                "f6" => Key::F6.into(),
                "home" => Key::Home.into(),
                "end" => Key::End.into(),
                t => t.into(),
            };
            // Ctrl+Alt: Slint on Windows reads Ctrl+Alt with a made-up key as AltGr and drops both (a real
            // keyboard's arrows are fine), so this goes to the window's shortcut handler as it would arrive.
            if parts.contains(&"ctrl") && parts.contains(&"alt") {
                ws.invoke_shortcut(text, true, parts.contains(&"shift"), true, true);
                return;
            }
            // The window counts as the one in front, so a window that lost the OS focus in a test still gets the keys.
            ws.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
            let mods: Vec<SharedString> = parts.iter().filter_map(|m| match *m { "ctrl" | "cmd" => Some(Key::Control.into()), "shift" => Some(Key::Shift.into()), "alt" => Some(Key::Alt.into()), _ => None }).collect();
            for m in &mods {
                ws.window().dispatch_event(WindowEvent::KeyPressed { text: m.clone() });
            }
            ws.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            ws.window().dispatch_event(WindowEvent::KeyReleased { text });
            for m in mods.iter().rev() {
                ws.window().dispatch_event(WindowEvent::KeyReleased { text: m.clone() });
            }
        }
        // hold:alt / release:alt: a modifier key held down (for Alt-drag).
        Some(("hold", m)) | Some(("release", m)) => {
            use slint::platform::{Key, WindowEvent};
            ws.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
            ws.invoke_take_keys();
            let text: SharedString = match m { "ctrl" => Key::Control.into(), "shift" => Key::Shift.into(), _ => Key::Alt.into() };
            ws.window().dispatch_event(if step.starts_with("hold") { WindowEvent::KeyPressed { text } } else { WindowEvent::KeyReleased { text } });
        }
        // subrun:<level>,<row>: picks a row of a submenu (level 1 or 2); hover:<level>,<row>: the pointer over a row.
        Some(("subrun", v)) => { if let Some((l, r)) = v.split_once(',') { ws.invoke_ctx_run_sub(l.parse().unwrap_or(1), r.parse().unwrap_or(0)); } }
        Some(("hover", v)) => { if let Some((l, r)) = v.split_once(',') { ws.invoke_ctx_hover(l.parse().unwrap_or(0), r.parse().unwrap_or(0)); } }
        // pop:verses|songs (opens it by the lower pane's header)
        Some(("pop", k)) => ws.invoke_open_pop(k.into(), 900.0, 520.0),
        Some(("press", "pop-apply")) => ws.invoke_verses_apply(),
        // trans:slide,effect,secs
        Some(("trans", v)) => { let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); if n.len() == 3 { ws.invoke_set_transition(n[0], n[1], n[2]); } }
        Some(("menu-item", n)) => ws.invoke_ctx_run(n.parse().unwrap_or(0)),
        Some(("menu-label", label)) => {
            if let Some(i) = ws.get_ctx_items().iter().position(|item| item.label == label) {
                ws.invoke_ctx_run(i as i32);
            }
        }
        // choose:<row>><row>…: picks rows by name in the open menu and its submenus (one ending in ">" only opens it and
        // prints its rows).
        Some(("choose", path)) => choose(ws, path),
        // bgpick:<path>: the next background picked is this file (no file window).
        Some(("bgpick", path)) => super::menus::test_background(path),
        // blocks: the sections in the middle, and what an empty one is for, on stderr.
        None if step == "blocks" => eprintln!("blocks: {:?}", ws.get_blocks().iter().map(|b| (b.title.to_string(), b.starts.to_string(), b.empty)).collect::<Vec<_>>()),
        // svcwhen: what Date and Time (or New Service) shows, on stderr.
        None if step == "svcwhen" => eprintln!("when: naming={} day={} range={:?} time={:?}", ws.get_naming(), ws.get_svc_day(), ws.get_svc_range().to_string(), ws.get_svc_time().to_string()),
        Some(("svcshift", n)) => ws.invoke_svc_shift(n.parse().unwrap_or(1)),
        Some(("press", "undo")) => ws.invoke_undo(),
        Some(("press", "ask-ok")) => ws.invoke_ask_done(true),
        Some(("entry", n)) => ws.invoke_entry_click(n.parse().unwrap_or(0)),
        Some(("audio", n)) => { if let Some(r) = ws.get_audio().row_data(n.parse().unwrap_or(0)) { ws.invoke_audio_click(r.path, r.live); } }
        // slidepick:i,cmd,shift / entrypick:i,cmd,shift
        None if step == "picks" => eprintln!("picks: {:?}", ws.get_slides().iter().filter(|c| c.picked).map(|c| c.index).collect::<Vec<_>>()),
        Some(("slidepick", v)) => { let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); if n.len() == 3 { ws.invoke_slide_pick(n[0], n[1] == 1, n[2] == 1); } }
        Some(("entrypick", v)) => { let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); if n.len() == 3 { ws.invoke_entry_pick(n[0], n[1] == 1, n[2] == 1); } }
        Some(("press", "scripture")) => ws.invoke_open_scripture(false),
        Some(("scbook", n)) => ws.global::<ScriptureData>().invoke_book_click(n.parse().unwrap_or(0)),
        // scnum:n or scnum:n+ (Shift)
        Some(("scnum", n)) => ws.global::<ScriptureData>().invoke_num_click(n.trim_end_matches('+').parse().unwrap_or(1), n.ends_with('+')),
        Some(("scquery", q)) => { let d = ws.global::<ScriptureData>(); d.set_query(q.into()); d.invoke_query_accepted(); }
        Some(("press", "sc-show")) => ws.global::<ScriptureData>().invoke_show_now(),
        Some(("songshow", n)) => ws.invoke_song_show(n.parse().unwrap_or(0)),
        Some(("folder", n)) => ws.invoke_folder_click(n.parse().unwrap_or(0)),
        Some(("press", "new-folder")) => ws.invoke_new_folder(),
        Some(("foldermenu", n)) => ws.invoke_folder_menu(n.parse().unwrap_or(0), 300.0, 300.0),
        Some(("ctxlabel", label)) => {
            match ws.get_ctx_items().iter().position(|item| item.label.starts_with(label)) {
                Some(i) => ws.invoke_ctx_run(i as i32),
                None => eprintln!("menu has no {label}: {:?}", ws.get_ctx_items().iter().map(|i| i.label.to_string()).collect::<Vec<_>>()),
            }
        }
        Some(("ask", yes)) => ws.invoke_ask_done(yes == "yes"),
        Some(("press", "status")) => eprintln!("status: {} | ask: {}", ws.get_status(), ws.get_ask_text()),
        Some(("press", "lib-back")) => ws.invoke_lib_back(),
        // libside:N: the Library's left side (0 My Library, 1 Shared with me, 2+ a person).
        Some(("libside", n)) => ws.invoke_lib_side_click(n.parse().unwrap_or(0)),
        // addlib:N: Add to My Library on the Nth file shown.
        Some(("addlib", n)) => { if let Some(m) = ws.get_media().row_data(n.parse().unwrap_or(0)) && let Err(e) = ui.native_add_to_library(&m.path) { eprintln!("addlib: {e}"); } }
        // view:list or view:tiles (the Library's look); bottom:N sets the lower panels' height.
        Some(("view", v)) => { ws.set_media_list(v == "list"); ws.invoke_media_view_changed(); }
        Some(("bottom", n)) => ws.set_layout_bottom(n.parse::<f32>().unwrap_or(270.0)),
        Some(("press", "game-new")) => ws.invoke_game_new(),
        Some(("game", n)) => { if let Some(g) = ws.get_games().row_data(n.parse().unwrap_or(0)) { ws.invoke_game_click(g.id.clone()); ws.invoke_game_show(g.id); } }
        // filepick:media|audio,i,cmd,shift
        Some(("filepick", v)) => { let p: Vec<&str> = v.split(',').collect(); if p.len() == 4 { ws.invoke_file_pick(p[0].into(), p[1].parse().unwrap_or(0), p[2] == "1", p[3] == "1"); } }
        Some(("press", "prompt-ok")) => ws.invoke_prompt_done(),
        Some(("press", "remote")) => ws.invoke_open_menu("remote".into()),
        Some(("clip-drop", target)) => {
            if let Some((slide, destination)) = target.split_once('|') {
                ws.invoke_drag_start("slides".into(), slide.into());
                ws.set_drop_src(destination.into());
                ws.set_drop_name("Service".into());
                ws.invoke_drag_drop();
            }
        }
        Some(("menu-hover", label)) => {
            if let Some(i) = ws.get_ctx_items().iter().position(|item| item.label == label) {
                ws.invoke_ctx_hover(0, i as i32);
            }
        }
        // Send fixture files through the options sheet without invoking a system file picker.
        Some(("import-file", path)) => super::slide_import::open(ws, vec![std::path::PathBuf::from(path)]),
        Some(("import-hidden", value)) => ws.set_import_hidden(value == "on"),
        Some(("import-target", target)) => {
            if let Some((service, section)) = target.split_once(',') {
                let service = service.parse().unwrap_or(0);
                ws.set_import_add_to_service(service > 0);
                ws.set_import_service(service);
                ws.invoke_import_service_picked(service);
                ws.set_import_section(section.parse().unwrap_or(0));
            }
        }
        Some(("press", "import-options")) => ws.invoke_import_done(true),
        // A file dropped on the window.
        Some(("drop", path)) => ui.import_dropped(vec![std::path::PathBuf::from(path)]),
        Some(("type", t)) => ws.set_new_name(t.into()),
        // Listen: the live pane button, Record, a source by number, and what Listen shows now (stderr).
        Some(("press", "listen")) => ws.invoke_listen_toggle(),
        Some(("press", "listen-record")) => ws.global::<SettingsData>().invoke_listen_record(),
        Some(("listen-pick", n)) => ws.global::<SettingsData>().invoke_listen_pick(n.parse().unwrap_or(0)),
        Some(("press", "listen-state")) => { let g = ws.global::<SettingsData>(); eprintln!("listen: on={} level={:.3} source={} of {:?} recording={:?} card={:?} status={:?}", ws.get_listen_on(), ws.get_listen_level(), g.get_listen_source(), g.get_listen_sources().iter().map(|s| s.to_string()).collect::<Vec<_>>(), g.get_listen_recording().to_string(), ws.get_listen_card().to_string(), ws.get_status().to_string()); }
        Some(("press", "listen-card-show")) => ws.invoke_listen_card_show(),
        Some(("press", "settings")) => ws.invoke_open_settings(),
        // acct-state: what Settings → Account shows, on stderr. acctserver:<address> types a server; press:acct-signin
        // signs in with acctemail/acctpw (test passwords only).
        Some(("press", "acct-state")) => { let g = ws.global::<SettingsData>(); eprintln!("acct: via={:?} changed={} section={} sync={} server={:?} signed_in={} busy={:?} error={:?}", g.get_acct_via().to_string(), g.get_acct_changed(), g.get_section(), g.get_sync_feature(), g.get_acct_server().to_string(), g.get_acct_signed_in(), g.get_acct_busy().to_string(), g.get_acct_error().to_string()); }
        Some(("acctserver", t)) => { ws.global::<ServerSetup>().set_address(t.into()); ws.global::<ServerSetup>().invoke_connect(); }
        // The Add your sync server window: open it as Settings does, tick Don't remind me, skip, and what it shows (stderr).
        // The Server Code window: what it shows (stderr), and its two answers. server-pick:<n> picks from the list.
        Some(("press", "server-check")) => { let g = ws.global::<ServerSetup>(); eprintln!("server check: step={} title={:?} address={:?} code={}", g.get_step(), g.get_check_title().to_string(), g.get_check_address().to_string(), g.get_check_code()); }
        Some(("press", "server-match")) => ws.global::<ServerSetup>().invoke_code_matches(),
        Some(("press", "server-back")) => ws.global::<ServerSetup>().invoke_back(),
        Some(("server-pick", n)) => { if let Some(s) = n.parse().ok().and_then(|n: usize| ws.global::<ServerSetup>().get_nearby().row_data(n)) { ws.global::<ServerSetup>().invoke_pick(s.key); } }
        Some(("press", "server-add")) => ws.global::<ServerSetup>().invoke_add(),
        Some(("press", "server-remove")) => ws.global::<ServerSetup>().invoke_remove(),
        Some(("press", "server-tick")) => { let g = ws.global::<ServerSetup>(); g.set_dont_remind(!g.get_dont_remind()); }
        Some(("press", "server-skip")) => ws.global::<ServerSetup>().invoke_close(),
        Some(("press", "server-state")) => { let g = ws.global::<ServerSetup>(); eprintln!("server window: open={} step={} from_settings={} address={:?}", g.get_open(), g.get_step(), g.get_from_settings(), g.get_address().to_string()); }
        Some(("acctemail", t)) => ws.global::<SettingsData>().set_acct_in_email(t.into()),
        Some(("acctpw", t)) => ws.global::<SettingsData>().set_acct_in_pw(t.into()),
        Some(("press", "acct-signin")) => ws.global::<SettingsData>().invoke_acct_sign_in(),
        Some(("press", "settings-save")) => ws.global::<SettingsData>().invoke_save(),
        Some(("press", "copy-service-log")) => ws.global::<SettingsData>().invoke_copy_service_log(),
        Some(("press", "settings-close")) => ws.global::<SettingsData>().invoke_cancel(),
        Some(("press", "settings-saveclose")) => ws.global::<SettingsData>().invoke_save_and_close(),
        Some(("press", "settings-discard")) => ws.global::<SettingsData>().invoke_discard(),
        // lanetick:<lane id>,<screen id> and lanetpl:<lane id>,<n>: Settings → Lanes, as a click would.
        Some(("lanetick", v)) => { if let Some((l, s)) = v.split_once(',') { ws.global::<SettingsData>().invoke_lane_tick(l.into(), s.into()); } }
        Some(("lanetpl", v)) => { if let Some((l, n)) = v.split_once(',') { ws.global::<SettingsData>().invoke_lane_template(l.into(), n.parse().unwrap_or(0)); } }
        // settingsstate: what Settings shows now, on stderr.
        Some(("press", "settings-state")) => { let g = ws.global::<SettingsData>(); eprintln!("settings: open={} dirty={} ask={} saved={} note={:?} lanes={:?}", ws.get_settings_open(), g.get_dirty(), g.get_ask_close(), g.get_just_saved(), g.get_note().to_string(), g.get_lane_rows().iter().map(|r| (r.name.to_string(), r.style, r.screens.iter().filter(|s| s.on).map(|s| s.name.to_string()).collect::<Vec<_>>())).collect::<Vec<_>>()); }
        // set:key,value (a setting, named as the regular workspace names it; the value as JSON)
        Some(("set", v)) => {
            if let Some((k, val)) = v.split_once(',') { ws.global::<SettingsData>().invoke_change(k.into(), val.into()); }
        }
        // loopset:field,value: a Loop settings bar change ("step,1", "loop,false"…) for the section in focus.
        Some(("loopset", v)) => {
            if let Some((k, val)) = v.split_once(',') { ws.invoke_loop_set(k.into(), val.into()); }
        }
        Some(("setsection", n)) => ws.global::<SettingsData>().set_section(n.parse().unwrap_or(0)),
        // Earlier Versions (in Edit), a menu row, and the question's OK.
        Some(("press", "versions")) => ws.invoke_ed_revert_ask(),
        Some(("ctxrun", n)) => ws.invoke_ctx_run(n.parse().unwrap_or(0)),
        // size:<w>,<h>: the window's size in points (to see the pictures drawn again to fit).
        Some(("size", v)) => { if let Some((w, h)) = v.split_once(',') { ws.window().set_size(slint::LogicalSize::new(w.parse().unwrap_or(1360.0), h.parse().unwrap_or(860.0))); } }
        // trivia:<field>,<value>: a setting in the Bible Trivia window; press:trivia-ok its Add/Done.
        Some(("trivia", v)) => { if let Some((f, x)) = v.split_once(',') { ws.invoke_trivia_set(f.into(), x.into()); } }
        Some(("press", "trivia-ok")) => ws.invoke_trivia_done(true),
        // trivq:<question>|<answer>|<wrong, wrong, wrong>: adds one of your own trivia questions.
        Some(("trivq", v)) => {
            let p: Vec<&str> = v.split('|').collect();
            let g = ws.global::<SettingsData>();
            g.set_triv_q(p.first().copied().unwrap_or("").into());
            g.set_triv_a(p.get(1).copied().unwrap_or("").into());
            g.set_triv_w(p.get(2).copied().unwrap_or("").into());
            g.invoke_triv_add();
        }
        Some(("press", "trivia-fine")) => ws.set_trivia_open(2),
        // ctxslide:<n>: right-clicks slide n.
        Some(("ctxslide", n)) => ws.invoke_ctx_open("slide".into(), n.into(), 400.0, 300.0),
        Some(("press", "ask-yes")) => ws.invoke_ask_done(true),
        // phone:yes|no answers a phone's question; phone-ask prints it.
        Some(("phone", yes)) => ws.invoke_phone_answer(yes == "yes"),
        None if step == "phone-ask" => eprintln!("phone-ask: {:?}", ws.get_phone_ask().to_string()),
        // recovery prints the notice about edits found after a crash; press:recovery-open opens them.
        None if step == "recovery" => eprintln!("recovery: {:?} src={:?} failed={}", ws.get_recovery_text().to_string(), ws.get_recovery_src().to_string(), ws.get_recovery_failed()),
        Some(("press", "recovery-open")) => ws.invoke_recovery_open(),
        // layers: the Slide and Media lights and the live title, on stderr.
        None if step == "layers" => eprintln!("layers: slide={} media={} media_name={:?} title={:?} sub={:?} state={:?}", ws.get_lit_slide(), ws.get_lit_media(), ws.get_media_name().to_string(), ws.get_now_title().to_string(), ws.get_now_sub().to_string(), ws.get_live_state().to_string()),
        // phones: Settings → Remote's allowed phones, on stderr; phone-remove:<n> presses Remove on row n.
        None if step == "phones" => eprintln!("phones: {:?}", ws.global::<SettingsData>().get_remote_phones().iter().map(|p| format!("{} | {}", p.name, p.detail)).collect::<Vec<_>>()),
        Some(("phone-remove", n)) => {
            let g = ws.global::<SettingsData>();
            if let Some(p) = n.parse().ok().and_then(|n| g.get_remote_phones().row_data(n)) {
                g.invoke_remote_phone_remove(p.id);
            }
        }
        // Shows the Windows Menu button (to check its look on a Mac).
        Some(("press", "menu-button")) => ws.set_app_menu_button(true),
        // The top bar: open the Sync quick menu, or the profile bubble's menu.
        Some(("press", "sync")) => ws.set_sync_open(true),
        Some(("press", "profile")) => ws.invoke_profile_open(ws.window().size().width as f32 / ws.window().scale_factor() - 14.0, 52.0),
        Some(("press", "close")) => {
            ws.set_sync_open(false);
            ws.invoke_ctx_close();
        }
        Some(("addname", t)) => { ws.set_new_name(t.into()); ws.invoke_add_name_done(); }
        // Screens and lanes. lanetab:<screen id> (empty: Main); lane:<what>,<value>; qr:<link>|<caption>|<background number>;
        // press:alerts opens the Alerts menu; screen:<id>,main|clear.
        // open:<source>: puts a source live on Main, as opening it from the API does.
        Some(("open", src)) => { let _ = proxy.send_event(Ev::Open { src: src.into(), slide: 0 }); }
        Some(("lane-view-check", expected)) => {
            let (view, count) = expected.split_once(',').expect("lane-view-check: <tiles|list>,<item count>");
            assert!(ws.get_lane_open());
            assert_eq!(ws.get_lane_list_view(), view == "list");
            assert_eq!(ws.get_lane_rows().iter().filter(|r| r.slide == 0).count(), count.parse::<usize>().unwrap());
        }
        // dropon:<what>|<which>|<target>[|before]: drags it there (as "clip-drop", for anything that can be dragged).
        Some(("dropon", v)) => {
            let p: Vec<&str> = v.split('|').collect();
            if let [what, which, target, ..] = p[..] {
                ws.invoke_drag_start(what.into(), which.into());
                ws.set_drop_src(target.into());
                ws.set_drop_after(p.len() < 4);
                ws.invoke_drag_drop();
            }
        }
        // songpart:<place in the order sung>,<add>,<range>; press:song-parts-state; press:lane-rows prints the tiles.
        Some(("songpart", v)) => { let p: Vec<&str> = v.split(',').collect(); ws.invoke_song_part(p[0].parse().unwrap_or(0), p.get(1) == Some(&"1"), p.get(2) == Some(&"1")); }
        Some(("press", "song-parts-state")) => eprintln!("song: {:?} parts={:?}", panels::shown().map(|s| s.1), ws.get_song_slides().iter().filter(|r| r.kind == 3).map(|r| (r.text.to_string(), r.picked)).collect::<Vec<_>>()),
        Some(("press", "lane-rows")) => eprintln!("lane {:?} picked={}: {:?}", ws.get_lane_screen_name(), ws.get_lane_picked(), ws.get_lane_rows().iter().map(|r| (r.item, r.slide, r.name.to_string(), r.detail.to_string(), r.thumb.size().width > 0)).collect::<Vec<_>>()),
        None if step == "lane-preview-check" => {
            assert!(ws.get_lane_rows().iter().any(|row| row.thumb.size().width > 0));
        }
        Some(("lane", v)) => { if let Some((w, x)) = v.split_once(',') { ws.invoke_lane_do(w.into(), x.into()); } }
        Some(("qr", v)) => {
            let p: Vec<&str> = v.split('|').collect();
            ws.set_qr_link(p.first().copied().unwrap_or("").into());
            ws.set_qr_caption(p.get(1).copied().unwrap_or("").into());
            ws.set_qr_bg(p.get(2).and_then(|n| n.parse().ok()).unwrap_or(0));
            ws.invoke_qr_done(true);
        }
        Some(("press", "alerts")) => ws.invoke_open_menu("alerts".into()),
        Some(("screen", v)) => { if let Some((id, a)) = v.split_once(',') { ws.invoke_screen_act(id.into(), a.into()); } }
        // snapscreen:<screen id>|<path>: the picture a screen is showing (what its window shows), as a PNG.
        Some(("snapscreen", v)) => {
            if let Some((id, path)) = v.split_once('|') {
                let img = super::screen_picture(ui, id).1;
                if let Some(i) = img { let _ = i.write_png(std::path::Path::new(path)); }
            }
        }
        // stagemsg:<text>; alert:<text>|<screen ids, commas>; stageclear; alertclear (the same events the Alerts menu sends).
        Some(("stagemsg", t)) => { let _ = proxy.send_event(Ev::StageMessage { text: t.into(), seconds: 0 }); }
        Some(("alert", v)) => {
            let (text, screens) = v.split_once('|').unwrap_or((v, ""));
            let _ = proxy.send_event(Ev::Alert { text: text.into(), screens: screens.split(',').filter(|s| !s.is_empty()).map(String::from).collect(), seconds: 0 });
        }
        None if step == "stageclear" => { let _ = proxy.send_event(Ev::StageMessageClear); }
        None if step == "alertclear" => { let _ = proxy.send_event(Ev::AlertClear); }
        Some(("snapstage", path)) => { let _ = proxy.send_event(Ev::SnapStage(path.into())); }
        // glwatch: from now on, every change of the Go live button's words goes to OPENPRESENTER_STEP_LOG with the time
        // (looked at ten times a second), so a short flash of "vMix off" or "Starting…" shows up in the log.
        None if step == "glwatch" => {
            thread_local! { static WATCH: slint::Timer = slint::Timer::default(); }
            let (weak, last) = (ws.as_weak(), std::cell::RefCell::new(String::new()));
            WATCH.with(|t| t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(100), move || {
                let Some(ws) = weak.upgrade() else { return };
                let now = ws.get_gl_label().to_string();
                if *last.borrow() != now {
                    let line = format!("{} button: {now}\n", chrono::Local::now().format("%H:%M:%S%.3f"));
                    if let Some(p) = std::env::var_os("OPENPRESENTER_STEP_LOG") {
                        use std::io::Write;
                        let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| f.write_all(line.as_bytes()));
                    }
                    *last.borrow_mut() = now;
                }
            }));
        }
        // drop-dump: where a drop now would go, on stderr.
        None if step == "drop-dump" => eprintln!("drop: src={} name={} after={} on={} box={} join={} card={} joins={}", ws.get_drop_src(), ws.get_drop_name(), ws.get_drop_after(), ws.get_drop_on(), ws.get_box_aim(), ws.get_join_item(), ws.get_hover_card(), ws.get_drag_joins()),
        Some(("snap", path)) => {
            if let Ok(px) = ws.window().take_snapshot() {
                let _ = image::RgbaImage::from_raw(px.width(), px.height(), px.as_bytes().to_vec()).map(|img| img.save(path));
            }
        }
        // The window counts as the one in front (a test run in the background never gets the keys otherwise).
        None if step == "active" => ws.window().dispatch_event(slint::platform::WindowEvent::WindowActiveChanged(true)),
        // A pause.
        None if step == "recheck-lanes" => { let _ = proxy.send_event(Ev::RecheckLanes); }
        None if step == "w" => {}
        _ => eprintln!("native test step not understood: {step}"),
    }
}

fn choose(ws: &Workspace, path: &str) {
    let rows = |level: usize| -> Vec<MenuItem> {
        match level {
            0 => ws.get_ctx_items().iter().collect(),
            1 => ws.get_sub_items().iter().collect(),
            _ => ws.get_sub2_items().iter().collect(),
        }
    };
    let names = |level: usize| rows(level).iter().map(|m| m.label.to_string()).collect::<Vec<_>>();
    let parts: Vec<&str> = path.trim_end_matches('>').split('>').collect();
    for (level, name) in parts.iter().enumerate() {
        let Some(i) = rows(level).iter().position(|m| m.label.starts_with(name)) else {
            return eprintln!("choose {path}: no {name} in {:?}", names(level));
        };
        if level + 1 < parts.len() || path.ends_with('>') {
            ws.invoke_ctx_hover(level as i32, i as i32);
        } else if level == 0 {
            ws.invoke_ctx_run(i as i32);
        } else {
            ws.invoke_ctx_run_sub(level as i32, i as i32);
        }
    }
    if path.ends_with('>') {
        eprintln!("choose {path}: {:?}", names(parts.len()));
    }
}
