//! Settings → Account: signing in to the sync server, the password, signed-in computers,
//! and (for admins) everyone's accounts. Follows `Account::view()`.

use super::{AcctDevice, AcctUser, AcctUserAct, PlannerTeam, SettingsData, SyncState, Workspace};
use crate::account::{Job, View};
use crate::connection::{Shown, Via};
use crate::librarysync::{Status, Syncer};
use crate::sync_client::AccountChange;
use crate::ui::Ui;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::sync::Arc;

/// Settings → Account's place in the list.
use super::settings::page::ACCOUNT as ACCOUNT_SECTION;

thread_local! {
    static LAST: RefCell<Option<View>> = const { RefCell::new(None) };
}

fn size(n: u64) -> String {
    match n {
        n if n >= 1_000_000_000 => format!("{:.1} GB", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{:.0} MB", n as f64 / 1e6),
        n if n > 0 => format!("{:.0} KB", (n as f64 / 1e3).max(1.0)),
        _ => "nothing yet".into(),
    }
}

/// "macOS 27.2 · 148.4 GB free" for this computer's row. None when neither is known.
fn this_computer() -> Option<String> {
    let os = crate::thiscomputer::os_label().map(str::to_string);
    let free = crate::thiscomputer::free_space().map(|b| if b == 0 { "no space free".to_string() } else { format!("{} free", size(b)) });
    let parts: Vec<String> = os.into_iter().chain(free).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// How the server is reached: "On your network (192.168.1.20)".
fn via(shown: &Shown) -> String {
    let via = match shown.via {
        Via::Network => format!("On your network ({})", shown.address),
        Via::Internet => format!("Over the internet ({})", shown.address),
        Via::Nothing => "Not in reach right now".into(),
    };
    match &shown.to_save {
        Some(address) => format!("{via}. To use it on your network too, an admin saves {address} as the Web Address under Local Connections on the server's admin page"),
        None => via,
    }
}

/// "just now", "5 minutes ago", "3 days ago".
pub(super) fn ago(t: i64) -> String {
    let now = churchshow::platform::unix_now();
    let s = (now - t).max(0);
    let (n, unit) = match s {
        0..=89 => return "just now".into(),
        90..=3599 => (s / 60, "minute"),
        3600..=86_399 => (s / 3600, "hour"),
        _ => (s / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

fn app_label(app: &str) -> &str {
    match app {
        crate::sync_client::APP_ID => "Church Show",
        "suite-admin" => "SuiteSpot admin page",
        other => other,
    }
}

pub(super) fn wire(ui: &Arc<Ui>, ws: &Workspace) {
    let g = ws.global::<SettingsData>();
    {
        let (sync, acct) = (ui.sync.clone(), ui.account.clone());
        g.on_acct_sync_now(move || {
            acct.look_now();
            sync.poke();
        });
    }
    {
        // The top bar's quick menu.
        let (sync, acct) = (ui.sync.clone(), ui.account.clone());
        ws.on_sync_now(move || {
            acct.look_now();
            sync.poke();
        });
        let (sync, weak) = (ui.sync.clone(), ws.as_weak());
        ws.on_sync_copy(move || copy_sync_message(&weak, &sync));
        let weak = ws.as_weak();
        ws.on_sync_account(move || {
            if let Some(ws) = weak.upgrade() {
                super::settings::open_at(&ws, super::settings::page::ACCOUNT);
            }
        });
    }
    {
        // The whole message, to paste into an email or a chat.
        let (sync, weak) = (ui.sync.clone(), ws.as_weak());
        g.on_acct_sync_copy(move || copy_sync_message(&weak, &sync));
    }
    {
        let weak = ws.as_weak();
        g.on_planner_share(move |enabled, team| {
            let team = (!team.is_empty()).then_some(team.as_str());
            if let Err(error) = crate::teams::set_planner_sharing(enabled, team) {
                if let Some(ws) = weak.upgrade() {
                    ws.global::<SettingsData>().set_planner_status(error.to_string().into());
                }
            } else if let Some(ws) = weak.upgrade() {
                update_planner(&ws);
            }
        });
    }
    let a = || ui.account.clone();
    {
        let (acct, weak) = (a(), ws.as_weak());
        g.on_acct_sign_in(move || {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<SettingsData>();
            acct.sign_in(g.get_acct_in_email().to_string(), g.get_acct_in_pw().to_string());
            g.set_acct_in_pw(SharedString::default());
        });
    }
    {
        let acct = a();
        g.on_acct_sign_out(move || acct.sign_out());
    }
    {
        let (acct, weak) = (a(), ws.as_weak());
        g.on_acct_change_password(move || {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<SettingsData>();
            acct.change_password(g.get_acct_pw_old().to_string(), g.get_acct_pw_new().to_string(), g.get_acct_pw_rep().to_string());
            for set in [SettingsData::set_acct_pw_old, SettingsData::set_acct_pw_new, SettingsData::set_acct_pw_rep] {
                set(&g, SharedString::default());
            }
        });
    }
    {
        let acct = a();
        g.on_acct_remove_device(move |id| acct.remove_device(id.to_string()));
    }
    {
        let (acct, weak) = (a(), ws.as_weak());
        g.on_acct_add(move || {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<SettingsData>();
            acct.add_account(g.get_acct_new_name().to_string(), g.get_acct_new_email().to_string(), g.get_acct_new_pw().to_string(), g.get_acct_new_admin());
        });
    }
    {
        let acct = a();
        g.on_acct_user(move |id, act| {
            let id = id.to_string();
            match act {
                AcctUserAct::Reset => acct.reset_password(id),
                AcctUserAct::TurnOff => acct.change_account(id, AccountChange::TurnOff),
                AcctUserAct::TurnOn => acct.change_account(id, AccountChange::TurnOn),
                AcctUserAct::MakeAdmin => acct.change_account(id, AccountChange::MakeAdmin),
                AcctUserAct::RemoveAdmin => acct.change_account(id, AccountChange::RemoveAdmin),
            }
        });
    }
    {
        let acct = a();
        g.on_acct_made_up_done(move || acct.clear_made_up());
    }
    {
        let (ui, acct, weak) = (ui.clone(), a(), ws.as_weak());
        g.on_section_opened(move |n| {
            if n == ACCOUNT_SECTION {
                acct.refresh();
                if let Some(ws) = weak.upgrade() {
                    super::teams::show_account_team(&ui, &ws);
                }
            }
            if (n == super::settings::page::ALERTS || n == super::settings::page::STAGE)
                && let Some(ws) = weak.upgrade()
            {
                super::screens_settings::fill_alert_settings(&ws);
            }
            if n == super::settings::page::VMIX
                && let Some(ws) = weak.upgrade()
            {
                super::vmixui::fill(&ws);
            }
            if n == super::settings::page::SERVICES
                && let Some(ws) = weak.upgrade()
            {
                super::services::fill_settings(&ws);
                super::services::fill_trivia(&ws);
            }
        });
    }
}

/// Copies the account's state into Settings (skips when nothing changed).
pub(super) fn update(ws: &Workspace, v: &View) {
    if LAST.with_borrow(|l| l.as_ref() == Some(v)) {
        return;
    }
    let last_done = LAST.with_borrow(|l| l.as_ref().and_then(|l| l.done));
    LAST.with_borrow_mut(|l| *l = Some(v.clone()));
    let g = ws.global::<SettingsData>();
    let me = &v.me;
    g.set_acct_signed_in(v.signed_in);
    g.set_acct_server(v.shown.title.as_str().into());
    g.set_acct_address(v.shown.address.as_str().into());
    g.set_acct_via(via(&v.shown).into());
    g.set_acct_changed(v.shown.changed);
    // The Sync button and Team libraries show once this computer has a sync server.
    g.set_sync_feature(v.server.is_some());
    g.set_acct_name(me.user.name.as_str().into());
    g.set_acct_email(me.user.email.as_str().into());
    g.set_acct_admin(me.user.admin);
    g.set_acct_storage(match me.storage.limit {
        Some(limit) => format!("{} of {}", size(me.storage.used), size(limit)),
        None => format!("{} (no limit)", size(me.storage.used)),
    }
    .into());
    g.set_acct_working(v.busy.is_some());
    g.set_acct_busy(v.busy.map(Job::label).unwrap_or_default().into());
    g.set_acct_error(v.error.clone().unwrap_or_default().into());
    g.set_acct_notice(v.notice.clone().unwrap_or_default().into());
    let devices: Vec<AcctDevice> = me
        .devices
        .iter()
        .map(|d| {
            let this = d.id == me.device_id;
            // This computer: its operating system and free space (what the sync server is told) instead of "last used".
            let about = this.then(this_computer).flatten().unwrap_or_else(|| format!("last used {}", ago(d.last_seen)));
            AcctDevice { id: d.id.as_str().into(), name: d.name.as_str().into(), detail: format!("{} · {about}", app_label(&d.app)).into(), this }
        })
        .collect();
    g.set_acct_devices(ModelRc::new(VecModel::from(devices)));
    let users: Vec<AcctUser> = v
        .accounts
        .iter()
        .map(|a| AcctUser {
            id: a.user.id.as_str().into(),
            name: a.user.name.as_str().into(),
            email: a.user.email.as_str().into(),
            detail: format!("{} computer{} · {}", a.devices, if a.devices == 1 { "" } else { "s" }, size(a.storage_used)).into(),
            admin: a.user.admin,
            disabled: a.user.disabled,
            me: a.user.id == me.user.id,
        })
        .collect();
    g.set_acct_users(ModelRc::new(VecModel::from(users)));
    let (who, pw) = v.made_up.clone().unwrap_or_default();
    g.set_acct_made_up_who(who.into());
    g.set_acct_made_up_pw(pw.into());
    super::server::follow(ws, v, v.done.filter(|d| Some(*d) != last_done).map(|(job, _)| job));
    // A new account was added: clear the form.
    if v.done != last_done && matches!(v.done, Some((Job::AddingAccount, _))) {
        g.set_acct_new_name(SharedString::default());
        g.set_acct_new_email(SharedString::default());
        g.set_acct_new_pw(SharedString::default());
        g.set_acct_new_admin(false);
    }
}

thread_local! {
    static PLANNER_LAST: RefCell<Option<crate::teams::PlannerView>> = const { RefCell::new(None) };
}

pub(super) fn update_planner(ws: &Workspace) {
    let view = crate::teams::planner_view();
    if PLANNER_LAST.with_borrow(|last| last.as_ref() == Some(&view)) {
        return;
    }
    let g = ws.global::<SettingsData>();
    g.set_planner_available(view.available);
    g.set_planner_enabled(view.enabled);
    g.set_planner_status(view.status.as_str().into());
    g.set_planner_teams(ModelRc::new(VecModel::from(view.teams.iter().map(|(id, name, shared)| PlannerTeam {
        id: id.as_str().into(),
        name: name.as_str().into(),
        shared: *shared,
    }).collect::<Vec<_>>())));
    PLANNER_LAST.with_borrow_mut(|last| *last = Some(view));
}

thread_local! {
    static SYNC_LAST: RefCell<Option<(bool, bool, String, Status)>> = const { RefCell::new(None) };
}

/// The Library sync row. Signing in starts a sync right away.
pub(super) fn update_sync(ws: &Workspace, v: &View, sync: &Syncer) {
    let signed_in = v.signed_in;
    let st = sync.status();
    let was_in = SYNC_LAST.with_borrow(|l| l.as_ref().map(|l| l.0));
    if signed_in && was_in == Some(false) {
        sync.poke();
    }
    let stopped = v.shown.stopped();
    let now = (signed_in, stopped, v.me.user.name.clone(), st.clone());
    if SYNC_LAST.with_borrow(|l| l.as_ref() == Some(&now)) {
        return;
    }
    SYNC_LAST.with_borrow_mut(|l| *l = Some(now));
    let g = ws.global::<SettingsData>();
    g.set_acct_syncing(st.syncing);
    g.set_acct_sync(sync_text(&st).into());
    g.set_acct_sync_problem(st.error.is_some() || !st.skipped.is_empty());
    // The top bar: the Sync button and its quick menu, and the profile bubble.
    let (state, title, detail) = match stopped {
        true => (SyncState::Problem, "Couldn't sync".into(), "The server on your network has another key than the one you confirmed, so Church Show doesn't use it. See Settings → Account.".into()),
        false => top_bar_sync(signed_in, &st),
    };
    ws.set_sync_state(state);
    ws.set_sync_title(title.into());
    ws.set_sync_detail(detail.into());
    let (lines, progress) = download_lines(&st);
    ws.set_sync_lines(lines.into());
    ws.set_sync_progress(progress);
    // The Media panel's tiles follow their downloads.
    if super::panels::paint_media_notes(ws, &st) {
        ws.invoke_files_synced();
    }
    ws.set_me_initials(if signed_in { initials(&v.me.user.name, &v.me.user.email) } else { String::new() }.into());
}

/// "Raymond Fischer" → "RF"; an email's first letter when there's no name.
fn initials(name: &str, email: &str) -> String {
    let i: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase();
    if i.is_empty() { email.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default() } else { i }
}

/// Copies the whole sync message, to paste into an email or a chat.
fn copy_sync_message(weak: &slint::Weak<Workspace>, sync: &Syncer) {
    let copied = super::scripture::copy_to_clipboard(&sync_text(&sync.status()));
    if let Some(ws) = weak.upgrade() {
        ws.set_status(if copied.is_ok() { "Copied the sync message".into() } else { "Couldn't copy the sync message".into() });
    }
}

/// The files coming from other computers, a line each (the first few), and how far
/// along they are together (-1 when nothing is coming).
fn download_lines(st: &Status) -> (String, f32) {
    if st.downloads.is_empty() {
        return (String::new(), -1.0);
    }
    let mut lines: Vec<String> = st
        .downloads
        .values()
        .take(4)
        .map(|d| match (d.waiting, d.total) {
            (true, _) => format!("{} · waiting", d.name),
            (false, 0) => format!("{} · starting", d.name),
            (false, t) => format!("{} · {}%", d.name, d.done * 100 / t),
        })
        .collect();
    if st.downloads.len() > 4 {
        lines.push(format!("and {} more", st.downloads.len() - 4));
    }
    let (done, total) = st.downloads.values().fold((0u64, 0u64), |(a, b), d| (a + d.done, b + d.total));
    (lines.join("\n"), if total > 0 { done as f32 / total as f32 } else { 0.0 })
}

/// "9:42 AM" for a Unix time.
fn clock_time(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map(|d| d.with_timezone(&chrono::Local).format("%-I:%M %p").to_string()).unwrap_or_default()
}

/// The Sync button's state (sync.slint) and its quick menu's heading and text.
fn top_bar_sync(signed_in: bool, st: &Status) -> (SyncState, String, String) {
    let when = clock_time;
    if !signed_in {
        return (SyncState::SignedOut, "Not signed in".into(), "Sign in to keep your songs, presentations and services the same on every computer.".into());
    }
    if st.paused {
        return (SyncState::FilesLeftOut, "Sync paused".into(), "Sync is paused while a project is open. Choose File → Close Project to sync again.".into());
    }
    if !st.downloads.is_empty() && st.error.is_none() {
        let n = st.downloads.len();
        let left: u64 = st.downloads.values().map(|d| d.total.saturating_sub(d.done)).sum();
        let all_known = st.downloads.values().all(|d| d.total > 0);
        let left = if all_known { format!(", {} left", size(left)) } else { String::new() };
        return (SyncState::Syncing, "Syncing…".into(), format!("Downloading {n} file{} from your other computers{left}.", if n == 1 { "" } else { "s" }));
    }
    if st.syncing {
        return (SyncState::Syncing, "Syncing…".into(), "Sending and getting changes. A big video can take a few minutes.".into());
    }
    match (&st.error, st.last_ok) {
        (Some(_), _) => (SyncState::Problem, "Couldn't sync".into(), sync_text(st)),
        (None, Some(_)) if !st.skipped.is_empty() => (SyncState::FilesLeftOut, "Synced, with files left out".into(), sync_text(st)),
        (None, Some(t)) => (SyncState::UpToDate, "Up to date".into(), format!("Synced at {}. Your songs, presentations, services, media and Bibles are the same on your computers.", when(t))),
        (None, None) => (SyncState::Syncing, "Syncing…".into(), "Getting ready to sync.".into()),
    }
}

fn sync_text(st: &Status) -> String {
    let when = clock_time;
    match (&st.error, st.last_ok) {
        (Some(e), _) => format!("Couldn't sync: {}. Church Show tries again every 30 seconds.", e.trim_end_matches('.')),
        (None, Some(t)) if !st.skipped.is_empty() => format!(
            "Synced at {}, except files over 2 GB, the most the sync server takes. They stay on this computer, and the presentations using them sync without them: {}.",
            when(t),
            st.skipped.join(", ")
        ),
        (None, Some(t)) => format!("Your songs, presentations, services, media and Bibles are up to date. Last synced at {}.", when(t)),
        (None, None) if st.syncing => "Syncing your library…".into(),
        (None, None) => "Your songs, presentations, services, media and Bibles sync with every computer signed in to this account.".into(),
    }
}

/// Where a service made by an AI assistant goes (New Service has its own Library list).
pub(super) fn library_preferences(ws: &Workspace) -> Vec<(String, Option<super::menus::Then>)> {
    use slint::Model;
    let g = ws.global::<super::TeamsData>();
    if g.get_libraries().row_count() <= 1 {
        return Vec::new();
    }
    let label = if g.get_default_to_team() {
        "AI Assistant Services: Team Library…"
    } else {
        "AI Assistant Services: My Library…"
    };
    vec![super::menus::item(label, |ws| {
        let g = ws.global::<super::TeamsData>();
        let use_team = !g.get_default_to_team();
        let title = if use_team { "Put services an AI assistant makes in the Team Library?" } else { "Put services an AI assistant makes in My Library?" };
        super::menus::ask(ws, title, "Use this library", move |ws| {
            ws.global::<super::TeamsData>().invoke_choose_default(use_team);
        });
    })]
}
