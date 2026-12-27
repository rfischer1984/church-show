//! The update window and the top bar's Update button: shown for Check for Updates, and
//! when a new version is found while nothing is on a screen. While something is live it
//! never pops up, and installing waits until quit. The open/close rules are `Window`.

use super::{UpdAct, UpdBtn, Workspace};
use crate::ui::Ui;
use crate::updates::{current_version, Kind, View, When};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::sync::Arc;

/// When the update window is open.
#[derive(Default)]
struct Window {
    open: bool,
    /// The offer or result the user closed (kind + version); it doesn't open by itself again.
    dismissed: Option<(Kind, String)>,
}

impl Window {
    /// Follows the updater. Opens by itself (for news, or to follow what the user started)
    /// only while nothing is on a screen; once open it stays open until closed.
    fn follow(&mut self, v: &View, live: bool) {
        let mine = self.dismissed.as_ref().is_some_and(|(k, ver)| *k == v.kind && *ver == v.version);
        match v.kind {
            Kind::Idle => { self.open = false; self.dismissed = None; },
            Kind::Restarting => self.open = true,
            _ if !live && !mine && (v.asked || (v.kind == Kind::Available && !v.quiet)) => self.open = true,
            _ => {}
        }
    }

    /// Closed by the user.
    fn close(&mut self, v: &View) {
        self.open = false;
        self.dismissed = Some((v.kind, v.version.clone()));
    }
}

thread_local! {
    static WINDOW: RefCell<Window> = RefCell::new(Window::default());
    static LAST: RefCell<Option<(View, bool)>> = const { RefCell::new(None) };
}

fn mb(n: u64) -> String {
    let m = n as f64 / 1e6;
    if n < 10_000_000 { format!("{m:.1} MB") } else { format!("{m:.0} MB") }
}

