//! Local slide-image export through an installed PowerPoint or Keynote.
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
#[path = "exact/mac.rs"]
mod platform;
#[cfg(windows)]
#[path = "exact/windows.rs"]
mod platform;

#[cfg(any(target_os = "macos", windows, test))]
#[path = "exact/job.rs"]
mod job;

#[cfg(any(target_os = "macos", windows, test))]
#[path = "exact/preflight.rs"]
mod preflight;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Pptx,
    Ppt,
    Key,
}

impl Format {
    fn parse(ext: &str) -> Option<Self> {
        match ext
            .strip_prefix('.')
            .unwrap_or(ext)
            .to_ascii_lowercase()
            .as_str()
        {
            "pptx" => Some(Self::Pptx),
            "ppt" => Some(Self::Ppt),
            "key" => Some(Self::Key),
            _ => None,
        }
    }

    #[cfg(any(target_os = "macos", windows, test))]
    fn extension(self) -> &'static str {
        match self {
            Self::Pptx => "pptx",
            Self::Ppt => "ppt",
            Self::Key => "key",
        }
    }
}

/// Checks for an installed renderer without starting it. Accepts an extension with or without a dot.
pub fn available(ext: &str) -> bool {
    let Some(format) = Format::parse(ext) else {
        return false;
    };
    #[cfg(any(target_os = "macos", windows))]
    return platform::available(format);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = format;
        false
    }
}

/// Exports PNGs in source order. Each basename is `slide-000001.png` (a one-based
/// source index, padded to at least six digits). Hidden slides leave gaps when
/// omitted. Existing files in the output directory are never overwritten.
///
/// This is a blocking operation. Call it from an import worker.
pub fn render(path: &Path, include_hidden: bool, output_dir: &Path) -> Result<Vec<PathBuf>> {
    let format = path
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(Format::parse)
        .context("Exact look supports PowerPoint (.pptx, .ppt) and Keynote (.key) files")?;
    #[cfg(any(target_os = "macos", windows))]
    {
        // PowerPoint's macro setting is application-wide. Serialize our own use of it.
        static EXPORT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _export = EXPORT
            .lock()
            .map_err(|_| anyhow::anyhow!("Exact look export is unavailable"))?;
        if !platform::available(format) {
            bail!("Install a compatible PowerPoint or Keynote app to use Exact look");
        }
        let images = platform::render(path, format, include_hidden)?;
        images.publish(output_dir)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (format, include_hidden, output_dir);
        bail!("Exact look requires PowerPoint on Windows or PowerPoint or Keynote on Mac");
    }
}

/// Returns the one-based source slide index from a path returned by [render].
pub fn source_slide_index(path: &Path) -> Option<usize> {
    let digits = path
        .file_name()?
        .to_str()?
        .strip_prefix("slide-")?
        .strip_suffix(".png")?;
    if digits.len() < 6 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&index| index > 0)
}
