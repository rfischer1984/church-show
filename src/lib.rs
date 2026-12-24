//! Church Show: presentation software for churches and events.

pub mod bible;
pub mod hear;
pub mod doc;
pub mod library;
pub mod edit;
pub mod looks;
pub mod media;
pub mod pdfpages;
pub mod platform;
#[cfg(feature = "native-workspace")]
pub mod powerpoint;
pub mod render;
pub mod rtf;
pub mod safewrite;
pub mod scene;
pub mod scripture;
pub mod themes;
pub mod trivia;
#[cfg(any(target_os = "macos", windows))]
#[path = "playback.rs"]
pub mod video;
#[cfg(any(target_os = "macos", windows))]
pub mod video_mpv;
#[cfg(target_os = "macos")]
#[path = "video.rs"]
mod video_sys;
#[cfg(windows)]
#[path = "video_win.rs"]
mod video_sys;

/// The changelog shown on the About page (newest release first).
pub const CHANGELOG: &str = include_str!("../CHANGELOG.md");

/// "0.1.0 alpha": the version plus its stage (alpha / beta), from the newest changelog entry.
pub fn version_label() -> String {
    let v = env!("CARGO_PKG_VERSION");
    let stage = CHANGELOG
        .lines()
        .find_map(|l| l.strip_prefix("## "))
        .and_then(|h| h.split(" — ").next())
        .and_then(|h| h.strip_prefix(v))
        .map(str::trim)
        .unwrap_or("");
    if stage.is_empty() { v.to_string() } else { format!("{v} {stage}") }
}

#[cfg(test)]
mod release_tests {
    #[test]
    fn changelog_matches_the_version() {
        let top = super::CHANGELOG.lines().find_map(|l| l.strip_prefix("## ")).expect("a release heading");
        assert!(top.starts_with(&format!("{} ", env!("CARGO_PKG_VERSION"))), "CHANGELOG's newest entry ({top}) must be this version");
        assert!(super::version_label().starts_with(env!("CARGO_PKG_VERSION")));
    }
}
