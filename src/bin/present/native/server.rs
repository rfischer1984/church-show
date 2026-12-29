//! Adding a sync server: the window that lists the servers on this network and asks for an address,
//! then for an email and password. A server on the local network has its Server Code compared first.
//! It opens by itself when this computer has no server, unless Don't remind me was ticked, and
//! from Settings → Account.

use super::{NearbyServer, ServerSetup, SettingsData, Workspace};
use crate::account::{CheckFor, Job, View};
use crate::localserver::{self, Met, ServerKey};
use crate::ui::Ui;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

thread_local! {
    /// Ask for a server once the saved sign-in has been read (once each time Church Show opens).
    static ASK: Cell<bool> = const { Cell::new(false) };
    /// The servers in the list.
    static NEARBY: RefCell<Vec<Met>> = const { RefCell::new(Vec::new()) };
}

fn show(ws: &Workspace, step: i32, from_settings: bool) {
    let g = ws.global::<ServerSetup>();
    g.set_same_server(ws.global::<SettingsData>().get_acct_signed_in());
    g.set_step(step);
    g.set_from_settings(from_settings);
    g.set_dont_remind(false);
    // Signed in, it's another address that's asked for.
    g.set_address(if g.get_same_server() { Default::default() } else { ws.global::<SettingsData>().get_acct_address() });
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
            ui.account.forget_check();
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
        g.on_pick(move |key| {
            if let Ok(key) = ServerKey::try_from(key.to_string()) {
                acct.connect_nearby(key);
            }
        });
    }
    {
        let acct = ui.account.clone();
        g.on_check_again(move || acct.check_again());
    }
    {
        let acct = ui.account.clone();
        g.on_code_matches(move || acct.code_matches());
    }
    {
        let (acct, weak) = (ui.account.clone(), ws.as_weak());
        g.on_back(move || {
            acct.forget_check();
            acct.clear_error();
            if let Some(ws) = weak.upgrade() {
                let g = ws.global::<ServerSetup>();
                g.set_step(0);
                g.set_open(!acct.view().signed_in);
            }
        });
    }
    {
        let acct = ui.account.clone();
        g.on_remove(move || acct.remove_server());
    }
}

/// Keeps the list of servers on this network up to date while the window is open.
pub(super) fn list_nearby(ui: &Ui, ws: &Workspace) {
    let g = ws.global::<ServerSetup>();
    if !g.get_open() {
        return;
    }
    // The first connection on the network can make a Mac ask for permission, so not while presenting.
    if !ws.get_presenting() {
        ui.account.connection.nearby.look_around();
    }
    let now = ui.account.connection.nearby.servers();
    if NEARBY.with_borrow(|shown| *shown == now) && g.get_nearby().row_count() == now.len() {
        return;
    }
    let rows: Vec<NearbyServer> = now
        .iter()
        .map(|m| {
            let title = if m.title.is_empty() { "Church Show Sync" } else { &m.title };
            NearbyServer { key: String::from(m.key).into(), title: title.into(), address: localserver::shown(m.at).into() }
        })
        .collect();
    g.set_nearby(ModelRc::new(VecModel::from(rows)));
    NEARBY.replace(now);
}

/// Follows the account: asks for a server at the start, goes on to signing in once the server
/// answers, and closes when signed in.
pub(super) fn follow(ws: &Workspace, v: &View, finished: Option<Job>) {
    let g = ws.global::<ServerSetup>();
    if v.busy.is_none() && ASK.replace(false) && v.server.is_none() && !g.get_open() && !ws.get_presenting() {
        show(ws, 0, false);
    }
    // Settings → Account asked for the new Server Code.
    if !g.get_open() && finished == Some(Job::Connecting) && v.signed_in && v.check.is_some() {
        show(ws, 2, true);
    }
    if !g.get_open() {
        return;
    }
    match finished {
        Some(Job::Connecting) => match &v.check {
            Some(check) => {
                g.set_check_title(if check.met.title.is_empty() { "A sync server".into() } else { check.met.title.as_str().into() });
                g.set_check_address(localserver::shown(check.met.at).into());
                g.set_check_code(check.code.as_str().into());
                g.set_check_kind(match check.why {
                    CheckFor::New => 0,
                    CheckFor::Changed => 1,
                    CheckFor::Twin => 2,
                });
                g.set_step(2);
            }
            None if v.signed_in => g.set_open(false),
            None => g.set_step(1),
        },
        Some(Job::SigningIn) => g.set_open(false),
        // Signed in, but the account couldn't be loaded: Settings → Account says so.
        _ if v.signed_in && !g.get_same_server() => g.set_open(false),
        _ => {}
    }
}
