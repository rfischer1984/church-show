use super::{
    Format,
    job::{Job, indices, slide_path},
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    ffi::{OsString, c_void},
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// App Paths is a lookup only. Checking for PowerPoint never activates COM.
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
}

fn installed() -> bool {
    const HKCU: isize = -2147483647;
    const HKLM: isize = -2147483646;
    const EXPANDED_STRING: u32 = 0x06; // REG_SZ or REG_EXPAND_SZ
    const WOW64_64: u32 = 0x0001_0000;
    const WOW64_32: u32 = 0x0002_0000;
    let sub_key: Vec<_> = r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\POWERPNT.EXE"
        .encode_utf16()
        .chain([0])
        .collect();
    [(HKCU, 0), (HKLM, WOW64_64), (HKLM, WOW64_32)]
        .into_iter()
        .any(|(key, view)| {
            let mut buffer = [0u16; 1024];
            let mut bytes = size_of_val(&buffer) as u32;
            // The key string is terminated. RegGetValueW bounds the write by the supplied byte count.
            let code = unsafe {
                RegGetValueW(
                    key,
                    sub_key.as_ptr(),
                    std::ptr::null(),
                    EXPANDED_STRING | view,
                    std::ptr::null_mut(),
                    buffer.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            if code != 0 {
                return false;
            }
            let length = buffer
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(buffer.len());
            let value = OsString::from_wide(&buffer[..length]);
            let path = Path::new(&value);
            path.is_absolute() && path.is_file()
        })
}

fn powershell() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    (path.is_absolute() && path.is_file()).then_some(path)
}

pub(super) fn available(format: Format) -> bool {
    format != Format::Key && powershell().is_some() && installed()
}

pub(super) fn render(path: &Path, format: Format, include_hidden: bool) -> Result<Job> {
    let program = powershell().context("Windows PowerShell is unavailable")?;
    let job = Job::stage(path, format, &std::path::absolute(std::env::temp_dir())?)?;
    super::preflight::check(&job.input, format)?;
    // PowerShell 5 accepts UTF-16LE for -EncodedCommand. Only the bundled script
    // is encoded. Paths and options are passed separately through the child environment.
    let script = include_str!("powerpoint.ps1")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let encoded = STANDARD.encode(script);
    let command = |mode| {
        let mut command = Command::new(&program);
        command
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
            ])
            .arg(&encoded)
            .env("CHURCH_SHOW_EXACT_INPUT", &job.input)
            .env("CHURCH_SHOW_EXACT_OUTPUT", &job.images)
            .env(
                "CHURCH_SHOW_EXACT_HIDDEN",
                if include_hidden { "1" } else { "0" },
            )
            .env("CHURCH_SHOW_EXACT_MODE", mode);
        command
    };
    let stdout = match job.run(
        &mut command("render"),
        Duration::from_secs(180),
        "PowerPoint",
    ) {
        Ok(stdout) => stdout,
        Err(error) => {
            let _ = job.run(
                &mut command("cleanup"),
                Duration::from_secs(8),
                "PowerPoint",
            );
            return Err(error);
        }
    };
    let indices = indices(&stdout)?;
    ensure!(
        indices
            .iter()
            .all(|&index| slide_path(&job.images, index).is_file())
            && std::fs::read_dir(&job.images)?.count() == indices.len(),
        "PowerPoint did not produce one image per requested slide"
    );
    Ok(job)
}
