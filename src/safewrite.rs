//! Saving a file so a crash, a power cut or a full disk never leaves it half written: the new bytes go to a temporary
//! file beside it, are forced to disk, and only then take its place (one rename, which either happens or doesn't). The
//! folder entry is forced to disk too. If anything fails, the file that was there stays as it was and the temporary
//! file is removed.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Writes `bytes` to `path` safely (see the module notes). The error says what went wrong in plain words.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_then(path, bytes, |tmp| replace(tmp, path))
}

/// Like `write`, and keeps the bytes in memory for `read`. On Windows the first opening of a new file can wait
/// seconds for a virus scan, so a presentation that was just saved isn't opened again to read it.
pub fn write_kept(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_then(path, bytes, |tmp| {
        // Held over the swap, so two saves of one file can't leave the bytes of one with the stamp of the other.
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let key = key(path);
        kept.retain(|k| k.path != key);
        replace(tmp, path)?;
        remember(&mut kept, path, bytes);
        Ok(())
    })
}

/// Keeps the bytes of a file saved another way for `read`. Only for a file whose name is made from its contents, so
/// that no other save can put different bytes there.
pub fn keep(path: &Path, bytes: &[u8]) {
    remember(&mut KEPT.lock().unwrap_or_else(|e| e.into_inner()), path, bytes);
}

fn remember(kept: &mut VecDeque<Kept>, path: &Path, bytes: &[u8]) {
    let key = key(path);
    kept.retain(|k| k.path != key);
    if bytes.len() > KEEP_BYTES {
        return;
    }
    let Some(stamp) = std::fs::metadata(path).ok().and_then(|m| Stamp::of(&m)) else { return };
    kept.push_back(Kept { path: key, stamp, bytes: bytes.into() });
    while kept.iter().map(|k| k.bytes.len()).sum::<usize>() > KEEP_ALL_BYTES {
        kept.pop_front();
    }
}

/// A file's bytes: from memory if `write_kept` saved it lately and it hasn't changed since, else from the disk.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    match kept(path) {
        Some((bytes, _)) => Ok(bytes.to_vec()),
        None => std::fs::read(path),
    }
}

/// The bytes `write_kept` saved, with the file's details, if it's still the same file.
pub fn kept(path: &Path) -> Option<(Arc<[u8]>, std::fs::Metadata)> {
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let key = key(path);
    let found = kept.iter().find(|k| k.path == key)?;
    let now = std::fs::metadata(path).ok()?;
    (Stamp::of(&now)? == found.stamp).then(|| (found.bytes.clone(), now))
}

/// The biggest file kept (slides, and most pictures), and the most kept at once: the oldest goes first.
pub const KEEP_BYTES: usize = 8 << 20;
const KEEP_ALL_BYTES: usize = 32 << 20;
static KEPT: Mutex<VecDeque<Kept>> = Mutex::new(VecDeque::new());

struct Kept {
    path: PathBuf,
    stamp: Stamp,
    bytes: Arc<[u8]>,
}

/// What changes when anything else saves the file.
#[derive(PartialEq)]
struct Stamp {
    size: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    file: (u64, u64),
}

impl Stamp {
    fn of(m: &std::fs::Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            size: m.len(),
            modified: m.modified().ok()?,
            #[cfg(unix)]
            file: (m.dev(), m.ino()),
        })
    }
}

/// Windows gives a full path a `\\?\` start when it is looked up: the same file either way.
fn key(path: &Path) -> PathBuf {
    path.to_str().and_then(|p| p.strip_prefix(r"\\?\")).map_or_else(|| path.to_path_buf(), PathBuf::from)
}

fn write_then(path: &Path, bytes: &[u8], swap: impl FnOnce(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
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
        swap(&tmp)?;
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
    fn a_file_just_saved_is_read_from_memory_until_something_else_changes_it() {
        let d = dir();
        let p = d.join("a.bcog");
        write_kept(&p, b"one").unwrap();
        assert_eq!(&*kept(&p).unwrap().0, b"one");
        write_kept(&p, b"two").unwrap();
        assert_eq!(read(&p).unwrap(), b"two");
        // The same size, saved by something else (sync, another copy of Church Show).
        write(&p, b"six").unwrap();
        assert!(kept(&p).is_none());
        assert_eq!(read(&p).unwrap(), b"six");
        write_kept(&p, b"ten").unwrap();
        std::fs::remove_file(&p).unwrap();
        assert!(read(&p).is_err(), "a removed file isn't read from memory");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_failed_swap_keeps_the_old_file_in_memory_too() {
        let d = dir();
        let p = d.join("a.bcog");
        write_kept(&p, b"good").unwrap();
        FAIL_REPLACE.with(|f| f.set(true));
        assert!(write_kept(&p, b"half").is_err());
        FAIL_REPLACE.with(|f| f.set(false));
        assert_eq!(read(&p).unwrap(), b"good");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_big_file_is_read_from_the_disk() {
        let d = dir();
        let p = d.join("a.bcog");
        write_kept(&p, b"small").unwrap();
        write_kept(&p, &vec![7; KEEP_BYTES + 1]).unwrap();
        assert!(kept(&p).is_none());
        assert_eq!(read(&p).unwrap().len(), KEEP_BYTES + 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_windows_full_path_is_the_same_file() {
        assert_eq!(key(Path::new(r"\\?\C:\Shows\a.bcog")), key(Path::new(r"C:\Shows\a.bcog")));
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
