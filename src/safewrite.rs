//! Saving a file so a crash, a power cut or a full disk never leaves it half written: the new bytes go to a temporary
//! file beside it, are forced to disk, and only then take its place (one rename, which either happens or doesn't). The
//! folder entry is forced to disk too. If anything fails, the file that was there stays as it was and the temporary
//! file is removed.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Writes `bytes` to `path` safely (see the module notes). The error says what went wrong in plain words.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = temp_beside(path);
    let started = std::time::Instant::now();
    let mut written = started.elapsed();
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        written = started.elapsed();
        // On a Mac this is F_FULLFSYNC: the bytes are on the disk, not only in its cache.
        f.sync_all()?;
        drop(f);
        replace(&tmp, path)?;
        sync_dir(dir);
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    let took = started.elapsed();
    if took > std::time::Duration::from_millis(250) {
        let kind = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        eprintln!("slow: saving a {kind} file {:.1} ms ({:.1} ms before it was waiting for the disk)", took.as_secs_f64() * 1000.0, written.as_secs_f64() * 1000.0);
    }
    result.map_err(explain)
}

/// Writes a small file in `dir`, forces it to disk and removes it. The first save after Church Show opens can wait
/// seconds for the disk on some computers, so this is done in the background before anyone changes something.
pub fn first_write(dir: &Path) -> std::io::Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let tmp = temp_beside(&dir.join("ready"));
    let result = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(b"ready")?;
        f.sync_all()
    });
    let _ = std::fs::remove_file(&tmp);
    result
}

/// A file that can't be read (damaged, or from a newer version) is copied to "<name>.bad-<date-time>" before anything
/// can save over it: each different damaged copy is kept (one already kept with the same bytes isn't copied again).
/// Returns where it is.
pub fn keep_damaged(path: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(path).ok()?;
    let dir = path.parent()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let prefix = format!("{name}.bad");
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) && std::fs::read(e.path()).is_ok_and(|b| b == bytes) {
            return Some(e.path());
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // Never over an earlier copy (two in the same second get -2, -3…).
    let keep = (1..1000).map(|n| dir.join(if n == 1 { format!("{prefix}-{stamp}") } else { format!("{prefix}-{stamp}-{n}") })).find(|k| !k.exists())?;
    write(&keep, &bytes).ok()?;
    Some(keep)
}

/// A temporary name beside `path` that no other save uses at the same time.
fn temp_beside(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{name}.{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

#[cfg(not(test))]
fn replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    std::fs::rename(tmp, path)
}

/// Tests can make the swap fail, to check the old file survives.
#[cfg(test)]
fn replace(tmp: &Path, path: &Path) -> std::io::Result<()> {
    if FAIL_REPLACE.with(|f| f.get()) {
        return Err(std::io::Error::other("test: replace failed"));
    }
    std::fs::rename(tmp, path)
}

#[cfg(test)]
thread_local! {
    static FAIL_REPLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Forces the folder entry (the rename) to disk where the system allows it.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Disk full, no permission, or a file another program holds open: said plainly.
fn explain(e: std::io::Error) -> std::io::Error {
    use std::io::ErrorKind as K;
    let why = match e.kind() {
        K::StorageFull => "the disk is full. Free some space and try again",
        K::PermissionDenied => "Church Show isn't allowed to write there. Check the folder's permissions",
        K::ResourceBusy => "another program is using the file. Close it and try again",
        K::ReadOnlyFilesystem => "that disk is read-only",
        _ => return e,
    };
    std::io::Error::new(e.kind(), format!("couldn't save ({why})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("op-safewrite-{}-{}", std::process::id(), crate::doc::new_id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn leftovers(d: &Path) -> usize {
        std::fs::read_dir(d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count()
    }

    #[test]
    fn saves_and_replaces() {
        let d = dir();
        let p = d.join("a.json");
        write(&p, b"one").unwrap();
        write(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert_eq!(leftovers(&d), 0);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_failed_swap_keeps_the_old_file() {
        let d = dir();
        let p = d.join("a.json");
        write(&p, b"good").unwrap();
        FAIL_REPLACE.with(|f| f.set(true));
        assert!(write(&p, b"half").is_err());
        FAIL_REPLACE.with(|f| f.set(false));
        assert_eq!(std::fs::read(&p).unwrap(), b"good");
        assert_eq!(leftovers(&d), 0, "the temporary file is removed");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn damaged_files_are_kept_once_each() {
        let d = dir();
        let p = d.join("lanes.json");
        std::fs::write(&p, b"{broken").unwrap();
        let a = keep_damaged(&p).unwrap();
        assert_eq!(keep_damaged(&p).unwrap(), a, "the same bytes aren't copied again");
        std::fs::write(&p, b"{broken differently").unwrap();
        let b = keep_damaged(&p).unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&a).unwrap(), b"{broken");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cant_be_written_keeps_the_old_file_and_says_why() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir();
        let p = d.join("a.json");
        write(&p, b"good").unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
        let e = write(&p, b"new");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        // (Running as root can write anyway; then there's nothing to check.)
        if let Err(e) = e {
            assert!(e.to_string().contains("allowed"), "{e}");
            assert_eq!(std::fs::read(&p).unwrap(), b"good");
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
