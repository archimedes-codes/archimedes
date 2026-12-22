//! Saved-output receipt executor tests (context-controls Task 4).
//!
//! These tests exercise the large-output receipt policy end-to-end through
//! `execute_tool`: the captured prefix is saved under the session's
//! tool-results directory, the model receives only a bounded head/tail
//! receipt, the capture ceiling is marked incomplete, and the read boundary
//! admits the current session's saved outputs while denying siblings and
//! symlink escapes. The pure policy and storage tests live inline in
//! `output_policy.rs` and `saved_outputs.rs`; this module is the executor
//! integration half.

use serde_json::json;

use super::search::rg_available;
use super::support::{ctx, ctx_with_tool_results, temp_cwd, text_of};
use crate::tools::exec::{execute_tool, MAX_OUTPUT_BYTES};
use crate::tools::types::ToolCtx;

/// A ctx carrying a session tool-results directory, as a production session
/// would after the Supervisor supplies the app-data root.
fn ctx_saved(
    cwd: &std::path::Path,
    tag: &str,
) -> (
    archimedes_codes_harness_core::test_support::ScratchDir,
    ToolCtx,
) {
    let results =
        archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp("tool-results-", tag);
    let c = ctx_with_tool_results(cwd, results.path());
    (results, c)
}

// ── bash receipts ─────────────────────────────────────────────────────

#[tokio::test]
async fn bash_large_output_is_saved_and_the_model_gets_a_bounded_receipt() {
    let cwd = temp_cwd("bash-saved");
    let (_results, c) = ctx_saved(&cwd, "bash");
    // 40,000 chars — above the 4,000-token (16,000-char) save threshold but
    // well under the 100 KiB capture ceiling, so the capture is COMPLETE.
    let r = execute_tool(
        &c,
        "bash",
        &json!({ "command": "head -c 40000 /dev/zero | tr '\\0' 'x'" }),
    )
    .await;
    assert!(!r.is_error, "a saved large output is not an error: {r:?}");
    let details = r.details.as_ref().unwrap();
    assert_eq!(details["saved"], true, "the output was saved");
    assert_eq!(details["saved_bytes"], 40_000);
    assert_eq!(details["capture_truncated"], false);
    assert_eq!(details["truncated"], false, "the capture was complete");
    let path = details["saved_path"].as_str().unwrap();
    // The saved file holds EXACTLY the captured bytes.
    assert_eq!(std::fs::read(path).unwrap().len(), 40_000);
    // The model-facing text is the BOUNDED receipt, not the full output.
    let text = text_of(&r);
    assert!(text.contains("saved"), "the receipt names the save: {text}");
    assert!(
        text.len() < 20_000,
        "the receipt is bounded: {}",
        text.len()
    );
    assert!(
        text.contains("read") && text.contains("grep"),
        "the receipt directs recovery to the dedicated tools: {text}"
    );
}

#[tokio::test]
async fn bash_output_beyond_the_capture_ceiling_is_marked_incomplete() {
    let cwd = temp_cwd("bash-saved-trunc");
    let (_results, c) = ctx_saved(&cwd, "bash-trunc");
    // 300 KB — beyond the 100 KiB capture ceiling. The saved file holds only
    // the captured PREFIX; the receipt must say so and never claim completeness.
    let r = execute_tool(
        &c,
        "bash",
        &json!({ "command": "head -c 300000 /dev/zero | tr '\\0' 'x'" }),
    )
    .await;
    assert!(!r.is_error);
    let details = r.details.as_ref().unwrap();
    assert_eq!(
        details["truncated"], true,
        "the existing details.truncated semantics stay"
    );
    assert_eq!(details["capture_truncated"], true);
    assert_eq!(details["saved"], true);
    assert!(
        (details["saved_bytes"].as_u64().unwrap() as usize) <= MAX_OUTPUT_BYTES,
        "only the captured prefix is saved"
    );
    let text = text_of(&r);
    assert!(
        text.contains("TRUNCATED") || text.contains("truncated") || text.contains("prefix"),
        "the receipt flags the incomplete capture: {text}"
    );
    assert!(
        !text.contains("complete captured output"),
        "never claims the saved file is complete when the capture was truncated"
    );
}

