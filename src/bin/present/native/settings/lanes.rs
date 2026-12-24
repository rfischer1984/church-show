//! Settings → Lanes: the lanes (synced, saved at once) and which of this computer's screens each
//! covers. All of it is part of the draft and saved with Save. See docs/screen-lanes.md, "Custom lanes".

use super::{screen_field, screen_field_mut, screens, AlertScreen, Edit, LaneSetupRow, SettingsData, Work, Workspace};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// Each lane with this computer's screens (as the draft has them, the main one first), ticked
/// when the screen is in that lane.
pub(super) fn lane_rows(d: &serde_json::Value, lanes: &[crate::lanelist::LaneDef], styles: &[(String, String)]) -> Vec<LaneSetupRow> {
    let screens: Vec<(String, String, String)> = screens(d).into_iter().map(|(id, name)| {
        let lane = screen_field(d, &id, "lane").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        (id, name, lane)
    }).collect();
    lanes
        .iter()
        .filter(|lane| !lane.removed)
        .map(|lane| LaneSetupRow {
            screens: ModelRc::new(VecModel::from(screens.iter().map(|(id, name, l)| AlertScreen { id: id.as_str().into(), name: name.as_str().into(), on: *l == lane.id }).collect::<Vec<_>>())),
            style: styles.iter().position(|s| s.1 == lane.template).map_or(0, |i| i as i32 + 1),
            id: lane.id.as_str().into(),
            name: lane.name.as_str().into(),
        })
        .collect()
}

/// Puts `id` in lane `lane` in the draft, or takes it out if it is in it already (a screen is in one lane).
fn tick_lane(d: &mut serde_json::Value, lane: &str, id: &str) {
    if let Some(v) = screen_field_mut(d, id, "lane") {
        *v = if v.as_str() == Some(lane) { "".into() } else { lane.into() };
    }
}

pub(super) fn wire(ws: &Workspace, work: &Rc<RefCell<Option<Work>>>, edit: &Edit) {
    let g = ws.global::<SettingsData>();
    {
        // Which screens a lane covers is part of the draft: Save saves it with everything else.
        let edit = edit.clone();
        g.on_lane_tick(move |lane, id| {
            edit(true, &|w| tick_lane(&mut w.draft, &lane, &id));
        });
    }
    // Lane names, order, templates, new and removed lanes: in the draft too, written with Save.
    let lane_edit = {
        let (edit, weak) = (edit.clone(), ws.as_weak());
        move |f: &dyn Fn(&mut Vec<crate::lanelist::LaneDef>) -> anyhow::Result<()>| {
            let err = RefCell::new(None);
            edit(true, &|w| {
                if let Err(e) = f(&mut w.lanes) {
                    *err.borrow_mut() = Some(e.to_string());
                }
            });
            if let (Some(e), Some(ws)) = (err.into_inner(), weak.upgrade()) {
                ws.global::<SettingsData>().set_note(e.into());
            }
        }
    };
    let lane_edit = Rc::new(lane_edit);
    {
        let lane_edit = lane_edit.clone();
        g.on_lane_rename(move |lane, name| lane_edit(&|l| crate::lanelist::rename_in(l, &lane, &name)));
    }
    {
        let (lane_edit, work) = (lane_edit.clone(), work.clone());
        g.on_lane_template(move |lane, index| {
            let path = work.borrow().as_ref().and_then(|w| w.styles.get((index as usize).wrapping_sub(1)).map(|s| s.1.clone())).unwrap_or_default();
            lane_edit(&|l| crate::lanelist::set_template_in(l, &lane, &path));
        });
    }
    {
        let lane_edit = lane_edit.clone();
        g.on_lane_move(move |lane, up| lane_edit(&|l| crate::lanelist::shift_in(l, &lane, up)));
    }
    {
        let lane_edit = lane_edit.clone();
        g.on_lane_add(move || {
            lane_edit(&|l| {
                let names: Vec<String> = l.iter().filter(|d| !d.removed).map(|d| d.name.to_lowercase()).collect();
                let name = (2..).map(|n| format!("Lane {n}")).find(|n| !names.contains(&n.to_lowercase())).unwrap_or_default();
                crate::lanelist::add_to(l, &name).map(|_| ())
            });
        });
    }
    {
        let (lane_edit, work, weak) = (lane_edit.clone(), work.clone(), ws.as_weak());
        g.on_lane_remove(move |id| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(lane) = work.borrow().as_ref().and_then(|w| w.lanes.iter().find(|l| l.id == id.as_str() && !l.removed).cloned()) else { return };
            let used = crate::lanelist::services_using(&lane.id);
            let question = match used {
                0 => format!("Remove the lane “{}”?", lane.name),
                n => format!("Remove the lane “{}”? It has items in {n} {}. They're kept, hidden, and come back if you add a lane called {} again.", lane.name, if n == 1 { "service" } else { "services" }, lane.name),
            };
            let lane_edit = lane_edit.clone();
            super::super::menus::ask(&ws, &question, "Remove", move |_| lane_edit(&|l| crate::lanelist::remove_in(l, &lane.id)));
        });
    }
}
