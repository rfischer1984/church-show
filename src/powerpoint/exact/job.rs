use super::{Format, source_slide_index};
use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(super) struct Job {
    pub root: PathBuf,
    pub input: PathBuf,
    pub images: PathBuf,
}

impl Job {
    pub fn stage(path: &Path, format: Format, temp_parent: &Path) -> Result<Self> {
        let name = format!("church-show-exact-{}", crate::doc::new_id());
        let root = temp_parent.join(&name);
        let mut builder = fs::DirBuilder::new();
        builder.recursive(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&root)
            .context("Create Exact look temporary folder")?;
        let job = Self {
            input: root.join(format!("{name}.{}", format.extension())),
            images: root.join("images"),
            root,
        };
        let source = path
            .canonicalize()
            .context("Find the presentation to import")?;
        ensure!(
            !job.root.canonicalize()?.starts_with(&source),
            "The presentation contains the temporary folder"
        );
        copy_input(&source, &job.input, format == Format::Key)
            .context("Copy presentation for Exact look")?;
        fs::create_dir(&job.images)?;
        Ok(job)
    }

    pub fn run(&self, command: &mut Command, timeout: Duration, app: &str) -> Result<String> {
        // Redirect to files so a verbose or stalled helper cannot deadlock on a pipe.
        let stdout = self.root.join("helper-output");
        let stderr = self.root.join("helper-error");
        let mut child = command
            .stdin(Stdio::null())
            .stdout(File::create(&stdout)?)
            .stderr(File::create(&stderr)?)
            .spawn()
            .with_context(|| format!("Start the {app} export helper"))?;
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < timeout => {
                    std::thread::sleep(Duration::from_millis(25))
                }
                result => {
                    // The only process we terminate is the helper we spawned.
                    let _ = child.kill();
                    let _ = child.wait();
                    result.with_context(|| format!("Wait for the {app} export helper"))?;
                    bail!("{app} took too long to export slides");
                }
            }
        };
        if !status.success() {
            let mut message = Vec::new();
            File::open(stderr)?.take(4096).read_to_end(&mut message)?;
            bail!(
                "{app} could not export slides ({status}): {}",
                String::from_utf8_lossy(&message).trim()
            );
        }
        Ok(fs::read_to_string(stdout)?)
    }

    pub fn publish(&self, output_dir: &Path) -> Result<Vec<PathBuf>> {
        let mut images = Vec::new();
        for entry in fs::read_dir(&self.images)? {
            let entry = entry?;
            let path = entry.path();
            let index = source_slide_index(&path).context("Unexpected slide image name")?;
            ensure!(
                entry.file_type()?.is_file(),
                "Slide {index} export is not a regular file"
            );
            image::ImageReader::with_format(
                std::io::BufReader::new(File::open(&path)?),
                image::ImageFormat::Png,
            )
            .decode()
            .with_context(|| format!("Read exported image for slide {index}"))?;
            images.push((index, path));
        }
        images.sort_unstable_by_key(|(index, _)| *index);
        ensure!(
            images.windows(2).all(|pair| pair[0].0 != pair[1].0),
            "Duplicate source slide in Exact look export"
        );

        fs::create_dir_all(output_dir).context("Create the Exact look output folder")?;
        let mut written = Vec::new();
        let result = images
            .into_iter()
            .try_for_each(|(index, input)| -> Result<()> {
                let path = slide_path(output_dir, index);
                let mut output = File::create_new(&path).with_context(|| {
                    format!("Create the image for slide {index} in the output folder")
                })?;
                written.push(path);
                std::io::copy(&mut File::open(input)?, &mut output)?;
                Ok(())
            });
        if result.is_err() {
            for path in &written {
                let _ = fs::remove_file(path);
            }
        }
        result.map(|()| written)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_input(source: &Path, dest: &Path, allow_package: bool) -> Result<()> {
    let kind = fs::symlink_metadata(source)?.file_type();
    if kind.is_file() {
        fs::copy(source, dest)?;
        // Office can read a read-only source. Only the copy needs to be writable and removable.
        let mut permissions = fs::metadata(dest)?.permissions();
        if permissions.readonly() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                permissions.set_mode(permissions.mode() | 0o200);
            }
            #[cfg(not(unix))]
            permissions.set_readonly(false);
            fs::set_permissions(dest, permissions)?;
        }
    } else if kind.is_dir() && allow_package {
        fs::create_dir(dest)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_input(&entry.path(), &dest.join(entry.file_name()), true)?;
        }
    } else {
        bail!("Expected a presentation file or a Keynote package without linked files");
    }
    Ok(())
}

pub(super) fn slide_path(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("slide-{index:06}.png"))
}

/// The automation scripts report one source index per line. Reject truncated, duplicated,
/// or unordered results before assigning slide images.
pub(super) fn indices(stdout: &str) -> Result<Vec<usize>> {
    let indices = stdout
        .trim()
        .lines()
        .map(str::parse)
        .collect::<Result<Vec<usize>, _>>()
        .context("Read slide numbers returned by the export helper")?;
    ensure!(
        !indices.contains(&0) && indices.windows(2).all(|pair| pair[0] < pair[1]),
        "Invalid source slide order in Exact look export"
    );
    Ok(indices)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
