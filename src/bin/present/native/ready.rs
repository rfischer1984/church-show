//! "Ready to present?" (docs/readiness.md): Check opens it any time. Its buttons never change a file.
//! With Settings → General → Check the service automatically on, Present checks the open service first (opening
//! this sheet only when something isn't ready) and the same check runs in the background (never while presenting),
//! marking the Check button. Off (the default), the check runs only when Check is clicked.

use super::menus::Ui;
use super::{ReadyCard, State, Workspace};
use crate::Ev;
use crate::proxy::Proxy;
use crate::readiness::{Fix, Level, Report};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long after a service opens or changes the automatic check runs, and how often it runs again.
const SOON: Duration = Duration::from_millis(1500);
const EVERY: Duration = Duration::from_secs(5 * 60);

static CHECKING: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SOON_TIMER: slint::Timer = slint::Timer::default();
    static EVERY_TIMER: slint::Timer = slint::Timer::default();
    /// The service the automatic check is for; a result for any other is dropped.
    static OPEN: RefCell<String> = RefCell::default();
    /// Services whose problems the status line already told about (once per service until they're fixed).
    static TOLD: RefCell<HashSet<String>> = RefCell::default();
}

fn level(l: Level) -> i32 {
    match l {
        Level::Ready => 0,
        Level::Warning => 1,
        Level::Critical => 2,
    }
}

fn check(ui: &Ui, state: &Rc<RefCell<State>>) -> Report {
    let src = state.borrow().current.clone().unwrap_or_default();
    ui.native_readiness(&src)
}

fn show(ws: &Workspace, report: &Report, fixes: &RefCell<Vec<Option<Fix>>>) {
    let cards = report.cards();
    *fixes.borrow_mut() = cards.iter().map(|c| c.fix.clone()).collect();
    let rows: Vec<ReadyCard> = cards
        .iter()
        .map(|c| ReadyCard { level: level(c.level), title: c.title.clone().into(), detail: c.detail.clone().into(), fix: c.fix.as_ref().map_or("", Fix::label).into() })
        .collect();
    ws.set_ready_title(report.title.clone().into());
    ws.set_ready_chip(report.chip().into());
    ws.set_ready_level(level(report.level()));
    ws.set_ready_go(report.go_label().into());
    ws.set_ready_cards(ModelRc::new(VecModel::from(rows)));
    ws.set_ready_dot(level(report.level()));
    ws.set_ready_open(true);
}

/// The service part of a source ("op:id#section" is the service "op:id").
fn service(src: &str) -> &str {
    src.split_once('#').map_or(src, |(list, _)| list)
}

/// Runs the automatic check shortly (after a service opens or changes). Repeated calls wait for the last one.
pub(super) fn soon(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    OPEN.with(|o| *o.borrow_mut() = service(state.borrow().current.as_deref().unwrap_or_default()).to_string());
    let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
    SOON_TIMER.with(|t| {
        t.start(slint::TimerMode::SingleShot, SOON, move || {
            if let Some(ws) = weak.upgrade() {
                auto(&ui, &ws, &state);
            }
        })
    });
}

/// The automatic check: off in settings, while presenting or with the sheet open it does nothing.
/// The check reads files and lays out the words, so it runs on its own thread.
fn auto(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    if !ui.native_settings().auto_check {
        ws.set_ready_dot(0);
        return;
    }
    if ws.get_presenting() || ws.get_ready_open() || CHECKING.swap(true, Ordering::AcqRel) {
        return;
    }
    let src = state.borrow().current.clone().unwrap_or_default();
    OPEN.with(|o| *o.borrow_mut() = service(&src).to_string());
    let (ui, weak) = (ui.clone(), ws.as_weak());
    std::thread::spawn(move || {
        let report = ui.native_readiness(&src);
        CHECKING.store(false, Ordering::Release);
        let _ = weak.upgrade_in_event_loop(move |ws| {
            let src = service(&src);
            if OPEN.with(|o| *o.borrow() != src) {
                // Another service opened while this one was being checked: check that one.
                SOON_TIMER.with(slint::Timer::restart);
                return;
            }
            if ws.get_ready_open() {
                return;
            }
            ws.set_ready_dot(level(report.level()));
            let notice = report.notice();
            TOLD.with(|t| {
                let mut told = t.borrow_mut();
                match notice {
                    Some(text) if told.insert(src.to_string()) => ws.set_status(text.into()),
                    Some(_) => {}
                    None => {
                        told.remove(src);
                    }
                }
            });
        });
    });
}

