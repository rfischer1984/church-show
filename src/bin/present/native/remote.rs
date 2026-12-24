//! Phones allowed to control the show: the notice when one asks, and the list in Settings → Remote.

use super::{AcctDevice, SettingsData, Workspace};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::VecDeque;

thread_local! {
    /// Phones waiting for an answer (wait id, name and address), the first one on the notice.
    static ASKING: RefCell<VecDeque<(String, String)>> = const { RefCell::new(VecDeque::new()) };
    /// Takes the notice down when a phone stops asking (its wait ran out, or it gave up).
    static CHECK: slint::Timer = slint::Timer::default();
}

/// A phone entered the Remote PIN and asks to control the show.
pub(super) fn ask_phone(ws: &Workspace, id: String, label: &str) {
    ASKING.with(|a| a.borrow_mut().push_back((id, label.to_string())));
    show(ws);
}

/// Shows the first phone still waiting, or takes the notice down.
fn show(ws: &Workspace) {
    let first = ASKING.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|(id, _)| crate::phones::with(|p| p.poll(id) == crate::phones::Answer::Waiting));
        a.front().map(|(_, label)| label.clone())
    });
    ws.set_phone_ask(first.clone().unwrap_or_default().into());
    CHECK.with(|t| match first {
        Some(_) if !t.running() => {
            let weak = ws.as_weak();
            t.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(2), move || {
                if let Some(ws) = weak.upgrade() {
                    show(&ws);
                }
            });
        }
        None => t.stop(),
        _ => {}
    });
}

pub(super) fn fill(ws: &Workspace) {
    let phones: Vec<AcctDevice> = crate::phones::with(|p| {
        p.list()
            .iter()
            .map(|phone| AcctDevice { id: phone.id.as_str().into(), name: phone.name.as_str().into(), detail: format!("Last used {}", super::account::ago(phone.last_used)).into(), this: false })
            .collect()
    });
    ws.global::<SettingsData>().set_remote_phones(ModelRc::new(VecModel::from(phones)));
}

pub(super) fn wire(ws: &Workspace) {
    {
        let weak = ws.as_weak();
        ws.on_phone_answer(move |allow| {
            let Some(ws) = weak.upgrade() else { return };
            let Some((id, _)) = ASKING.with(|a| a.borrow_mut().pop_front()) else { return };
            if !crate::phones::with(|p| p.answer(&id, allow)) {
                ws.set_status("That phone stopped waiting. Ask it to try again.".into());
            } else if allow {
                fill(&ws);
            }
            show(&ws);
        });
    }
    let g = ws.global::<SettingsData>();
    {
        let weak = ws.as_weak();
        g.on_remote_phone_remove(move |id| {
            crate::phones::with(|p| p.remove(&id));
            if let Some(ws) = weak.upgrade() {
                fill(&ws);
            }
        });
    }
    let weak = ws.as_weak();
    g.on_remote_phones_remove_all(move || {
        crate::phones::with(|p| p.remove_all());
        if let Some(ws) = weak.upgrade() {
            fill(&ws);
        }
    });
}