pub(super) fn wire(ui: &Arc<Ui>, ws: &Workspace) {
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_upd_act(move |act| {
            let Some(ws) = weak.upgrade() else { return };
            act_on(&ui, &ws, act);
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_upd_show(move || {
            if let Some(ws) = weak.upgrade() {
                show(&ui, &ws);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.global::<super::SettingsData>().on_check_updates(move || {
            ui.updater.check(true);
            if let Some(ws) = weak.upgrade() {
                show(&ui, &ws);
            }
        });
    }
}

fn act_on(ui: &Ui, ws: &Workspace, act: UpdAct) {
    let close = |tell: bool| {
        let v = ui.updater.view();
        WINDOW.with_borrow_mut(|w| w.close(&v));
        if tell {
            ui.updater.dismiss();
        }
        refresh(ui, ws);
    };
    match act {
        UpdAct::Later => close(true),
        UpdAct::Hide => close(false),
        UpdAct::Skip => {
            WINDOW.with_borrow_mut(|w| w.open = false);
            ui.updater.skip();
        }
        UpdAct::InstallNow => ui.updater.install(When::Now),
        UpdAct::InstallOnQuit => ui.updater.install(When::OnQuit),
        UpdAct::Cancel => ui.updater.cancel(),
        UpdAct::Retry => ui.updater.retry(),
        UpdAct::None => {}
    }
}

/// Check for Updates or the Update button: open the window.
pub(super) fn show(ui: &Ui, ws: &Workspace) {
    WINDOW.with_borrow_mut(|w| w.open = true);
    refresh(ui, ws);
}

fn refresh(ui: &Ui, ws: &Workspace) {
    LAST.with_borrow_mut(|l| *l = None);
    update(ws, &ui.updater.view(), ui.live());
}

/// The buttons on the right (main one last).
pub(super) fn buttons(kind: Kind, live: bool) -> Vec<UpdBtn> {
    let choices = match kind {
        Kind::Available => vec![
            ("Remind me later", UpdAct::Later, false),
            ("Install after I quit", UpdAct::InstallOnQuit, live),
            ("Install and restart", UpdAct::InstallNow, !live),
        ],
        Kind::Downloading => vec![("Cancel Download", UpdAct::Cancel, false), ("Hide", UpdAct::Hide, true)],
        Kind::Waiting if live => vec![("OK", UpdAct::Later, true)],
        Kind::Waiting => vec![("Restart Now", UpdAct::InstallNow, false), ("OK", UpdAct::Later, true)],
        Kind::Failed => vec![("OK", UpdAct::Later, false), ("Try Again", UpdAct::Retry, true)],
        Kind::UpToDate => vec![("OK", UpdAct::Later, true)],
        Kind::Idle | Kind::Checking | Kind::Installing | Kind::Restarting => vec![],
    };
    choices.into_iter().map(|(label, act, primary)| UpdBtn {
        label: label.into(), act, primary, enabled: act != UpdAct::InstallNow || !live,
    }).collect()
}

/// What Esc (and clicking outside) does.
fn close_act(kind: Kind) -> UpdAct {
    match kind {
        Kind::Downloading => UpdAct::Hide,
        Kind::Installing | Kind::Restarting => UpdAct::None,
        _ => UpdAct::Later,
    }
}

pub(super) fn update(ws: &Workspace, v: &View, live: bool) {
    let now = (v.clone(), live);
    if LAST.with_borrow(|l| l.as_ref() == Some(&now)) {
        return;
    }
    LAST.with_borrow_mut(|l| *l = Some(now));
    WINDOW.with_borrow_mut(|w| w.follow(v, live));
    let open = WINDOW.with_borrow(|w| w.open);
    let news = matches!(v.kind, Kind::Available | Kind::Downloading | Kind::Installing | Kind::Waiting);
    ws.set_upd_badge(news);
    ws.set_upd_chip(match v.kind {
        _ if !news || open => String::new(),
        Kind::Downloading if v.size > 0 => format!("{}%", 100 * v.done / v.size),
        Kind::Waiting => "Ready".into(),
        _ => "Update".into(),
    }
    .into());
    ws.set_upd_open(open);
    if !open {
        return;
    }
    let version = &v.version;
    let title = match v.kind {
        Kind::Checking => "Checking for updates…".into(),
        Kind::UpToDate => "Church Show is up to date".into(),
        Kind::Available => format!("Church Show {version} is available"),
        Kind::Downloading => format!("Downloading Church Show {version}…"),
        Kind::Installing => format!("Getting Church Show {version} ready…"),
        Kind::Waiting => format!("Church Show {version} is ready"),
        Kind::Restarting => format!("Restarting into Church Show {version}"),
        Kind::Failed if v.failed_check => "Couldn't check for updates".into(),
        Kind::Failed => "Update didn't work".into(),
        Kind::Idle => String::new(),
    };
    let current = current_version();
    let sub = match v.kind {
        Kind::UpToDate => format!("You have the latest version ({current})."),
        Kind::Available if live => format!("You have {current}. Something is on a screen. You can install after quitting Church Show."),
        Kind::Available => format!("You have {current}. The download is {}.", mb(v.size)),
        Kind::Downloading => format!("{} of {}. You can keep working.", mb(v.done), mb(v.size)),
        Kind::Installing => "This takes a few seconds.".into(),
        Kind::Waiting => "It installs when you quit Church Show. Your screens keep running until then.".into(),
        Kind::Restarting => "Church Show will ask to save, then reopen.".into(),
        Kind::Failed => v.message.clone(),
        Kind::Idle | Kind::Checking => String::new(),
    };
    ws.set_upd_title(title.into());
    ws.set_upd_sub(sub.into());
    ws.set_upd_icon(match v.kind {
        Kind::UpToDate | Kind::Waiting => "check_circle",
        Kind::Failed => "error_outline",
        _ => "system_update_alt",
    }
    .into());
    ws.set_upd_danger(v.kind == Kind::Failed);
    ws.set_upd_busy(matches!(v.kind, Kind::Downloading | Kind::Installing | Kind::Restarting));
    ws.set_upd_close(close_act(v.kind));
    ws.set_upd_show_bar(v.kind == Kind::Downloading);
    ws.set_upd_progress(if v.size > 0 { v.done as f32 / v.size as f32 } else { 0.0 });
    let notes = if v.kind == Kind::Available { short_notes(&v.notes) } else { Vec::new() };
    ws.set_upd_notes(ModelRc::new(VecModel::from(notes)));
    ws.set_upd_can_skip(v.kind == Kind::Available);
    let btns = buttons(v.kind, live);
    ws.set_upd_primary(btns.iter().find(|b| b.primary && b.enabled).map_or(UpdAct::None, |b| b.act));
    ws.set_upd_buttons(ModelRc::new(VecModel::from(btns)));
}

/// Release notes, shortened to a dozen lines so the buttons stay in view.
fn short_notes(md: &str) -> Vec<super::ClLine> {
    let mut lines = super::settings::md_lines(md);
    if lines.len() > 12 {
        lines.truncate(12);
        lines.push(super::ClLine { kind: 3, text: "…and more in the changelog after you update.".into(), ..Default::default() });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(kind: Kind, asked: bool) -> View {
        View { kind, version: "9.9.9".into(), notes: String::new(), size: 10, done: 0, message: String::new(), failed_check: false, asked, quiet: false }
    }

    #[test]
    fn news_opens_only_when_nothing_is_live() {
        let mut w = Window::default();
        w.follow(&view(Kind::Available, false), true);
        assert!(!w.open, "never pops up during a service");
        w.follow(&view(Kind::Available, false), false);
        assert!(w.open, "opens once the screens are clear");
    }

    #[test]
    fn a_quiet_offer_waits_for_the_update_button() {
        let mut w = Window::default();
        let quiet = View { quiet: true, ..view(Kind::Available, false) };
        w.follow(&quiet, false);
        assert!(!w.open);
        w.open = true; // The Update button.
        w.follow(&quiet, false);
        assert!(w.open);
        w.close(&quiet);
        w.follow(&View { quiet: true, ..view(Kind::Downloading, true) }, false);
        assert!(w.open, "what the user started shows");
    }

    #[test]
    fn closed_offers_stay_closed_but_new_steps_open() {
        let mut w = Window::default();
        w.follow(&view(Kind::Available, false), false);
        w.close(&view(Kind::Available, false));
        w.follow(&view(Kind::Available, false), false);
        assert!(!w.open, "the same offer doesn't reopen");
        w.follow(&view(Kind::Downloading, true), false);
        assert!(w.open, "something the user started shows");
        w.close(&view(Kind::Downloading, true));
        w.follow(&view(Kind::Downloading, true), false);
        assert!(!w.open, "Hide keeps it hidden while downloading");
        w.follow(&view(Kind::Waiting, true), false);
        assert!(w.open, "ready: shown");
    }

    #[test]
    fn remind_later_allows_the_next_check_to_offer_the_same_version() {
        let mut w = Window::default();
        let offer = view(Kind::Available, false);
        w.follow(&offer, false);
        w.close(&offer);
        w.follow(&offer, false);
        assert!(!w.open, "the dismissed offer stays closed");
        w.follow(&view(Kind::Idle, false), false);
        w.follow(&view(Kind::Checking, false), false);
        w.follow(&offer, true);
        assert!(!w.open, "the next reminder never interrupts a service");
        w.follow(&offer, false);
        assert!(w.open, "the next check reminds again once nothing is live");
    }

    #[test]
    fn automatic_checks_stay_quiet() {
        let mut w = Window::default();
        for k in [Kind::Checking, Kind::UpToDate, Kind::Failed] {
            w.follow(&view(k, false), false);
            assert!(!w.open, "{k:?}");
        }
        w.follow(&view(Kind::Restarting, true), true);
        assert!(w.open, "restarting always shows");
        w.follow(&view(Kind::Idle, false), false);
        assert!(!w.open);
    }

    #[test]
    fn offers_both_install_times_and_a_reminder() {
        for live in [false, true] {
            let b = buttons(Kind::Available, live);
            assert_eq!(b.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
                vec!["Remind me later", "Install after I quit", "Install and restart"]);
            assert_eq!(b[0].act, UpdAct::Later);
            assert_eq!(b[1].act, UpdAct::InstallOnQuit);
            assert!(b[0].enabled && b[1].enabled);
            assert_eq!(b[2].act, UpdAct::InstallNow);
            assert_eq!(b[2].enabled, !live);
            assert_eq!(b.iter().find(|b| b.primary).unwrap().act,
                if live { UpdAct::InstallOnQuit } else { UpdAct::InstallNow });
        }
    }

    #[test]
    fn every_offer_has_a_main_button_and_a_way_out() {
        for live in [false, true] {
            for k in [Kind::Available, Kind::Downloading, Kind::Waiting, Kind::Failed, Kind::UpToDate] {
                let b = buttons(k, live);
                assert_eq!(b.iter().filter(|b| b.primary && b.enabled).count(), 1, "{k:?}");
                assert_ne!(close_act(k), UpdAct::None, "{k:?}");
            }
        }
        assert!(buttons(Kind::Available, true).iter().all(|b| b.act != UpdAct::InstallNow || !b.enabled), "no restart offered during a service");
        assert!(buttons(Kind::Waiting, true).iter().all(|b| b.act != UpdAct::InstallNow || !b.enabled));
    }
}
