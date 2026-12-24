//! Settings → Alerts, Stage and the starting lanes of Settings → Services.

use super::settings::pending;
use super::screens::{open_qr, QrTarget};
use super::{menus, services, SettingsData, Workspace};
use super::{AlertRow, AlertScreen};
use crate::oplist::{lane_for, lane_index, lane_mut, Entry, Lane, LaneMode};
use slint::{ComponentHandle, ModelRc, VecModel};

/// Settings → Alerts and Stage: the kinds, the saved messages and the time.
pub(super) fn fill_alert_settings(ws: &Workspace) {
    let st = crate::settings::Settings::load();
    let store = pending::alerts();
    let mut screens = vec![("main".to_string(), st.main_name.clone())];
    screens.extend(st.outputs.iter().map(|o| (o.id.clone(), o.name.clone())));
    let rows: Vec<AlertRow> = store
        .kinds
        .iter()
        .map(|k| AlertRow {
            name: k.name.as_str().into(),
            text: k.text.as_str().into(),
            seconds: k.seconds.to_string().into(),
            screens: ModelRc::new(VecModel::from(screens.iter().map(|(id, name)| AlertScreen { id: id.as_str().into(), name: name.as_str().into(), on: k.screens.contains(id) }).collect::<Vec<_>>())),
        })
        .collect();
    let g = ws.global::<SettingsData>();
    g.set_alert_kinds(ModelRc::new(VecModel::from(rows)));
    g.set_stage_msgs(ModelRc::new(VecModel::from(store.stage_messages.iter().map(|m| m.as_str().into()).collect::<Vec<slint::SharedString>>())));
    g.set_stage_secs(store.stage_seconds.to_string().into());
}

