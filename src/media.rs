//! Media references: a picture, video or sound file a slide uses, with its scale mode,
//! looping and end behavior; and help with cloud files that aren't downloaded yet.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScaleMode {
    #[default]
    Fit,
    Fill,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

impl MediaKind {
    /// What kind of media a file extension is ("MP4" or "mp4"). The one list every importer,
    /// panel and slide uses; `None` for anything that isn't a picture, video or audio file.
    pub fn of_ext(ext: &str) -> Option<MediaKind> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" => MediaKind::Image,
            "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" | "wmv" => MediaKind::Video,
            "mp3" | "wav" | "m4a" | "aac" | "aif" | "aiff" | "flac" | "caf" | "wma" | "ogg" => MediaKind::Audio,
            _ => return None,
        })
    }

    /// What kind of media a file is, by its extension.
    pub fn of_path(p: &Path) -> Option<MediaKind> {
        p.extension().and_then(|e| e.to_str()).and_then(MediaKind::of_ext)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EndBehavior {
    /// Hold the last frame.
    #[default]
    Stop,
    /// Clear the media layer.
    Clear,
    Loop,
}

/// A piece of media referenced by a document.
#[derive(Debug, Clone)]
pub struct MediaRef {
    /// Resolved local file, if it could be found.
    pub path: Option<PathBuf>,
    /// The path as written in the document (for error messages).
    pub original: String,
    pub kind: MediaKind,
    pub scale: ScaleMode,
    pub end: EndBehavior,
    /// Thumbnail frame time for videos (usually 1 s).
    pub poster_time: f64,
    /// Transition into this media (seconds), if the cue sets one.
    pub transition: Option<f32>,
}

/// A picture, video, sound or PDF, by its extension: the only files a presentation or project may name.
pub fn is_media_file(path: &Path) -> bool {
    MediaKind::of_path(path).is_some() || crate::pdfpages::is_pdf(path)
}

/// The file ending for a picture, video, sound or PDF whose name lost it, from the first bytes of the file.
pub fn ending_of(head: &[u8]) -> Option<&'static str> {
    let at = |i: usize, sign: &[u8]| head.get(i..i + sign.len()) == Some(sign);
    Some(match () {
        _ if at(0, b"\x89PNG") => "png",
        _ if at(0, b"\xff\xd8\xff") => "jpg",
        _ if at(0, b"GIF8") => "gif",
        _ if at(0, b"BM") => "bmp",
        _ if at(0, b"II*\0") || at(0, b"MM\0*") => "tiff",
        _ if at(0, b"RIFF") && at(8, b"WEBP") => "webp",
        _ if at(0, b"RIFF") && at(8, b"WAVE") => "wav",
        _ if at(0, b"RIFF") && at(8, b"AVI ") => "avi",
        _ if at(4, b"ftyp") && [&b"heic"[..], b"heix", b"mif1", b"msf1"].iter().any(|b| at(8, b)) => "heic",
        _ if at(4, b"ftypM4A") => "m4a",
        _ if at(4, b"ftypqt") || at(4, b"moov") || at(4, b"wide") => "mov",
        _ if at(4, b"ftyp") => "mp4",
        _ if at(0, b"\x1a\x45\xdf\xa3") => "mkv",
        _ if at(0, b"\0\0\x01\xba") || at(0, b"\0\0\x01\xb3") => "mpg",
        _ if at(0, b"\x30\x26\xb2\x75") => "wmv",
        _ if at(0, b"ID3") || at(0, b"\xff\xfb") || at(0, b"\xff\xf3") => "mp3",
        _ if at(0, b"\xff\xf1") || at(0, b"\xff\xf9") => "aac",
        _ if at(0, b"fLaC") => "flac",
        _ if at(0, b"OggS") => "ogg",
        _ if at(0, b"caff") => "caf",
        _ if at(0, b"FORM") && (at(8, b"AIFF") || at(8, b"AIFC")) => "aiff",
        _ if at(0, b"%PDF") => "pdf",
        _ => return None,
    })
}

