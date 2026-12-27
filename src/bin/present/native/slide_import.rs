//! Import options for presentations, shared by the picker and drag and drop.

use super::{State, Workspace, fail, load_slides, menus};

mod office;
use crate::oplist::{self, Entry, ServiceDestination};
use crate::ui::Ui;
use churchshow::powerpoint::exact;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Default)]
struct Options {
    exact: bool,
    include_hidden: bool,
}

#[derive(Clone)]
struct Destination {
    service: String,
    section: Option<String>,
}

struct Batch {
    files: Vec<PathBuf>,
    services: Vec<ServiceDestination>,
}

thread_local! {
    static PENDING: RefCell<Option<Batch>> = const { RefCell::new(None) };
    static RUNNING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub(super) fn is_office(path: &Path) -> bool {
    matches!(extension(path).as_str(), "pptx" | "ppt" | "key")
}

fn is_presentation(path: &Path) -> bool {
    is_office(path) || extension(path) == "bcog"
}

pub(super) fn choose(ws: &Workspace) {
    if RUNNING.get() || PENDING.with(|pending| pending.borrow().is_some()) {
        return;
    }
    RUNNING.set(true);
    menus::background(
        ws,
        || {
            churchshow::platform::choose_files(
                "Choose presentations to import (.bcog, .pptx, .ppt or .key):",
                true,
            )
        },
        |ws, files| {
            RUNNING.set(false);
            open(ws, files);
        },
    );
}

pub(super) fn open(ws: &Workspace, files: Vec<PathBuf>) {
    if files.is_empty() {
        return;
    }
    if RUNNING.get() || PENDING.with(|pending| pending.borrow().is_some()) {
        return fail(ws, "Finish the current import before starting another.");
    }
    let (files, other): (Vec<_>, Vec<_>) =
        files.into_iter().partition(|path| is_presentation(path));
    if files.is_empty() {
        return fail(
            ws,
            "Choose a Church Show, PowerPoint or Keynote presentation.",
        );
    }
    let mut formats: Vec<String> = files
        .iter()
        .filter(|file| is_office(file))
        .map(|file| extension(file))
        .collect();
    formats.sort_unstable();
    formats.dedup();
    let can_edit = formats.iter().any(|ext| ext == "pptx");
    let has_exact_only = formats.iter().any(|ext| ext != "pptx");
    let can_exact = if can_edit {
        exact::available("pptx")
    } else {
        formats.iter().any(|ext| exact::available(ext))
    };
    if !formats.is_empty() && !can_edit && !can_exact && files.iter().all(|path| is_office(path)) {
        return fail(ws, missing_app(&formats[0]));
    }
    let mut label = if files.len() == 1 {
        files[0]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        format!("{} files selected", files.len())
    };
    if !other.is_empty() {
        label.push_str(&format!(" · {} unsupported", other.len()));
    }
    // The service shown is first in the list.
    let shown = ws.get_selected_src();
    let services = oplist::service_destinations(shown.strip_prefix("op:").map(|id| oplist::split_key(id).0));
    let service_labels = std::iter::once("Choose a service".to_string())
        .chain(services.iter().map(|service| service.label.clone()));

    ws.set_import_can_edit(can_edit);
    ws.set_import_can_exact(can_exact);
    ws.set_import_mixed_office(can_edit && has_exact_only);
    ws.set_import_exact(!can_edit && can_exact);
    ws.set_import_hidden(false);
    ws.set_import_add_to_service(false);
    ws.set_import_services(model(service_labels));
    ws.set_import_service(0);
    ws.set_import_sections(model(std::iter::empty()));
    ws.set_import_section(0);
    PENDING.with(|pending| pending.replace(Some(Batch { files, services })));
    ws.set_import_files(label.into());
}

fn model(labels: impl IntoIterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        labels
            .into_iter()
            .map(SharedString::from)
            .collect::<Vec<_>>(),
    ))
}

fn indexed<T>(items: &[T], index: i32) -> Option<&T> {
    let index = usize::try_from(index).ok()?.checked_sub(1)?;
    items.get(index)
}

fn destination(batch: &Batch, service: i32, section: i32) -> Option<Destination> {
    let list = indexed(&batch.services, service)?;
    let section = indexed(&list.sections, section).map(|section| section.key.clone());
    // A service with sections needs one (the window waits for it).
    (section.is_some() || list.sections.is_empty()).then(|| Destination { service: list.id.clone(), section })
}

fn add_to_service(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>, paths: &[PathBuf], dest: Destination) {
    let what = match paths {
        [one] => format!("“{}”", one.file_stem().unwrap_or_default().to_string_lossy()),
        _ => format!("{} presentations", paths.len()),
    };
    let place = dest.section.as_ref().map_or_else(|| dest.service.clone(), |s| format!("{}#{s}", dest.service));
    let label = format!("Added {what} to “{}”", super::playlists::pl_label(&place));
    super::services::change(ui, ws, state, &format!("op:{}", dest.service), &label, |service| {
        for path in paths {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            let entry = Entry::new(&name, &format!("file:{}", path.display()));
            service.attach_presentation(entry, dest.section.as_deref(), None)?;
        }
        Ok(())
    });
}

