//! The Church Show.app entry point: hands over to the bundled `present`, which
//! opens the workspace window. Arguments (e.g. from Terminal) are passed through.
//!
//! Output goes to ~/Library/Logs/Church Show/present.log (Help → Show Log Files).

use std::os::unix::process::CommandExt;
use std::process::Command;

fn log_file() -> Option<std::fs::File> {
    let dir = churchshow::platform::logs_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join("present.log");
    // Keep the previous run's log for troubleshooting.
    let _ = std::fs::rename(&path, dir.join("present.previous.log"));
    std::fs::File::create(path).ok()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("present"))).unwrap_or_else(|| "present".into());
    let mut cmd = Command::new(&exe);
    // The Native Test app: its bundle has this marker, and it opens the native workspace.
    let native = exe.parent().and_then(|d| d.parent()).is_some_and(|c| c.join("Resources/native-workspace").exists());
    if native && !args.iter().any(|a| a == "--native") {
        cmd.arg("--native");
    }
    cmd.args(&args);
    if let Some(f) = log_file()
        && let Ok(f2) = f.try_clone() {
            cmd.stdout(f).stderr(f2);
        }
    let e = cmd.exec();
    let _ = Command::new("/usr/bin/osascript")
        .args(["-e", &format!("display alert \"Church Show\" message \"Couldn't start: {}\" as critical", e.to_string().replace('"', "'"))])
        .status();
    std::process::exit(1);
}