/// The computer a Windows network path names (`\\\\server\\share\\…`, in any spelling), lower-cased. A device path
/// Church Show never uses gives "?". None: a path on this computer. Reads only the text, never the disk.
fn network_host(path: &Path) -> Option<String> {
    let text = path.to_string_lossy().replace('/', "\\");
    let host = |rest: &str| rest.split('\\').next().unwrap_or_default().to_lowercase();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        // How Windows spells full paths: \\?\C:\… is this computer's disk.
        let b = rest.as_bytes();
        if (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || rest.starts_with("Volume{") {
            return None;
        }
        return Some(match rest.get(..4) {
            Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => host(&rest[4..]),
            _ => "?".into(),
        });
    }
    if text.starts_with(r"\\.\") || text.starts_with(r"\??\") {
        return Some("?".into());
    }
    text.strip_prefix(r"\\").map(host)
}

/// Whether a path that came from somewhere else (a received file, another computer) may be looked at. A path to
/// a network computer isn't, unless one of the `trusted` folders is on that computer: Windows signs in to
/// whatever computer a path names, which would tell a stranger's computer who is signed in here. Ask before any
/// call that touches the disk, even `is_file`.
pub fn may_open(path: &Path, trusted: &[&Path]) -> bool {
    match network_host(path) {
        None => true,
        Some(host) if host == "?" => false,
        Some(host) => trusted.iter().any(|t| network_host(t).as_ref() == Some(&host)),
    }
}

/// The file name at the end of `path` ("" when it has none).
pub fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The file name at the end of a path written on any system.
pub fn file_name_any(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// True when the file is a cloud placeholder (OneDrive/iCloud "online-only"):
/// it exists but its contents must be downloaded before it can play.
pub fn is_online_only(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        std::fs::metadata(path).is_ok_and(|m| m.st_flags() & SF_DATALESS != 0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
        const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
        const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
        std::fs::symlink_metadata(path).is_ok_and(|m| {
            m.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = path;
        false
    }
}

/// Reads a file end to end in the background, which makes the cloud provider download it.
pub fn download_in_background(path: PathBuf) -> std::thread::JoinHandle<std::io::Result<u64>> {
    std::thread::spawn(move || {
        let mut f = std::fs::File::open(&path)?;
        std::io::copy(&mut f, &mut std::io::sink())
    })
}

#[cfg(test)]
mod kind_tests {
    use super::{may_open, MediaKind};
    use std::path::Path;

    #[test]
    fn one_list_names_every_media_file() {
        assert_eq!(MediaKind::of_path(Path::new("/a/Intro.WMV")), Some(MediaKind::Video));
        assert_eq!(MediaKind::of_path(Path::new("bell.caf")), Some(MediaKind::Audio));
        assert_eq!(MediaKind::of_path(Path::new("hymn.ogg")), Some(MediaKind::Audio));
        assert_eq!(MediaKind::of_path(Path::new("old.mpeg")), Some(MediaKind::Video));
        assert_eq!(MediaKind::of_path(Path::new("cross.HEIC")), Some(MediaKind::Image));
        assert_eq!(MediaKind::of_path(Path::new("notes.txt")), None);
        assert_eq!(MediaKind::of_path(Path::new("no-extension")), None);
    }

    #[test]
    fn a_received_path_never_reaches_a_strangers_computer() {
        for p in [
            r"\\evil\s\bg.png", "//evil/s/bg.png", r"\/evil\s\bg.png", r"\\?\UNC\evil\s\bg.png", r"\\?\unc\evil\s\bg.png", "//?/UNC/evil/s/bg.png",
            r"\\evil@SSL@443\s\bg.png", r"\\.\UNC\evil\s\bg.png", r"\\?\GLOBALROOT\Device\Mup\evil\s\bg.png", r"\??\UNC\evil\s\bg.png", r"\\?\",
        ] {
            assert!(!may_open(Path::new(p), &[]), "{p}");
            assert!(!may_open(Path::new(p), &[Path::new(r"\\nas\media"), Path::new(r"C:\Media")]), "{p}");
        }
        for p in [r"C:\Media\bg.png", r"\\?\C:\Media\bg.png", "/Volumes/Media/bg.png", "bg.png", "../bg.png", r"Media\bg.png", ""] {
            assert!(may_open(Path::new(p), &[]), "{p}");
        }
        // Pictures on the church's own network drive still open, however its path is spelled.
        for nas in [r"\\NAS\media", r"\\?\UNC\nas\media"] {
            assert!(may_open(Path::new(r"\\nas\other\bg.png"), &[Path::new(nas)]));
            assert!(may_open(Path::new(r"\\?\UNC\nas\media\bg.png"), &[Path::new(nas)]));
        }
        // No folder makes a device path all right.
        assert!(!may_open(Path::new(r"\\.\pipe\x.png"), &[Path::new(r"\\.\pipe")]));
    }
}