pub(super) fn wire(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let weak = ws.as_weak();
    ws.on_import_service_picked(move |index| {
        let Some(ws) = weak.upgrade() else { return };
        let sections = PENDING.with(|pending| {
            let pending = pending.borrow();
            pending
                .as_ref()
                .and_then(|batch| indexed(&batch.services, index))
                .map(|service| {
                    let names = service.sections.iter().map(|section| section.name.clone());
                    // Nothing is picked for the operator.
                    (!service.sections.is_empty()).then(|| "Choose a section".to_string()).into_iter().chain(names).collect::<Vec<_>>()
                })
        });
        ws.set_import_sections(model(sections.unwrap_or_default()));
        ws.set_import_section(0);
    });

    let (weak, ui, state) = (ws.as_weak(), ui.clone(), state.clone());
    ws.on_import_done(move |accepted| {
        let Some(ws) = weak.upgrade() else { return };
        let batch = PENDING.with(|pending| pending.take());
        ws.set_import_files("".into());
        let Some(batch) = batch.filter(|_| accepted) else {
            return;
        };
        let options = Options {
            exact: ws.get_import_exact(),
            include_hidden: ws.get_import_hidden(),
        };
        let dest = ws
            .get_import_add_to_service()
            .then(|| destination(&batch, ws.get_import_service(), ws.get_import_section()))
            .flatten();
        let (worker, next, state) = (ui.clone(), ui.clone(), state.clone());
        RUNNING.set(true);
        ws.set_status("Importing presentations…".into());
        menus::background(
            &ws,
            move || run(&worker, batch.files, options),
            move |ws, result| {
                RUNNING.set(false);
                menus::fill(&next, ws, &state, false);
                if !ws.get_editing()
                    && !next.live()
                    && let Some(path) = result.paths.last()
                {
                    load_slides(
                        &next,
                        ws,
                        &state,
                        &format!("file:{}", path.display()),
                        &path.file_stem().unwrap_or_default().to_string_lossy(),
                    );
                    // Its row opens to its sections, like a service's.
                    menus::fill(&next, ws, &state, false);
                }
                if !result.errors.is_empty() {
                    let message = match result.paths.len() {
                        0 => result.errors[0].clone(),
                        n => format!("Imported {n}. {}", result.errors[0]),
                    };
                    fail(ws, message);
                } else {
                    match (result.paths.last(), result.paths.len(), result.warnings) {
                        (_, count, warnings) if warnings > 0 => {
                            ws.set_status(
                                format!(
                                    "Imported {count}. See the slide notes for import warnings."
                                )
                                .into(),
                            );
                        }
                        (Some(path), 1, _) => ws.set_status(
                            format!(
                                "Imported “{}”",
                                path.file_stem().unwrap_or_default().to_string_lossy()
                            )
                            .into(),
                        ),
                        (_, count, _) => {
                            ws.set_status(format!("Imported {count} presentations").into())
                        }
                    }
                }
                if let Some(dest) = dest.filter(|_| !result.paths.is_empty()) {
                    add_to_service(&next, ws, &state, &result.paths, dest);
                }
            },
        );
    });
}

#[derive(Default)]
struct ResultBatch {
    paths: Vec<PathBuf>,
    errors: Vec<String>,
    warnings: usize,
}

fn missing_app(ext: &str) -> &'static str {
    match ext {
        "key" if cfg!(target_os = "macos") => "Install Keynote or export this file as .pptx.",
        "key" => "Export the Keynote file as .pptx on a Mac, then import it here.",
        _ if cfg!(target_os = "macos") => {
            "Install PowerPoint or Keynote, or save the file as .pptx for Editable import."
        }
        _ => "Install PowerPoint or save the file as .pptx for Editable import.",
    }
}

fn run(ui: &Ui, files: Vec<PathBuf>, options: Options) -> ResultBatch {
    let mut result = ResultBatch::default();
    for path in files {
        let ext = extension(&path);
        let imported = if is_office(&path) {
            let exact = options.exact || ext != "pptx";
            if exact && !churchshow::powerpoint::exact::available(&ext) {
                Err(anyhow::anyhow!(missing_app(&ext)))
            } else {
                office::import(ui, &path, exact, options.include_hidden)
            }
        } else {
            ui.native_pres_import_path(&path.to_string_lossy())
                .map(|dest| (dest, 0))
                .map_err(|error| anyhow::anyhow!(error))
        };
        match imported {
            Ok((path, warnings)) => {
                result.paths.push(path);
                result.warnings += warnings;
            }
            Err(error) => result.errors.push(format!(
                "{}: {error}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )),
        }
    }
    result
}
