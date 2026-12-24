//! Adding a sync server: the window that asks for its address, then for an email and password.
//! It opens by itself when this computer has no server, unless Don't remind me was ticked, and
//! from Settings → Account.

use super::{ServerSetup, SettingsData, Workspace};
use crate::account::{Job, View};
use crate::ui::Ui;
use slint::ComponentHandle;
use std::cell::Cell;
use std::sync::Arc;

thread_local! {
    /// Ask for a server once the saved sign-in has been read (once each time Church Show opens).
    static ASK: Cell<bool> = const { Cell::new(false) };
}

fn show(ws: &Workspace, step: i32, from_settings: bool) {
    let g = ws.global::<ServerSetup>();
    g.set_step(step);
    g.set_from_settings(from_settings);
    g.set_dont_remind(false);
    g.set_address(ws.global::<SettingsData>().get_acct_server());
    g.set_open(true);
}

pub(super) fn wire(ui: &Arc<Ui>, ws: &Workspace) {
    ASK.set(!ui.native_settings().skip_server_setup);
    let g = ws.global::<ServerSetup>();
    {
        let (acct, weak) = (ui.account.clone(), ws.as_weak());
        g.on_connect(move || {
            if let Some(ws) = weak.upgrade() {
                acct.connect(ws.global::<ServerSetup>().get_address().to_string());
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_close(move || {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<ServerSetup>();
            if g.get_dont_remind() {
                ui.native_skip_server_setup();
            }
            g.set_open(false);
            ws.global::<SettingsData>().set_acct_in_pw(Default::default());
            ui.account.clear_error();
        });
    }
    {
        let (acct, weak) = (ui.account.clone(), ws.as_weak());
        g.on_add(move || {
            if let Some(ws) = weak.upgrade() {
                acct.clear_error();
                show(&ws, 0, true);
            }
        });
    }
    {
        let acct = ui.account.clone();
        g.on_remove(move || acct.remove_server());
    }
}

/// Follows the account: asks for a server at the start, goes on to signing in once the server
/// answers, and closes when signed in.
pub(super) fn follow(ws: &Workspace, v: &View, finished: Option<Job>) {
    let g = ws.global::<ServerSetup>();
    if v.busy.is_none() && ASK.replace(false) && v.server.is_empty() && !g.get_open() && !ws.get_presenting() {
        show(ws, 0, false);
    }
    if !g.get_open() {
        return;
    }
    match finished {
        Some(Job::Connecting) => g.set_step(1),
        Some(Job::SigningIn) => g.set_open(false),
        // Signed in, but the account couldn't be loaded: Settings → Account says so.
        _ if v.signed_in => g.set_open(false),
        _ => {}
    }
}
