//! The Go live button, the question at the bottom and Settings → Streaming (the rules are in vmix.rs).

use super::settings::pending;
use super::{fail, menus, SettingsData, VmixRow, Workspace};
use crate::vmix::{self, Cmd, InputRef, Nudge, Shows};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::time::Instant;

thread_local! {
    static TIMER: slint::Timer = slint::Timer::default();
}

/// What the Settings page shows.
pub(super) fn fill(ws: &Workspace) {
    let c = pending::vmix();
    let g = ws.global::<SettingsData>();
    let name = |i: &Option<InputRef>| i.as_ref().map(|i| i.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Not set".into());
    g.set_vm_software(c.software.label().into());
    g.set_vm_obs(c.software == vmix::Software::Obs);
    g.set_vm_off(c.software == vmix::Software::Off);
    g.set_vm_mac(cfg!(target_os = "macos"));
    g.set_vm_host(c.host.as_str().into());
    g.set_vm_port(c.port.to_string().into());
    g.set_vm_camera(name(&c.camera).into());
    g.set_vm_slides(name(&c.slides).into());
    g.set_vm_sound(name(&c.sound).into());
    g.set_vm_hold(name(&c.hold).into());
    g.set_vm_rows(ModelRc::new(VecModel::from(c.rows.iter().map(|r| VmixRow { section: r.section.as_str().into(), shows: r.shows.label().into(), sound: r.sound }).collect::<Vec<_>>())));
}

fn change(ws: &Workspace, f: impl FnOnce(&mut vmix::Config)) {
    pending::change_vmix(ws, f);
    fill(ws);
}

/// Sets the input for a role ("camera", "slides", "sound" or "hold").
pub(super) fn set_role(ws: &Workspace, role: &str, input: Option<InputRef>) {
    let role = role.to_string();
    change(ws, move |c| match role.as_str() {
        "camera" => c.camera = input,
        "slides" => c.slides = input,
        "sound" => c.sound = input,
        _ => c.hold = input,
    });
}

fn pick_menu(ws: &Workspace, role: &str, x: f32, y: f32) {
    let inputs = vmix::handle().inputs();
    let mut items: Vec<(String, Option<menus::Then>)> = Vec::new();
    if inputs.is_empty() {
        items.push(("#Press Test to read vMix's inputs".into(), None));
    }
    for i in inputs {
        let (role, r) = (role.to_string(), InputRef { key: i.key.clone(), title: i.title.clone() });
        items.push(menus::item(&format!("{}  ·  {}", i.number, i.title), move |ws: &Workspace| set_role(ws, &role, Some(r))));
    }
    let role = role.to_string();
    items.push(menus::line());
    items.push(menus::item("Not set", move |ws: &Workspace| set_role(ws, &role, None)));
    menus::open_menu(ws, x, y, items);
}

fn shows_menu(ws: &Workspace, index: usize, x: f32, y: f32) {
    let now = pending::vmix().rows.get(index).map(|r| r.shows);
    let items = Shows::ALL
        .into_iter()
        .map(|s| {
            menus::item(&format!("{}{}", if Some(s) == now { "✓ " } else { "" }, s.label()), move |ws: &Workspace| {
                change(ws, |c| {
                    if let Some(r) = c.rows.get_mut(index) {
                        r.shows = s;
                    }
                })
            })
        })
        .collect();
    menus::open_menu(ws, x, y, items);
}

/// The Go live button's right-click menu.
fn button_menu(ws: &Workspace, x: f32, y: f32) {
    let s = vmix::handle().get();
    let mut items: Vec<(String, Option<menus::Then>)> = Vec::new();
    if s.reachable {
        if s.state.recording {
            items.push(menus::item("Stop Recording", |_| vmix::handle().send(Cmd::StopRecording)));
        } else {
            items.push(menus::item("Start Recording", |_| vmix::handle().send(Cmd::StartRecording)));
        }
    } else {
        items.push(("#vMix isn't reachable".into(), None));
    }
    items.push(menus::line());
    items.push(menus::item("Streaming settings…", |ws: &Workspace| super::settings::open_at(ws, super::settings::page::VMIX)));
    menus::open_menu(ws, x, y, items);
}

/// A click on Go live: start the countdown, cancel it, or (while live) ask first.
pub(super) fn click(ws: &Workspace) {
    let h = vmix::handle();
    let s = h.get();
    if s.software != vmix::Software::Vmix {
        return;
    }
    match vmix::button(&s, Instant::now()).kind {
        0 => ws.set_status("vMix isn't reachable. Church Show keeps trying. Check that vMix is running with Web Controller turned on in vMix's Settings.".into()),
        1 => h.begin_countdown(Instant::now()),
        // "Starting…": the stream is on its way; a click changes nothing.
        2 if s.countdown_until.is_none() => {}
        2 => h.cancel_countdown(),
        _ => menus::ask(ws, "Stop the live stream?\nViewers stop seeing the service.", "Stop", |_| vmix::handle().send(Cmd::StopStream)),
    }
    update(ws);
}

pub(super) fn answer_nudge(ws: &Workspace, yes: bool) {
    let h = vmix::handle();
    let n = h.get().nudge;
    h.set_nudge(None);
    if yes {
        match n {
            Some(Nudge::GoLive) => h.begin_countdown(Instant::now()),
            Some(Nudge::Stop) => h.send(Cmd::StopStream),
            None => {}
        }
    }
    update(ws);
}

/// The button, the question and the test result, from what vMix last said (called a few times a second).
pub(super) fn update(ws: &Workspace) {
    let h = vmix::handle();
    let now = Instant::now();
    h.tick(now);
    let s = h.get();
    let b = vmix::button(&s, now);
    ws.set_gl_on(s.software != vmix::Software::Off);
    ws.set_gl_kind(b.kind as i32);
    ws.set_gl_label(b.label.as_str().into());
    // A question that no longer fits (already live, or not live any more) goes away by itself.
    let stale = match s.nudge {
        Some(Nudge::GoLive) => s.state.streaming || s.countdown_until.is_some() || !s.reachable,
        Some(Nudge::Stop) => !s.state.streaming,
        None => false,
    };
    if stale {
        h.set_nudge(None);
    }
    let n = s.nudge.filter(|_| !stale);
    ws.set_nudge_text(n.map_or("", Nudge::text).into());
    ws.set_nudge_yes(n.map_or("", Nudge::yes).into());
    if let Some(p) = h.take_problem() {
        fail(ws, p);
    }
    if let Some(t) = s.test {
        let g = ws.global::<SettingsData>();
        g.set_vm_test(t.map_or_else(|e| e, |(ok, _)| ok).into());
    }
}

pub(super) fn wire(ws: &Workspace) {
    ws.global::<SettingsData>().set_stream_feature(vmix::FEATURE);
    let weak = ws.as_weak();
    ws.on_go_live_click(move || {
        if let Some(ws) = weak.upgrade() {
            click(&ws);
        }
    });
    let weak = ws.as_weak();
    ws.on_go_live_menu(move |x, y| {
        if let Some(ws) = weak.upgrade() {
            button_menu(&ws, x, y);
        }
    });
    let weak = ws.as_weak();
    ws.on_nudge_answer(move |yes| {
        if let Some(ws) = weak.upgrade() {
            answer_nudge(&ws, yes);
        }
    });
    let g = ws.global::<SettingsData>();
    let weak = ws.as_weak();
    g.on_vm_software_pick(move |x, y| {
        let Some(ws) = weak.upgrade() else { return };
        let now = pending::vmix().software;
        let items = [vmix::Software::Off, vmix::Software::Vmix, vmix::Software::Obs]
            .into_iter()
            .map(|s| menus::item(&format!("{}{}", if s == now { "✓ " } else { "" }, s.label()), move |ws: &Workspace| change(ws, |c| c.software = s)))
            .collect();
        menus::open_menu(&ws, x, y, items);
    });
    let weak = ws.as_weak();
    g.on_vm_host_edit(move |t| {
        if let Some(ws) = weak.upgrade() {
            change(&ws, |c| c.host = t.trim().to_string());
        }
    });
    let weak = ws.as_weak();
    g.on_vm_port_edit(move |t| {
        let Some(ws) = weak.upgrade() else { return };
        match t.trim().parse::<u16>() {
            Ok(p) if p > 0 => change(&ws, |c| c.port = p),
            _ => {
                fail(&ws, "The vMix port is a number such as 8088.");
                fill(&ws);
            }
        }
    });
    let weak = ws.as_weak();
    g.on_vm_pick(move |role, x, y| {
        if let Some(ws) = weak.upgrade() {
            pick_menu(&ws, &role, x, y);
        }
    });
    let weak = ws.as_weak();
    g.on_vm_test_now(move || {
        let Some(ws) = weak.upgrade() else { return };
        let g = ws.global::<SettingsData>();
        g.set_vm_test("Testing…".into());
        vmix::handle().start_test(pending::vmix());
    });
    let weak = ws.as_weak();
    g.on_vm_row_shows(move |i, x, y| {
        if let Some(ws) = weak.upgrade() {
            shows_menu(&ws, i as usize, x, y);
        }
    });
    let weak = ws.as_weak();
    g.on_vm_row_sound(move |i| {
        if let Some(ws) = weak.upgrade() {
            change(&ws, |c| {
                if let Some(r) = c.rows.get_mut(i as usize) {
                    r.sound = !r.sound;
                }
            });
        }
    });
    let weak = ws.as_weak();
    g.on_vm_row_add(move |t| {
        let Some(ws) = weak.upgrade() else { return };
        let name: String = t.trim().chars().take(60).collect();
        if !name.is_empty() {
            change(&ws, |c| {
                if c.row_for(&name).is_none() {
                    c.rows.push(vmix::Row { section: name, ..Default::default() });
                }
            });
        }
    });
    let weak = ws.as_weak();
    g.on_vm_row_remove(move |i| {
        if let Some(ws) = weak.upgrade() {
            change(&ws, |c| {
                if (i as usize) < c.rows.len() {
                    c.rows.remove(i as usize);
                }
            });
        }
    });
    // The button follows vMix a few times a second.
    let weak = ws.as_weak();
    TIMER.with(|t| {
        t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(250), move || {
            if let Some(ws) = weak.upgrade() {
                update(&ws);
            }
        })
    });
}