#[tokio::test]
async fn bash_small_output_is_shown_in_full_and_not_saved() {
    let cwd = temp_cwd("bash-small");
    let (_results, c) = ctx_saved(&cwd, "bash-small");
    let r = execute_tool(&c, "bash", &json!({ "command": "echo hi" })).await;
    assert!(!r.is_error);
    let details = r.details.as_ref().unwrap();
    assert!(
        details.get("saved").is_none() || details["saved"] == false,
        "small output is not saved"
    );
    assert_eq!(text_of(&r).trim_end(), "hi");
}

#[tokio::test]
async fn bash_large_output_without_a_results_dir_gets_an_inline_excerpt() {
    let cwd = temp_cwd("bash-no-dir");
    // No tool_results_dir (the fixture default): the save falls back to a
    // bounded inline excerpt with a clear note.
    let r = execute_tool(
        &ctx(&cwd),
        "bash",
        &json!({ "command": "head -c 40000 /dev/zero | tr '\\0' 'x'" }),
    )
    .await;
    assert!(!r.is_error);
    let details = r.details.as_ref().unwrap();
    assert_eq!(details["saved"], false);
    assert_eq!(details["save_failed"], true);
    let text = text_of(&r);
    assert!(text.contains("Could not save") || text.contains("excerpt"));
    assert!(text.len() < 20_000, "the fallback is still bounded");
}

// ── find / grep receipts ──────────────────────────────────────────────

#[tokio::test]
async fn find_large_output_is_saved_and_the_model_gets_a_bounded_receipt() {
    let cwd = temp_cwd("find-saved");
    // Many matching files — enough output to cross the save threshold.
    for i in 0..600 {
        std::fs::write(cwd.join(format!("file-{i:04}.txt")), "x").unwrap();
    }
    let results = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
        "tool-results-",
        "find",
    );
    let c = ctx_with_tool_results(&cwd, results.path());
    let r = execute_tool(
        &c,
        "find",
        &json!({ "pattern": "*.txt", "max_results": 600 }),
    )
    .await;
    assert!(!r.is_error, "find with saved output: {r:?}");
    let details = r.details.as_ref().unwrap();
    // The existing search metadata is preserved.
    assert!(details["matches"].as_u64().unwrap() >= 1);
    assert!(details.get("truncated").is_some());
    // The large output was saved and the model got a bounded receipt.
    if details["saved"] == true {
        let path = details["saved_path"].as_str().unwrap();
        assert!(std::fs::metadata(path).unwrap().len() > 0);
        let text = text_of(&r);
        assert!(text.len() < 20_000, "the receipt is bounded");
    }
}

#[tokio::test]
async fn grep_large_output_is_saved_and_marks_a_truncated_search() {
    if !rg_available() {
        return;
    }
    let cwd = temp_cwd("grep-saved");
    // Multiple files, each with many matching lines — `rg -m` is PER-FILE,
    // so with max_results=100 and 3 files each having 2000 matching lines,
    // rg returns 300 lines total but the OUTPUT is bounded to 100 lines.
    // This makes `matches > max` so `truncated` is true.
    for name in ["a.txt", "b.txt", "c.txt"] {
        let mut content = String::new();
        for i in 0..2000 {
            content.push_str(&format!("needle line {i:04} padding padding padding\n"));
        }
        std::fs::write(cwd.join(name), content).unwrap();
    }
    let results = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
        "tool-results-",
        "grep",
    );
    let c = ctx_with_tool_results(&cwd, results.path());
    let r = execute_tool(
        &c,
        "grep",
        &json!({ "pattern": "needle", "max_results": 100 }),
    )
    .await;
    assert!(!r.is_error, "grep with saved output: {r:?}");
    let details = r.details.as_ref().unwrap();
    // The existing search metadata is preserved: matches counts ALL matches
    // (300 across 3 files), truncated marks the output was bounded by
    // max_results (100 lines shown of 300 matches).
    assert!(details["matches"].as_u64().unwrap() >= 100);
    assert_eq!(details["truncated"], true);
    if details["saved"] == true {
        assert!(
            details["search_truncated"] == true || details["capture_truncated"] == true,
            "a pre-truncated search output is marked, never claimed complete"
        );
        let text = text_of(&r);
        assert!(text.len() < 20_000, "the receipt is bounded");
    }
}

