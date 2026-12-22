//! The I/O half of the saved-output receipt policy (context-controls Task 4).
//!
//! When captured tool output is large (see [`super::output_policy`]), the
//! executor saves the captured bytes under the current session's
//! `<app_data_dir>/tool-results/<session-id>/` directory and returns a
//! bounded head/tail receipt to the model instead of the full text. This
//! module owns:
//!
//! * **Storage** — unique `create_new` files, owner-only directory/file modes
//!   where the platform supports them, and rejection of symlinked output
//!   paths (a pre-existing symlink at the target must never be followed).
//! * **The receipt** — the model-facing text (saved path, byte count, bounded
//!   excerpt, capture completeness, recovery instructions) and the `details`
//!   metadata the UI consumes.
//! * **The failure fallback** — when storage cannot be created safely, the
//!   model still gets a bounded inline excerpt plus a clear save-failure
//!   note; the output is never silently dropped.
//!
//! Security boundaries: the session directory is the ONLY root added to the
//! read boundary (never the parent `tool-results/`), canonicalized with
//! symlink-escape rejection. Sandboxed Bash does NOT gain saved-output
//! access — recovery goes through the dedicated `read`/`grep` tools.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::output_policy::{head_tail_excerpt, should_save};

/// The recovery instruction the receipt appends: how the model gets the rest
/// of the saved output. It names the DEDICATED tools (`read` with
/// `offset`/`limit`, `grep`) — never `bash` — because Sandboxed Bash is not
/// granted saved-output access.
pub const RECOVERY_INSTRUCTION: &str = "Recover the rest with the dedicated `read` tool (page with `offset`/`limit`) or `grep` it — do not re-run the command.";

/// One saved-output outcome, shared by bash and the search tools.
pub struct SavedOutput {
    /// The model-facing receipt text (bounded; replaces the full output).
    pub text: String,
    /// The `details` metadata for UI consumers.
    pub details: Value,
}

/// Save `bytes` under `dir` and build the bounded receipt the model sees.
///
/// `capture_truncated` tells the receipt whether the capture itself hit the
/// executor's safety ceiling: when true, the saved file holds only the
/// captured PREFIX and the receipt must never claim it is complete.
/// `search_truncated` likewise marks output that was already truncated by
/// the tool's own `max_results`/`-m` behaviour before saving.
///
/// When `dir` is `None` (no session tool-results directory configured — every
/// test fixture and an old Supervisor envelope), the output is NOT saved; the
/// receipt still bounds the model-facing text with an inline excerpt and a
/// clear note. The same fallback applies when storage fails.
///
/// Returns `None` when the output is at or under the save threshold (the
/// caller shows it in full, unchanged).
pub fn save_or_receipt(
    dir: Option<&Path>,
    bytes: &[u8],
    capture_truncated: bool,
    search_truncated: bool,
) -> Option<SavedOutput> {
    if !should_save(bytes) {
        return None;
    }
    let saved_bytes = bytes.len();
    let excerpt = head_tail_excerpt(bytes);

    // Try to save. Any failure (no dir, symlinked path, permission, disk
    // full) falls back to the inline excerpt with a clear note — the model
    // still sees a bounded view and is told the save did not happen.
    let saved_path = dir.and_then(|d| write_unique(d, bytes).ok());

    let (text, details) = match &saved_path {
        Some(path) => {
            let completeness = if capture_truncated || search_truncated {
                "The capture was TRUNCATED before saving: the saved file holds only the captured prefix and is NOT the complete output."
            } else {
                "The saved file holds the complete captured output."
            };
            let text = format!(
                "Output saved to {} ({saved_bytes} bytes). {completeness}\n\n{excerpt}\n{RECOVERY_INSTRUCTION}",
                path.display()
            );
            let mut details = json!({
                "saved": true,
                "saved_path": path.to_string_lossy(),
                "saved_bytes": saved_bytes,
                "capture_truncated": capture_truncated,
            });
            if search_truncated {
                details["search_truncated"] = json!(true);
            }
            (text, details)
        }
        None => {
            let reason = match dir {
                None => "no session tool-results directory is configured",
                Some(_) => "the save could not be completed safely",
            };
            let text = format!(
                "Could not save the large output: {reason}. Here is a bounded excerpt ({saved_bytes} bytes captured):\n\n{excerpt}\n{RECOVERY_INSTRUCTION}"
            );
            let mut details = json!({
                "saved": false,
                "saved_path": Value::Null,
                "saved_bytes": saved_bytes,
                "capture_truncated": capture_truncated,
                "save_failed": true,
            });
            if search_truncated {
                details["search_truncated"] = json!(true);
            }
            (text, details)
        }
    };

    Some(SavedOutput { text, details })
}

/// Write `bytes` to a UNIQUE new file under `dir` with `create_new`, refusing
/// to follow a pre-existing symlink at the target. Returns the file's path.
///
/// The directory is created (owner-only modes where supported) if missing.
/// The file name carries a counter + pid so concurrent savers never collide;
/// `create_new(true)` makes any collision an error rather than an overwrite.
fn write_unique(dir: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    // Reject a symlinked output DIRECTORY BEFORE creating anything: a
    // pre-existing symlink at `dir` must never be followed. Check with
    // `symlink_metadata` (which does NOT follow links) before
    // `create_dir_all` (which would silently follow one).
    if dir
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing a symlinked output directory",
        ));
    }
    create_owner_dir(dir)?;
    for attempt in 0u32..1000 {
        let name = format!("output-{}-{attempt}.txt", std::process::id());
        let path = dir.join(name);
        // Reject a symlink at the target itself.
        if path
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing a symlinked output path",
            ));
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut f) => {
                use std::io::Write;
                f.write_all(bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate a unique output file name",
    ))
}

