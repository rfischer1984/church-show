#[path = "pdf.rs"]
mod pdf;

use super::{
    Format,
    job::{Job, indices, slide_path},
};
use anyhow::{Context, Result, ensure};
use objc2::{class, msg_send, rc::Retained};
use objc2_foundation::{NSString, NSURL};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const POWERPOINT: &str = "com.microsoft.Powerpoint";
const KEYNOTE: &str = "com.apple.iWork.Keynote";

#[derive(Clone, Copy)]
enum App {
    PowerPoint,
    Keynote,
}

impl App {
    fn name(self) -> &'static str {
        match self {
            Self::PowerPoint => "PowerPoint",
            Self::Keynote => "Keynote",
        }
    }

    fn bundle_id(self) -> &'static str {
        match self {
            Self::PowerPoint => POWERPOINT,
            Self::Keynote => KEYNOTE,
        }
    }

    fn installed(self) -> bool {
        objc2::rc::autoreleasepool(|_| {
            // NSWorkspace lookup reads Launch Services registration without opening the app.
            // NSWorkspace's URL lookup may be called from any thread.
            unsafe {
                let workspace: Retained<objc2::runtime::AnyObject> =
                    msg_send![class!(NSWorkspace), sharedWorkspace];
                let bundle_id = NSString::from_str(self.bundle_id());
                let url: Option<Retained<NSURL>> =
                    msg_send![&*workspace, URLForApplicationWithBundleIdentifier: &*bundle_id];
                url.is_some()
            }
        })
    }

    fn script(self) -> &'static str {
        match self {
            Self::PowerPoint => include_str!("powerpoint.applescript"),
            Self::Keynote => include_str!("keynote.applescript"),
        }
    }

    fn temp_parent(self) -> PathBuf {
        // Office's sandbox only permits programmatic exports to locations it can write.
        // Use a private child of its Documents directory when the container exists.
        if let Some(home) = std::env::home_dir() {
            let container = home.join("Library/Containers").join(self.bundle_id());
            let documents = container.join("Data/Documents");
            if let (Ok(container), Ok(documents)) =
                (container.canonicalize(), documents.canonicalize())
                && documents == container.join("Data/Documents")
                && documents.is_dir()
            {
                return documents;
            }
        }
        std::env::temp_dir()
    }
}

fn select(format: Format) -> Option<App> {
    match format {
        Format::Key => App::Keynote.installed().then_some(App::Keynote),
        Format::Ppt | Format::Pptx => {
            // Prefer PowerPoint's own rendering for PowerPoint files.
            [App::PowerPoint, App::Keynote]
                .into_iter()
                .find(|app| app.installed())
        }
    }
}

pub(super) fn available(format: Format) -> bool {
    select(format).is_some()
}

pub(super) fn render(path: &Path, format: Format, include_hidden: bool) -> Result<Job> {
    let app = select(format).context("No compatible slide renderer is installed")?;
    let job = Job::stage(path, format, &app.temp_parent())?;
    super::preflight::check(&job.input, format)?;
    let input = job.input.canonicalize()?;
    let intermediate = job.root.canonicalize()?.join(match app {
        App::PowerPoint => "rendered.pdf",
        App::Keynote => "rendered",
    });
    let command = |mode| {
        let mut command = Command::new("/usr/bin/osascript");
        command
            .args(["-e", app.script(), "--"])
            .arg(&input)
            .arg(&intermediate)
            .arg(if include_hidden { "include" } else { "skip" })
            .arg(mode);
        command
    };
    let stdout = match job.run(&mut command("render"), Duration::from_secs(180), app.name()) {
        Ok(stdout) => stdout,
        Err(error) if error.to_string().contains("(-1743)") => {
            return Err(error.context(format!(
                "Allow Church Show to control {} in System Settings → Privacy & Security → Automation",
                app.name()
            )));
        }
        Err(error) => {
            // A timed-out Apple event can leave the copy open. Attempt to close only
            // the document at the private staged path, even after killing osascript.
            let _ = job.run(&mut command("cleanup"), Duration::from_secs(8), app.name());
            return Err(error);
        }
    };
    let indices = indices(&stdout)?;
    if !indices.is_empty() {
        match app {
            App::PowerPoint => pdf::rasterize(&intermediate, &indices, &job.images)?,
            App::Keynote => collect_keynote_images(&intermediate, &indices, &job.images)?,
        }
    }
    Ok(job)
}

fn collect_keynote_images(export: &Path, indices: &[usize], images: &Path) -> Result<()> {
    // Keynote uses the exported folder name plus an ordered numeric suffix. The suffix
    // can be a compact sequence after skipped slides, so pair it with the script's indices.
    let mut numbered = Vec::new();
    for entry in fs::read_dir(export).context("Read exported Keynote images")? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("png") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .context("Invalid Keynote image name")?;
        let suffix = stem.trim_end_matches(|ch: char| ch.is_ascii_digit());
        let number: usize = stem[suffix.len()..]
            .parse()
            .context("Keynote image name has no slide number")?;
        ensure!(
            entry.file_type()?.is_file(),
            "Keynote exported an invalid slide image"
        );
        numbered.push((number, path));
    }
    numbered.sort_unstable_by_key(|(number, _)| *number);
    ensure!(
        numbered.len() == indices.len() && numbered.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "Keynote returned an unexpected number or order of slide images"
    );
    for ((_, input), &index) in numbered.into_iter().zip(indices) {
        fs::rename(input, slide_path(images, index))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keynote_image_order_uses_numeric_suffix_and_preserves_gaps() {
        let root = std::env::temp_dir().join(crate::doc::new_id());
        fs::create_dir(&root).unwrap();
        let job = Job {
            input: root.join("input.key"),
            images: root.join("images"),
            root,
        };
        let exported = job.root.join("rendered");
        fs::create_dir(&exported).unwrap();
        fs::create_dir(&job.images).unwrap();
        for index in [10, 1, 2] {
            fs::write(
                exported.join(format!("rendered.{index}.png")),
                index.to_string(),
            )
            .unwrap();
        }
        assert!(collect_keynote_images(&exported, &[1, 3], &job.images).is_err());
        collect_keynote_images(&exported, &[1, 3, 11], &job.images).unwrap();
        assert_eq!(fs::read_to_string(slide_path(&job.images, 3)).unwrap(), "2");
        assert_eq!(
            fs::read_to_string(slide_path(&job.images, 11)).unwrap(),
            "10"
        );
    }
}