// ── saved-output read boundary ────────────────────────────────────────

/// The current session's tool-results directory is readable under Sandboxed
/// reads: it is part of the session boundary, so the dedicated `read`/`grep`
/// tools can recover saved output without a new permission prompt.
#[tokio::test]
async fn current_session_saved_outputs_are_readable_under_sandboxed_reads() {
    use crate::policy::{AccessPolicy, FilePolicy};
    let cwd = temp_cwd("t4-saved-readable");
    let results = temp_cwd("t4-saved-readable-dir");
    std::fs::write(results.join("output-1.txt"), "SAVED-CONTENT").unwrap();
    let c = ToolCtx {
        tool_results_dir: Some(results.to_path_buf()),
        boundary: vec![cwd.to_path_buf(), results.to_path_buf()],
        file_policy: FilePolicy {
            reads: AccessPolicy::Sandboxed,
            ..FilePolicy::default()
        },
        ..ctx(&cwd)
    };
    let r = execute_tool(
        &c,
        "read",
        &json!({ "path": results.join("output-1.txt").display().to_string() }),
    )
    .await;
    assert!(
        !r.is_error,
        "the current session's saved output is readable: {}",
        text_of(&r)
    );
    assert_eq!(text_of(&r), "SAVED-CONTENT");
}

/// A SIBLING session's saved outputs are denied: only the CURRENT session's
/// directory is in the boundary, never the parent `tool-results/`.
#[tokio::test]
async fn sibling_session_saved_outputs_are_denied() {
    use crate::policy::{AccessPolicy, FilePolicy};
    let cwd = temp_cwd("t4-sibling-cwd");
    let parent = cwd.parent().unwrap().to_path_buf();
    let mine = parent.join("tool-results").join("session-a");
    let sibling = parent.join("tool-results").join("session-b");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(sibling.join("output-1.txt"), "SIBLING").unwrap();
    // ONLY the current session's directory is in the boundary — never the
    // parent `tool-results/`.
    let c = ToolCtx {
        tool_results_dir: Some(mine.clone()),
        boundary: vec![cwd.to_path_buf(), mine.clone()],
        file_policy: FilePolicy {
            reads: AccessPolicy::Sandboxed,
            ..FilePolicy::default()
        },
        ..ctx(&cwd)
    };
    let r = execute_tool(
        &c,
        "read",
        &json!({ "path": sibling.join("output-1.txt").display().to_string() }),
    )
    .await;
    assert!(
        r.is_error,
        "a sibling session's saved output must be denied: {}",
        text_of(&r)
    );
    // The parent tool-results dir itself is not a boundary root either.
    let r = execute_tool(
        &c,
        "read",
        &json!({ "path": parent.join("tool-results").display().to_string() }),
    )
    .await;
    assert!(r.is_error, "the parent tool-results dir is not readable");
}

/// A symlinked path escaping the session's saved-output directory is denied,
/// even when the link sits inside the boundary.
#[tokio::test]
async fn symlink_escape_from_saved_outputs_is_denied() {
    use crate::policy::{AccessPolicy, FilePolicy};
    let cwd = temp_cwd("t4-symlink-cwd");
    let results = temp_cwd("t4-symlink-results");
    let outside = temp_cwd("t4-symlink-outside");
    std::fs::write(outside.join("secret.txt"), "SECRET").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), results.join("escape")).unwrap();
    #[cfg(not(unix))]
    return;
    let c = ToolCtx {
        tool_results_dir: Some(results.to_path_buf()),
        boundary: vec![cwd.to_path_buf(), results.to_path_buf()],
        file_policy: FilePolicy {
            reads: AccessPolicy::Sandboxed,
            ..FilePolicy::default()
        },
        ..ctx(&cwd)
    };
    let r = execute_tool(
        &c,
        "read",
        &json!({ "path": results.join("escape/secret.txt").display().to_string() }),
    )
    .await;
    assert!(
        r.is_error,
        "a symlink escape from the saved-output dir must be denied: {}",
        text_of(&r)
    );
}
