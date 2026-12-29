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

use crate::tools::{ContentBlock, ToolResult};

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

/// Build the completeness disclosure shared by saved and fallback receipts.
///
/// `capture_truncated` means the executor's capture ceiling was hit, so only
/// a prefix was captured. `search_truncated` means the tool's own
/// `max_results`/`-m` behaviour bounded the output before saving; that is a
/// different cause and must not be conflated with capture truncation.
fn completeness(capture_truncated: bool, search_truncated: bool, saved: bool) -> String {
    if saved {
        // Keep the saved-path wording stable: capture truncation takes
        // precedence, while search truncation is called out separately when
        // the capture itself is complete.
        if capture_truncated {
            return "The capture was TRUNCATED before saving: the saved file holds only the captured prefix and is NOT the complete output.".to_string();
        }
        if search_truncated {
            return "The search output was TRUNCATED by max_results before saving: the saved file holds the complete captured output, but it is NOT the complete search result.".to_string();
        }
        return "The saved file holds the complete captured output.".to_string();
    }

    // A fallback excerpt is bounded even when the capture was complete, so it
    // must never be described as the complete captured output. Disclose each
    // truncation cause independently; a capture-ceiling failure can also hide
    // a search that was already limited by max_results.
    let mut disclosures = Vec::new();
    if capture_truncated {
        disclosures.push(
            "The capture was TRUNCATED before saving: only the captured prefix is available, and the bounded excerpt is NOT the complete output.",
        );
    }
    if search_truncated {
        disclosures.push(
            "The search output was TRUNCATED by max_results before saving: the captured output was complete, but the bounded excerpt is NOT the complete search result.",
        );
    }
    if !disclosures.is_empty() {
        return disclosures.join(" ");
    }
    "The captured output was complete, but only a bounded excerpt is shown because the full output was not saved.".to_string()
}

