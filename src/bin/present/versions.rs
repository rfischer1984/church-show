//! Earlier versions of presentations. Church Show saves every change as it's made, so
//! before a save overwrites a presentation, the copy on disk is kept here, at most once
//! every five minutes (and always before a restore or a change from another computer).
//! Versions are filed by the presentation's id, so renaming it keeps its history:
//! <app folder>/Versions/<id>/<YYYY-MM-DD HH.MM.SS>.bcog. The newest 60 are kept.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const EVERY: Duration = Duration::from_secs(5 * 60);
const KEEP: usize = 60;

fn dir(id: &str) -> PathBuf {
    let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    churchshow::platform::app_dir().join("Versions").join(if safe.is_empty() { "unknown".into() } else { safe })
}

/// A presentation's earlier versions, newest first: (file, when it was kept).
pub fn list(id: &str) -> Vec<(PathBuf, SystemTime)> {
    let mut v: Vec<(PathBuf, SystemTime)> = std::fs::read_dir(dir(id))
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| churchshow::doc::is_native_path(p)).filter_map(|p| Some((p.clone(), p.metadata().ok()?.modified().ok()?))).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v
}

/// Keeps the copy of `path` on disk as an earlier version, if the last one is more than
/// five minutes old (or `always`). Nothing happens when there's no file yet.
pub fn keep(path: &Path, id: &str, always: bool) -> Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let have = list(id);
    if !always && have.first().is_some_and(|(_, t)| t.elapsed().unwrap_or_default() < EVERY) {
        return Ok(());
    }
    let d = dir(id);
    std::fs::create_dir_all(&d)?;
    let mut name = d.join(format!("{}.bcog", chrono::Local::now().format("%Y-%m-%d %H.%M.%S")));
    if name.exists() {
        name = d.join(format!("{} {}.bcog", chrono::Local::now().format("%Y-%m-%d %H.%M.%S"), churchshow::doc::new_id()));
    }
    std::fs::copy(path, &name).context("an earlier version couldn't be kept")?;
    for (old, _) in list(id).into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(old);
    }
    Ok(())
}

/// Puts an earlier version back (the current one is kept as a version first).
pub fn restore(path: &Path, id: &str, version: &Path) -> Result<()> {
    let mut doc = churchshow::doc::Doc::load(version).context("that version can't be read")?;
    keep(path, id, true)?;
    doc.id = id.into();
    doc.write_to(path)
}

/// "Today 9:42 AM", "Yesterday 4:10 PM", "Thu, Nov 26 4:10 PM".
pub fn when(t: SystemTime) -> String {
    let t: chrono::DateTime<chrono::Local> = t.into();
    let today = chrono::Local::now().date_naive();
    let day = match (today - t.date_naive()).num_days() {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => t.format("%a, %b %-d").to_string(),
    };
    format!("{day} {}", t.format("%-I:%M %p"))
}
