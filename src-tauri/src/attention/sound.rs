//! Native Linux alert cue playback (ADR 0133 Linux fix).
//!
//! WHY RUST PLAYS THE CUE ON LINUX INSTEAD OF `<audio>`:
//! Inside a Linux AppImage, Tauri's `AppRun` exports `GST_PLUGIN_SYSTEM_PATH_1_0`
//! pointing at a nonexistent `$APPDIR/usr/lib/gstreamer-1.0` directory (Tauri
//! does not bundle GStreamer plugins). Calling `new Audio("/sounds/pop.mp3").play()`
//! in WebKitGTK invokes `WebCore::MediaPlayerPrivateGStreamer::createAudioSink()`,
//! which hits a fatal `abort()` (`SIGABRT`) when no audio sink plugin is found —
//! killing `WebKitWebProcess` and leaving the frameless transparent GTK window
//! alive and completely invisible.
//!
//! Playing the embedded MP3 bytes via a host player (`pw-play` / `paplay` /
//! `ffplay` / `mpg123`) with AppImage env vars scrubbed (`hostenv::for_child()`)
//! keeps audio completely outside WebKitGTK/GStreamer so a missing decoder or
//! audio daemon can never crash the UI.
//!
//! Off Linux, [`play_native`] returns `false` so Windows (WebView2) and macOS
//! (WKWebView) keep using the webview's `<audio>` element unchanged.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

const POP_MP3: &[u8] = include_bytes!("../../../public/sounds/pop.mp3");
const CHIME_MP3: &[u8] = include_bytes!("../../../public/sounds/chime.mp3");
const ALERT_MP3: &[u8] = include_bytes!("../../../public/sounds/alert.mp3");

/// Look up the embedded MP3 bytes for a preset id, verbatim (no trimming, no
/// case-folding, no clamping — the same rule as `src/lib/alertSound.ts`).
pub fn preset_bytes(id: &str) -> Option<&'static [u8]> {
    match id {
        "pop" => Some(POP_MP3),
        "chime" => Some(CHIME_MP3),
        "alert" => Some(ALERT_MP3),
        _ => None,
    }
}

/// Ordered host audio players tried on Linux, with their CLI arguments for `path`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn player_candidates(path: &Path) -> Vec<(&'static str, Vec<OsString>)> {
    let p = path.as_os_str().to_os_string();
    vec![
        ("pw-play", vec![p.clone()]),
        ("paplay", vec![p.clone()]),
        (
            "ffplay",
            vec![
                OsString::from("-nodisp"),
                OsString::from("-autoexit"),
                OsString::from("-loglevel"),
                OsString::from("quiet"),
                p.clone(),
            ],
        ),
        ("mpg123", vec![OsString::from("-q"), p]),
    ]
}

/// Write `bytes` to `<dir>/<id>.mp3` if missing or size-mismatched, returning
/// the path. Pure filesystem helper — testable in a tempdir without spawning.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn cache_sound_file(dir: &Path, id: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{id}.mp3"));
    let up_to_date = std::fs::metadata(&path)
        .map(|m| m.len() == bytes.len() as u64)
        .unwrap_or(false);
    if !up_to_date {
        let tmp = dir.join(format!(".{id}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(path)
}

/// Play a preset alert cue natively if supported on this OS.
///
/// Returns `true` when this OS owns playback (Linux — including silent/unknown
/// ids so the renderer never falls back to WebKitGTK `<audio>`), and `false` on
/// Windows/macOS where the webview handles `<audio>` directly.
pub fn play_native(id: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Some(bytes) = preset_bytes(id) else {
            return true;
        };
        let id_owned = id.to_string();
        std::thread::spawn(move || {
            play_linux_blocking(&id_owned, bytes);
        });
        true
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = id;
        false
    }
}

#[cfg(target_os = "linux")]
fn play_linux_blocking(id: &str, bytes: &[u8]) {
    use std::process::{Command, Stdio};

    let base = dirs::runtime_dir().unwrap_or_else(std::env::temp_dir);
    let dir = base.join("archimedes-sounds");
    let path = match cache_sound_file(&dir, id, bytes) {
        Ok(p) => p,
        Err(e) => {
            crate::agent::debuglog::log(&format!(
                "attention: sound: failed to stage {id}.mp3: {e}"
            ));
            return;
        }
    };

    let patch = fulcrum_harness::hostenv::for_child();
    for (bin, args) in player_candidates(&path) {
        let mut cmd = Command::new(bin);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        patch.apply_std(&mut cmd);
        match cmd.spawn() {
            Ok(mut child) => {
                // Reap the child so repeated cues never leave zombie processes.
                let _ = child.wait();
                return;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                crate::agent::debuglog::log(&format!("attention: sound: {bin} failed: {e}"));
                continue;
            }
        }
    }
    crate::agent::debuglog::log(&format!(
        "attention: sound: no supported audio player found for {id}"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_bytes_matches_the_three_shipped_clips_verbatim() {
        assert!(preset_bytes("pop").is_some_and(|b| !b.is_empty()));
        assert!(preset_bytes("chime").is_some_and(|b| !b.is_empty()));
        assert!(preset_bytes("alert").is_some_and(|b| !b.is_empty()));
        for silent in ["system", "none", "", "Pop", "pop ", "bell", "../pop"] {
            assert!(
                preset_bytes(silent).is_none(),
                "unexpected preset match for {silent:?}"
            );
        }
    }

    #[test]
    fn player_candidates_prefers_pw_play_then_paplay_then_fallbacks() {
        let p = Path::new("/run/user/1000/archimedes-sounds/pop.mp3");
        let list = player_candidates(p);
        let bins: Vec<&str> = list.iter().map(|(b, _)| *b).collect();
        assert_eq!(bins, vec!["pw-play", "paplay", "ffplay", "mpg123"]);
        assert_eq!(list[0].1, vec![OsString::from(p)]);
        assert_eq!(list[1].1, vec![OsString::from(p)]);
    }

    #[test]
    fn cache_sound_file_writes_and_is_idempotent() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("sounds");
        let p1 = cache_sound_file(&dir, "pop", POP_MP3).unwrap();
        assert_eq!(std::fs::read(&p1).unwrap(), POP_MP3);
        let p2 = cache_sound_file(&dir, "pop", POP_MP3).unwrap();
        assert_eq!(p1, p2);
        assert_eq!(std::fs::read(&p2).unwrap(), POP_MP3);
    }

    #[test]
    fn play_native_returns_true_on_linux_even_for_silent_ids() {
        // On Linux, `play_native` owns the decision for every id (including
        // silent ones) so the renderer never falls back to WebKitGTK `<audio>`.
        assert_eq!(play_native("none"), cfg!(target_os = "linux"));
        assert_eq!(play_native("system"), cfg!(target_os = "linux"));
        assert_eq!(play_native("unknown"), cfg!(target_os = "linux"));
    }
}