/// Offload oversized text blocks inside any `ToolResult` (e.g. MCP or
/// codemode results) through [`save_or_receipt`], preserving non-text blocks
/// (such as images) and `is_error`.
pub fn offload_oversized_tool_result(dir: Option<&Path>, mut result: ToolResult) -> ToolResult {
    let mut receipt_details: Option<Value> = None;
    for block in &mut result.content {
        if let ContentBlock::Text { text } = block {
            if let Some(saved) = save_or_receipt(dir, text.as_bytes(), false, false) {
                *text = saved.text;
                receipt_details = Some(saved.details);
            }
        }
    }
    if let Some(saved_details) = receipt_details {
        match (&mut result.details, saved_details) {
            (Some(Value::Object(existing)), Value::Object(extra)) => {
                for (k, v) in extra {
                    existing.insert(k, v);
                }
            }
            (slot, details) => *slot = Some(details),
        }
    }
    result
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
            let completeness = completeness(capture_truncated, search_truncated, true);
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
            let completeness = completeness(capture_truncated, search_truncated, false);
            let text = format!(
                "Could not save the large output: {reason}. The full output was not saved and is unavailable. Re-running may be necessary if the missing output is needed. Here is a bounded excerpt ({saved_bytes} bytes captured). {completeness}\n\n{excerpt}"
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
///
/// RACE NOTE (reviewer TOCTOU): the `symlink_metadata` pre-check on the target
/// path is a TOCTOU-vulnerable check — an attacker could swap in a symlink
/// between the check and the `open()` call. The REAL race defense is
/// `create_new(true)` (O_EXCL on Unix): the open either creates a NEW file
/// atomically or fails with `AlreadyExists`. A symlink planted between the
/// pre-check and the open would cause `create_new` to fail (the path exists),
/// not to be followed. The pre-check is a fast-path optimization, NOT a
/// complete race defense — the O_EXCL semantics are what actually prevent
/// following a planted symlink. Do not rely on the pre-check alone.
fn write_unique(dir: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    // Reject a symlinked output DIRECTORY BEFORE creating anything: a
    // pre-existing symlink at `dir` must never be followed. Check every
    // existing component, not just the leaf: `create_dir_all` follows a
    // symlinked ancestor when it creates the missing directories below it.
    reject_symlinked_ancestors(dir)?;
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

/// Reject a symlink anywhere in `dir`'s existing path before `create_dir_all`.
///
/// `create_dir_all` follows a symlinked ancestor while creating missing
/// components. Walking from the filesystem root down, and using
/// `symlink_metadata` (which does not follow links), makes that write-through
/// impossible without changing the normal creation path.
fn reject_symlinked_ancestors(dir: &Path) -> std::io::Result<()> {
    let mut current = PathBuf::new();
    for component in dir.components() {
        current.push(component.as_os_str());
        if current
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing a symlinked output directory or ancestor",
            ));
        }
    }
    Ok(())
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

    fn scratch(prefix: &str, tag: &str) -> archimedes_codes_harness_core::test_support::ScratchDir {
        // `in_env_temp` preserves the raw spelling of `temp_dir()`. On macOS
        // that can include the system `/var` symlink, while these tests need a
        // canonical root so only the fixture's own link is rejected.
        let base = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory exists");
        archimedes_codes_harness_core::test_support::ScratchDir::in_dir(&base, prefix, tag)
            .expect("a scratch directory can be created below the canonical temp root")
    }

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
        // Without a saved file there is nothing to read or grep: the fallback
        // must say the full output is unavailable rather than directing the
        // model to a nonexistent saved path.
        assert!(
            out.text.contains("full output was not saved"),
            "the fallback states that nothing was saved: {}",
            out.text
        );
        assert!(
            out.text.contains("unavailable"),
            "the fallback says the full output is unavailable: {}",
            out.text
        );
        assert!(
            out.text.contains("Re-running may be necessary"),
            "the fallback does not rule out re-running: {}",
            out.text
        );
        assert!(
            !out.text.contains("full output saved"),
            "the fallback excerpt must not claim that the full output was saved: {}",
            out.text
        );
        assert!(
            !out.text.contains(RECOVERY_INSTRUCTION),
            "no recovery path is invented for a nonexistent saved file: {}",
            out.text
        );
        // The excerpt is bounded, not the full 40,000 chars.
        assert!(
            out.text.len() < 20_000,
            "receipt is bounded: {}",
            out.text.len()
        );
    }

    #[test]
    fn unsaved_fallback_discloses_capture_truncation() {
        let out = save_or_receipt(None, &big_output(), true, false).expect("a receipt");
        assert_eq!(out.details["capture_truncated"], true);
        assert_eq!(out.details["save_failed"], true);
        assert!(out.details["saved_path"].is_null());
        assert!(
            out.text.contains("captured prefix"),
            "the fallback distinguishes capture-prefix truncation: {}",
            out.text
        );
        assert!(
            out.text.contains("TRUNCATED"),
            "the fallback flags capture truncation: {}",
            out.text
        );
        assert!(
            !out.text.contains(RECOVERY_INSTRUCTION),
            "capture truncation does not make recovery to a nonexistent file valid: {}",
            out.text
        );
    }

    #[test]
    fn unsaved_fallback_discloses_search_truncation() {
        let out = save_or_receipt(None, &big_output(), false, true).expect("a receipt");
        assert_eq!(out.details["search_truncated"], true);
        assert_eq!(out.details["capture_truncated"], false);
        assert_eq!(out.details["save_failed"], true);
        assert!(out.details["saved_path"].is_null());
        assert!(
            out.text.contains("max_results"),
            "the fallback names search max_results truncation: {}",
            out.text
        );
        assert!(
            out.text.contains("NOT the complete search result"),
            "the fallback says the search result is incomplete: {}",
            out.text
        );
        assert!(
            !out.text.contains("The capture was TRUNCATED"),
            "search truncation is not misreported as capture truncation: {}",
            out.text
        );
        assert!(
            !out.text.contains(RECOVERY_INSTRUCTION),
            "search truncation does not make recovery to a nonexistent file valid: {}",
            out.text
        );
    }

    #[test]
    fn save_writes_a_unique_file_and_returns_a_bounded_receipt() {
        let dir = scratch("saved-outputs-", "save");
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
        let dir = scratch("saved-outputs-", "trunc");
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
        let dir = scratch("saved-outputs-", "search-trunc");
        let out = save_or_receipt(Some(dir.path()), &big_output(), false, true).expect("a receipt");
        assert_eq!(out.details["search_truncated"], true);
        assert!(
            out.text.contains("TRUNCATED"),
            "the receipt flags the pre-truncated search output"
        );
        // The capture itself was NOT truncated (capture_truncated=false), so
        // the receipt must NOT say "the capture was TRUNCATED". It should say
        // the SEARCH was truncated and correctly distinguish that from the
        // capture being complete.
        assert!(
            !out.text.contains("The capture was TRUNCATED"),
            "the capture was NOT truncated — the receipt must not claim it was: {}",
            out.text
        );
        assert!(
            out.text.contains("NOT the complete search result"),
            "the receipt names the search truncation explicitly: {}",
            out.text
        );
    }

    #[test]
    fn unsaved_fallback_discloses_both_truncation_causes() {
        let out = save_or_receipt(None, &big_output(), true, true).expect("a receipt");
        assert_eq!(out.details["capture_truncated"], true);
        assert_eq!(out.details["search_truncated"], true);
        assert_eq!(out.details["save_failed"], true);
        assert!(out.details["saved_path"].is_null());
        assert!(
            out.text.contains("captured prefix"),
            "capture-prefix truncation is disclosed: {}",
            out.text
        );
        assert!(
            out.text.contains("NOT the complete search result"),
            "search max_results truncation is disclosed independently: {}",
            out.text
        );
        assert!(
            !out.text.contains(RECOVERY_INSTRUCTION),
            "neither truncation flag justifies recovery from a nonexistent path: {}",
            out.text
        );
    }

    #[test]
    fn saved_capture_truncation_keeps_the_saved_path_recovery_route() {
        let dir = scratch("saved-outputs-", "trunc-recovery");
        let out = save_or_receipt(Some(dir.path()), &big_output(), true, true).expect("a receipt");
        assert_eq!(out.details["saved"], true);
        assert!(out.details["saved_path"].is_string());
        assert!(
            out.text.contains(RECOVERY_INSTRUCTION),
            "a real saved path retains the dedicated read/grep recovery route: {}",
            out.text
        );
        assert!(
            out.text.contains("captured prefix"),
            "capture truncation takes precedence in the saved receipt: {}",
            out.text
        );
    }

    #[test]
    fn a_symlinked_output_directory_is_rejected() {
        #[cfg(unix)]
        {
            let base = scratch("saved-outputs-", "symlink");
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

    #[cfg(unix)]
    #[test]
    fn a_symlinked_output_ancestor_is_rejected_before_creating_anything() {
        let base = scratch("saved-outputs-", "symlink-ancestor");
        let real = base.path().join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let target = link.join("missing").join("session");

        assert!(write_unique(&target, b"data").is_err());
        assert!(!real.join("missing").exists());
        assert!(!target.exists());
    }

    #[test]
    fn a_symlinked_output_file_is_rejected() {
        #[cfg(unix)]
        {
            let dir = scratch("saved-outputs-", "symlink-file");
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
        let dir = scratch("saved-outputs-", "modes");
        let out =
            save_or_receipt(Some(dir.path()), &big_output(), false, false).expect("a receipt");
        let path = PathBuf::from(out.details["saved_path"].as_str().unwrap());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode & 0o077, 0, "group/other have no permissions: {mode:o}");
    }

    #[test]
    fn offload_oversized_tool_result_saves_large_text_and_keeps_images() {
        let dir = scratch("saved-outputs-", "tool-result");
        let large = String::from_utf8(big_output()).unwrap();
        let original = ToolResult {
            content: vec![
                ContentBlock::Text { text: large },
                ContentBlock::Image {
                    image: archimedes_codes_harness_core::ImageRef {
                        data: "aGVsbG8=".to_string(),
                        mime_type: "image/png".to_string(),
                    },
                },
            ],
            details: Some(json!({ "server": "blacksmith" })),
            is_error: false,
        };
        let offloaded = offload_oversized_tool_result(Some(dir.path()), original);
        assert!(!offloaded.is_error);
        assert_eq!(offloaded.content.len(), 2);
        match &offloaded.content[0] {
            ContentBlock::Text { text } => {
                assert!(text.contains("Output saved to "));
                assert!(text.contains("[middle omitted]"));
            }
            other => panic!("expected text receipt, got {other:?}"),
        }
        assert!(matches!(offloaded.content[1], ContentBlock::Image { .. }));
        let details = offloaded.details.expect("details preserved and merged");
        assert_eq!(details["server"], "blacksmith");
        assert_eq!(details["saved"], true);
    }

    #[test]
    fn offload_oversized_tool_result_leaves_small_text_untouched() {
        let dir = scratch("saved-outputs-", "small-tool-result");
        let original = ToolResult {
            content: vec![ContentBlock::Text {
                text: "short mcp reply".to_string(),
            }],
            details: None,
            is_error: false,
        };
        let result = offload_oversized_tool_result(Some(dir.path()), original);
        assert!(matches!(
            &result.content[0],
            ContentBlock::Text { text } if text == "short mcp reply"
        ));
        assert!(result.details.is_none());
    }
}