/// The words for a starting section's lanes ("Lobby: QR code (kept) · Right: shows Main").
pub(super) fn start_lanes_text(lanes: &[Lane]) -> String {
    let defs = crate::lanelist::read();
    lanes
        .iter()
        // A removed lane's starting lane is kept, hidden, like a service's.
        .filter_map(|l| {
            let name = &defs.iter().find(|d| d.id == l.lane)?.name;
            Some(format!("{name}: {}", l.summary()))
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Changes starting section `index`'s lanes (Save writes them).
fn change_start(ws: &Workspace, index: usize, f: impl FnOnce(&mut Vec<Lane>)) {
    if index >= pending::starts().len() {
        return;
    }
    pending::change_starts(ws, |list| f(&mut list[index].lanes));
    services::fill_settings(ws);
}

/// Changes a starting section's lane `lane` (a new one if there is none; nothing if it isn't a lane any more).
pub(super) fn edit_start(ws: &Workspace, index: usize, lane: &str, f: impl FnOnce(&mut Lane)) {
    let lane = crate::lanelist::known(lane);
    if !lane.is_empty() {
        change_start(ws, index, |lanes| f(lane_mut(lanes, &lane)));
    }
}

pub(super) fn wire(ws: &Workspace) {
    let g = ws.global::<SettingsData>();
    let weak = ws.as_weak();
    g.on_alert_edit(move |i, field, value| {
        let Some(ws) = weak.upgrade() else { return };
        pending::change_alerts(&ws, |s| {
            let Some(k) = s.kinds.get_mut(i as usize) else { return };
            match field.as_str() {
                "name" if !value.trim().is_empty() => k.name = value.trim().to_string(),
                "text" if !value.trim().is_empty() => k.text = value.trim().to_string(),
                "seconds" => k.seconds = value.trim().parse().unwrap_or(0).min(3600),
                _ => {}
            }
        });
    });
    let weak = ws.as_weak();
    g.on_alert_screen(move |i, id| {
        let Some(ws) = weak.upgrade() else { return };
        pending::change_alerts(&ws, |s| {
            if let Some(k) = s.kinds.get_mut(i as usize) {
                match k.screens.iter().position(|x| *x == id.as_str()) {
                    Some(p) => {
                        k.screens.remove(p);
                    }
                    None => k.screens.push(id.to_string()),
                }
            }
        });
        fill_alert_settings(&ws);
    });
    let weak = ws.as_weak();
    g.on_alert_add(move || {
        let Some(ws) = weak.upgrade() else { return };
        let refs = crate::settings::Settings::load().alert_screens();
        pending::change_alerts(&ws, |s| {
            s.kinds.push(crate::alerts::AlertKind { id: crate::deck::new_seed().to_string(), name: "New alert".into(), text: "Parent of #___ please come to Children's Church".into(), screens: crate::alerts::default_screens(&refs), seconds: 0 })
        });
        fill_alert_settings(&ws);
    });
    let weak = ws.as_weak();
    g.on_alert_remove(move |i| {
        let Some(ws) = weak.upgrade() else { return };
        pending::change_alerts(&ws, |s| {
            if (i as usize) < s.kinds.len() {
                s.kinds.remove(i as usize);
            }
        });
        fill_alert_settings(&ws);
    });
    let weak = ws.as_weak();
    g.on_stage_add(move |t| {
        let Some(ws) = weak.upgrade() else { return };
        if !t.trim().is_empty() {
            pending::change_alerts(&ws, |s| s.stage_messages.push(t.trim().chars().take(120).collect()));
        }
        fill_alert_settings(&ws);
    });
    let weak = ws.as_weak();
    g.on_stage_remove(move |i| {
        let Some(ws) = weak.upgrade() else { return };
        pending::change_alerts(&ws, |s| {
            if (i as usize) < s.stage_messages.len() {
                s.stage_messages.remove(i as usize);
            }
        });
        fill_alert_settings(&ws);
    });
    let weak = ws.as_weak();
    g.on_stage_secs_edit(move |t| {
        let Some(ws) = weak.upgrade() else { return };
        pending::change_alerts(&ws, |s| s.stage_seconds = t.trim().parse().unwrap_or(0).min(3600));
    });
    let weak = ws.as_weak();
    g.on_svc_lanes(move |i| {
        let Some(ws) = weak.upgrade() else { return };
        let index = i as usize;
        let list = pending::starts();
        let Some(row) = list.get(index) else { return };
        let mut items: Vec<(String, Option<menus::Then>)> = vec![(format!("#Starting lanes for {}", row.name), None)];
        let defs = crate::lanelist::read();
        if defs.is_empty() {
            items.push(("#Add a lane in Settings, Lanes first".into(), None));
        }
        for def in defs {
            let (id, name) = (def.id, def.name);
            let lane = lane_for(&row.lanes, &id).cloned();
            items.push(menus::line());
            items.push((format!("#{name}{}", lane.as_ref().map(|l| format!(": {}", l.summary())).unwrap_or_default()), None));
            {
                let id = id.clone();
                items.push(menus::item("Add QR Code…", move |ws: &Workspace| open_qr(ws, QrTarget::Start { index, screen: id })));
            }
            {
                let id = id.clone();
                items.push(menus::item("Add Countdown", move |ws: &Workspace| {
                    edit_start(ws, index, &id, |l| {
                        l.mode = LaneMode::Items;
                        l.items.push(Entry::new("Countdown", "countdown:"));
                    })
                }));
            }
            for (label, mode) in [("Show Main here", LaneMode::Main), ("Blank here", LaneMode::Blank)] {
                let id = id.clone();
                items.push(menus::item(label, move |ws: &Workspace| edit_start(ws, index, &id, |l| l.mode = mode)));
            }
            if let Some(l) = lane {
                {
                    let id = id.clone();
                    let keep = l.keep;
                    items.push(menus::item(&format!("{}Keep showing after this section", if keep { "✓ " } else { "" }), move |ws: &Workspace| edit_start(ws, index, &id, |l| l.keep = !keep)));
                }
                let id = id.clone();
                let section = row.name.clone();
                items.push(menus::item("Remove this lane…", move |ws: &Workspace| {
                    // Asked first, like Remove Section: its items go with it.
                    menus::ask(ws, &format!("Remove the {name} starting lane in {section}?\nIts items go with it. Services you already have don't change."), "Remove", move |ws| {
                        change_start(ws, index, |lanes| {
                            if let Some(i) = lane_index(lanes, &id) {
                                lanes.remove(i);
                            }
                        })
                    });
                }));
            }
        }
        menus::open_menu(&ws, 520.0, 160.0, items);
    });
}
