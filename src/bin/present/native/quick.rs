//! Quick actions in the live pane: one button each, under Black / Clear all (Settings → Quick Actions).

use super::{QuickBtn, State, Workspace};
use crate::Ev;
use crate::proxy::Proxy;
use crate::quickactions::{Kind, QuickAction};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

type Ui = Arc<crate::ui::Ui>;

/// The actions this version can run, in their saved order (one from a newer version is left out).
pub(super) fn shown(ui: &Ui) -> Vec<QuickAction> {
    ui.native_settings().quick_actions.into_iter().filter(|a| a.kind().is_some()).collect()
}

/// "Ctrl+Shift+K" as this computer writes it (⌘⇧K on a Mac).
pub(super) fn keys_label(shortcut: &str) -> String {
    if cfg!(target_os = "macos") {
        shortcut.replace("Ctrl+", "⌘").replace("Alt+", "⌥").replace("Shift+", "⇧")
    } else {
        shortcut.to_string()
    }
}

fn color(hex: &str) -> Option<slint::Color> {
    let h = hex.strip_prefix('#').filter(|h| h.len() == 6)?;
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// Shows the buttons as Settings has them now.
pub(super) fn paint(ui: &Ui, ws: &Workspace) {
    // Hidden in Settings: no buttons, but the shortcuts (keys.rs) still run them.
    let actions = if ui.native_settings().show_quick_actions { shown(ui) } else { Vec::new() };
    let rows: Vec<QuickBtn> = actions
        .iter()
        .map(|a| {
            let tint = color(&a.color);
            QuickBtn {
                name: a.name.clone().into(),
                icon: a.shown_icon().into(),
                color: tint.unwrap_or_default(),
                tinted: tint.is_some(),
                clears: a.kind().is_some_and(Kind::clears),
                keys: keys_label(&a.shortcut).into(),
            }
        })
        .collect();
    ws.set_quick_actions(ModelRc::new(VecModel::from(rows)));
}

/// What an action sends to the show. `pv` is where Next and Previous go ("main" or a screen's id, from
/// `live::steer`), like the live pane's own buttons.
pub(super) fn event(a: &QuickAction, pv: &str, settings: &crate::settings::Settings) -> Option<Ev> {
    let kind = a.kind()?;
    if let Some(name) = kind.command() {
        let cmd = crate::remote::parse_cmd_name(name, None)?;
        let follows_pv = matches!(kind, Kind::Next | Kind::Prev) && pv != "main" && !pv.is_empty();
        return Some(if follows_pv { Ev::ChannelCmd { id: pv.to_string(), cmd } } else { Ev::Cmd(cmd) });
    }
    let text = a.value.trim().to_string();
    match kind {
        Kind::Show if !text.is_empty() => Some(Ev::Open { src: text, slide: 0 }),
        Kind::Countdown => Some(Ev::Open { src: if text.starts_with("countdown:") { text } else { "countdown:".into() }, slide: 0 }),
        Kind::Stage if !text.is_empty() => Some(Ev::StageMessage { text, seconds: 0 }),
        Kind::Alert if !text.is_empty() => {
            let mut screens = vec![crate::settings::MAIN_SCREEN.to_string()];
            screens.extend(settings.outputs.iter().filter(|o| o.enabled).map(|o| o.id.clone()));
            Some(Ev::Alert { text, screens, seconds: 0 })
        }
        Kind::ScreenMain if !text.is_empty() => Some(Ev::ScreenMain(text)),
        Kind::ScreenClear if !text.is_empty() => Some(Ev::ScreenClear(text)),
        _ => None,
    }
}

/// Runs the `i`th shown action. False when it has nothing to do (no item, message or screen chosen yet).
pub(super) fn run(ui: &Ui, state: &Rc<RefCell<State>>, proxy: &Proxy, a: &QuickAction) -> bool {
    // A picture, video or sound from Media plays the way Media's own Show Now plays it.
    // A PDF opens like a presentation, below.
    if let Some(path) = a.value.strip_prefix("media:").filter(|p| a.kind() == Some(Kind::Show) && !churchshow::pdfpages::is_pdf(std::path::Path::new(p))) {
        return ui.native_media_event(path).map(|ev| proxy.send_event(ev)).is_some();
    }
    let pv = super::live::steer(&ui.native_state(), &super::live::pv(state));
    match event(a, &pv, &ui.native_settings()) {
        Some(ev) => {
            let _ = proxy.send_event(ev);
            true
        }
        None => false,
    }
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    paint(ui, ws);
    {
        let (ui, state, proxy, weak) = (ui.clone(), state.clone(), proxy.clone(), ws.as_weak());
        ws.on_quick_run(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(a) = shown(&ui).into_iter().nth(i.max(0) as usize) else { return };
            if !run(&ui, &state, &proxy, &a) {
                ws.set_status(format!("“{}” has nothing to do yet. Choose what it does in Settings → Quick Actions.", a.name).into());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qa(kind: &str, value: &str) -> QuickAction {
        QuickAction { id: "1".into(), name: "x".into(), kind: kind.into(), value: value.into(), ..Default::default() }
    }

    #[test]
    fn each_kind_sends_what_its_button_says() {
        let mut st = crate::settings::Settings::default();
        st.outputs.push(crate::settings::OutputCfg { id: "left".into(), enabled: true, ..Default::default() });
        st.outputs.push(crate::settings::OutputCfg { id: "off".into(), enabled: false, ..Default::default() });
        assert!(matches!(event(&qa("show", "file:/x/Welcome.bcog"), "main", &st), Some(Ev::Open { src, slide: 0 }) if src == "file:/x/Welcome.bcog"));
        assert!(event(&qa("show", ""), "main", &st).is_none(), "nothing chosen yet: nothing happens");
        assert!(matches!(event(&qa("countdown", ""), "main", &st), Some(Ev::Open { src, .. }) if src == "countdown:"));
        assert!(matches!(event(&qa("stage", "Wrap up"), "main", &st), Some(Ev::StageMessage { text, .. }) if text == "Wrap up"));
        match event(&qa("alert", "Nursery: parent of #12"), "main", &st) {
            Some(Ev::Alert { screens, .. }) => assert_eq!(screens, vec!["main".to_string(), "left".to_string()]),
            _ => panic!("an alert"),
        }
        assert!(matches!(event(&qa("clear_all", ""), "left", &st), Some(Ev::Cmd(crate::Cmd::ClearAll))), "clearing is for every screen");
        assert!(matches!(event(&qa("next", ""), "left", &st), Some(Ev::ChannelCmd { id, .. }) if id == "left"), "Next follows the previewed screen");
        assert!(matches!(event(&qa("next", ""), "main", &st), Some(Ev::Cmd(_))));
        assert!(matches!(event(&qa("screen_clear", "left"), "main", &st), Some(Ev::ScreenClear(id)) if id == "left"));
        assert!(event(&qa("rocket", ""), "main", &st).is_none());
    }

    #[test]
    fn shortcuts_show_in_the_computers_own_way() {
        let k = keys_label("Ctrl+Shift+K");
        if cfg!(target_os = "macos") {
            assert_eq!(k, "⌘⇧K");
        } else {
            assert_eq!(k, "Ctrl+Shift+K");
        }
    }
}