/// Create `dir` (and parents) with owner-only permissions where supported.
fn create_owner_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Best-effort: chmod the leaf dir to owner-only. Failure to chmod is
        // not fatal (the dir may be shared), but the FILE mode is still 0600.
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big_output() -> Vec<u8> {
        // ~40,000 chars — well above the 4,000-token (16,000-char) threshold.
        "x".repeat(40_000).into_bytes()
    }

    #[test]
    fn under_threshold_is_not_saved() {
        assert!(save_or_receipt(None, b"short", false, false).is_none());
    }

    #[test]
    fn above_threshold_without_a_dir_falls_back_to_inline_excerpt() {
        let out = save_or_receipt(None, &big_output(), false, false).expect("a receipt");
        assert!(!out.details["saved"].as_bool().unwrap());
        assert_eq!(out.details["save_failed"], true);
        assert!(out.details["saved_path"].is_null());
        assert!(out.text.contains("Could not save"));
        assert!(out.text.contains("bounded excerpt"));
        // The excerpt is bounded, not the full 40,000 chars.
        assert!(
            out.text.len() < 20_000,
            "receipt is bounded: {}",
            out.text.len()
        );
    }

    #[test]
    fn save_writes_a_unique_file_and_returns_a_bounded_receipt() {
        let dir = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
            "saved-outputs-",
            "save",
        );
        let out =
            save_or_receipt(Some(dir.path()), &big_output(), false, false).expect("a receipt");
        assert!(out.details["saved"].as_bool().unwrap());
        assert!(!out.details["save_failed"].as_bool().unwrap_or(false));
        assert_eq!(out.details["saved_bytes"].as_u64().unwrap(), 40_000);
        assert_eq!(out.details["capture_truncated"], false);
        let path = PathBuf::from(out.details["saved_path"].as_str().unwrap());
        assert!(path.starts_with(dir.path()));
        // The file holds EXACTLY the captured bytes.
        assert_eq!(std::fs::read(&path).unwrap(), big_output());
        // The receipt names the path, the byte count, and the recovery route.
        assert!(out.text.contains("saved"));
        assert!(out.text.contains("40,000") || out.text.contains("40000"));
        assert!(out.text.contains(RECOVERY_INSTRUCTION));
        // A second save lands in a DIFFERENT file (create_new, never overwrite).
        let out2 = save_or_receipt(Some(dir.path()), &big_output(), false, false)
            .expect("a second receipt");
        let path2 = PathBuf::from(out2.details["saved_path"].as_str().unwrap());
        assert_ne!(path, path2, "each save gets a unique file");
    }

    #[test]
    fn capture_truncated_is_marked_and_never_claimed_complete() {
        let dir = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
            "saved-outputs-",
            "trunc",
        );
        let out = save_or_receipt(Some(dir.path()), &big_output(), true, false).expect("a receipt");
        assert_eq!(out.details["capture_truncated"], true);
        assert!(
            out.text.contains("TRUNCATED"),
            "the receipt says the capture was truncated: {}",
            out.text
        );
        assert!(
            !out.text.contains("complete captured output"),
            "never claims completeness when the capture was truncated"
        );
    }

    #[test]
    fn search_truncated_is_marked_without_claiming_a_complete_search() {
        let dir = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
            "saved-outputs-",
            "search-trunc",
        );
        let out = save_or_receipt(Some(dir.path()), &big_output(), false, true).expect("a receipt");
        assert_eq!(out.details["search_truncated"], true);
        assert!(
            out.text.contains("TRUNCATED"),
            "the receipt flags the pre-truncated search output"
        );
    }

    #[test]
    fn a_symlinked_output_directory_is_rejected() {
        #[cfg(unix)]
        {
            let base = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
                "saved-outputs-",
                "symlink",
            );
            let real = base.path().join("real");
            std::fs::create_dir_all(&real).unwrap();
            let link = base.path().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(
                write_unique(&link, b"data").is_err(),
                "a symlinked output dir must be refused"
            );
        }
    }

    #[test]
    fn a_symlinked_output_file_is_rejected() {
        #[cfg(unix)]
        {
            let dir = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
                "saved-outputs-",
                "symlink-file",
            );
            // Pre-create the exact name the first attempt would use.
            let target = dir
                .path()
                .join(format!("output-{}-0.txt", std::process::id()));
            let victim = dir.path().join("victim.txt");
            std::fs::write(&victim, b"do not touch").unwrap();
            std::os::unix::fs::symlink(&victim, &target).unwrap();
            assert!(
                write_unique(dir.path(), b"data").is_err(),
                "a symlink at the output path must be refused, not followed"
            );
            assert_eq!(
                std::fs::read(&victim).unwrap(),
                b"do not touch",
                "the symlink target was never written through"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn saved_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
            "saved-outputs-",
            "modes",
        );
        let out =
            save_or_receipt(Some(dir.path()), &big_output(), false, false).expect("a receipt");
        let path = PathBuf::from(out.details["saved_path"].as_str().unwrap());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode & 0o077, 0, "group/other have no permissions: {mode:o}");
    }
}