/// Turns the screens on (and starts the open service's lanes).
fn go(proxy: &Proxy, state: &Rc<RefCell<State>>, on: bool) {
    let _ = proxy.send_event(Ev::Output(on));
    // Presenting with a service open: its lanes start (with its first section until Main shows one of its slides).
    if let Some(id) = state.borrow().current.as_deref().and_then(|c| c.strip_prefix("op:")).filter(|_| on) {
        let _ = proxy.send_event(Ev::ServiceLive(id.to_string()));
    }
}

/// The item at `position` in the open service, picked and scrolled into view.
fn show_item(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, position: usize) {
    let Some(current) = state.borrow().current.clone() else { return };
    let src = current.split_once('#').map_or(current.as_str(), |(list, _)| list);
    let Some(list) = src.strip_prefix("op:").and_then(crate::oplist::find) else { return };
    let sections = list.sections();
    let Some(s) = sections.iter().find(|s| s.items.contains(&position)).or_else(|| sections.iter().find(|s| s.at == Some(position))) else { return };
    super::services::click_item(ui, ws, state, &format!("it:{src}#{}|{position}", s.key()));
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    let fixes: Rc<RefCell<Vec<Option<Fix>>>> = Rc::default();
    // SuiteSpot's Ready to present? asks this computer to run its own check.
    {
        let ui = ui.clone();
        crate::readiness::set_runner(move |src| ui.native_readiness(src));
    }
    {
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        EVERY_TIMER.with(|t| {
            t.start(slint::TimerMode::Repeated, EVERY, move || {
                if let Some(ws) = weak.upgrade() {
                    auto(&ui, &ws, &state);
                }
            })
        });
    }
    // At start too, so the mark is there before anything opens.
    soon(ui, ws, state);
    {
        let (ui, weak, state, proxy, fixes) = (ui.clone(), ws.as_weak(), state.clone(), proxy.clone(), fixes.clone());
        ws.on_present(move |on| {
            let Some(ws) = weak.upgrade() else { return };
            if on && ui.native_settings().auto_check {
                let report = check(&ui, &state);
                if report.level() != Level::Ready {
                    show(&ws, &report, &fixes);
                    return;
                }
            }
            go(&proxy, &state, on);
            if !on {
                soon(&ui, &ws, &state);
            }
        });
    }
    {
        let (ui, weak, state, fixes) = (ui.clone(), ws.as_weak(), state.clone(), fixes.clone());
        ws.on_ready_check(move || {
            let Some(ws) = weak.upgrade() else { return };
            show(&ws, &check(&ui, &state), &fixes);
        });
    }
    {
        let (weak, state, proxy) = (ws.as_weak(), state.clone(), proxy.clone());
        ws.on_ready_go_clicked(move || {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_ready_open(false);
            if !ws.get_presenting() {
                go(&proxy, &state, true);
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_ready_settings(move || {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_ready_open(false);
            super::settings::open_at(&ws, super::settings::page::SCREENS);
        });
    }
    {
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        ws.on_ready_fix(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(fix) = fixes.borrow().get(i as usize).cloned().flatten() else { return };
            match fix {
                Fix::Download(path) => {
                    churchshow::media::download_in_background(path.clone());
                    ws.set_status(format!("Downloading {}. Check again when it's done.", churchshow::media::file_name(&path)).into());
                }
                Fix::Show(position) => {
                    ws.set_ready_open(false);
                    show_item(&ui, &ws, &state, position);
                }
                Fix::ScreenSettings => {
                    ws.set_ready_open(false);
                    super::settings::open_at(&ws, super::settings::page::SCREENS);
                }
                Fix::InstallNdi => churchshow::platform::open("https://ndi.video/tools/"),
                Fix::AudioSettings => {
                    ws.set_ready_open(false);
                    super::settings::open_at(&ws, super::settings::page::AUDIO);
                }
                Fix::SoundSettings => churchshow::platform::open(if cfg!(windows) { "ms-settings:sound" } else { "x-apple.systempreferences:com.apple.Sound-Settings.extension" }),
            }
        });
    }
}
