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

/// A prewritten 40,000-character input for the large-output bash fixtures.
/// Reading the file is deterministic on both shells; generating the padding
/// with a Windows `for /L` loop can consume the fixtures' deadline before
/// enough output reaches the capture buffer. The file is written before the
/// child starts, so output generation cannot race the timeout.
fn large_output_file_command(cwd: &std::path::Path) -> String {
    let padding = cwd.join("large-output.txt");
    std::fs::write(&padding, "x".repeat(40_000)).unwrap();
    if cfg!(windows) {
        format!("type \"{}\"", padding.display())
    } else {
        format!("cat \"{}\"", padding.display())
    }
}

#[tokio::test]
async fn bash_large_output_with_cmd_redirect_diagnostic_keeps_the_diagnostic() {
    let cwd = temp_cwd("bash-saved-diag");
    let (_results, c) = ctx_saved(&cwd, "bash-diag");
    // 40,000 chars of padding AFTER cmd's sentence — above the 16,000-char
    // save threshold (4,000 tokens at the conservative char/4 estimate), so
    // the receipt replaces the full text. The diagnostic must STILL fire: it
    // is computed from the CAPTURED output (`out`), not from the receipt
    // text — a receipt's bounded excerpt may elide cmd's sentence.
    //
    // The fixture emits cmd's EXACT trigger sentence (the substring
    // `cmd_input_redirection_diagnostic` keys on) followed by enough padding
    // to cross the threshold. The expected diagnostic is the function's
    // literal return value — pinned in full, not just by prefix.
    let separator = if cfg!(windows) { "&" } else { ";" };
    let command = format!(
        "echo ERROR: Input redirection is not supported, exiting the process immediately {separator} {}",
        large_output_file_command(&cwd)
    );
    let r = execute_tool(&c, "bash", &json!({ "command": command })).await;
    assert!(!r.is_error, "a saved large output is not an error: {r:?}");
    let details = r.details.as_ref().unwrap();
    assert_eq!(
        details["saved"], true,
        "the large output must be saved before the timeout: {r:?}"
    );
    assert!(
        details["saved_bytes"].as_u64().unwrap() >= 40_000,
        "the saved file holds the full capture, above the threshold"
    );
    let text = text_of(&r);

    // Prove the ORDERING explicitly by POSITION, not just presence:
    //   diagnostic (line 1)  →  receipt  →  (no exit note on a clean run)
    let diag_pos = text
        .find("(note) `timeout /t` cannot wait here")
        .expect("the diagnostic must be present");
    let receipt_pos = text
        .find("Output saved to")
        .or_else(|| text.find("saved"))
        .expect("the receipt must be present");
    assert!(
        diag_pos < receipt_pos,
        "the diagnostic must come BEFORE the receipt: diag at {diag_pos}, receipt at {receipt_pos}: {text:?}"
    );
    // The diagnostic is the FIRST LINE of the result.
    let first_line = text.lines().next().unwrap_or_default();
    assert!(
        first_line.starts_with("(note) `timeout /t` cannot wait here")
            && first_line.contains("no console input")
            && first_line.ends_with("`ping -n 20 127.0.0.1 > NUL`."),
        "the diagnostic is the first line, complete: {text:?}"
    );
    // cmd's own sentence is preserved in the saved file (the receipt's excerpt
    // may elide it, but the saved file holds the full capture).
    let path = details["saved_path"].as_str().unwrap();
    let saved = std::fs::read_to_string(path).unwrap();
    assert!(
        saved.contains("ERROR: Input redirection is not supported"),
        "the saved file holds cmd's sentence: {saved:?}"
    );
}

#[tokio::test]
async fn bash_large_output_with_exit_note_keeps_the_note_after_the_receipt() {
    let cwd = temp_cwd("bash-saved-note");
    let (_results, c) = ctx_saved(&cwd, "bash-note");
    // 40,000 chars of output (above the 16,000-char save threshold) followed
    // by a `sleep 10` that outlasts the 5 s deadline. The deadline fires
    // while `sleep` holds the process group, so the group kill produces a
    // signal death and `bash_exit_report` emits a note naming the deadline
    // and the signal (R5). The receipt replaces the full text; the note must
    // STILL be appended AFTER the receipt.
    let wait = if cfg!(windows) {
        "ping -n 11 127.0.0.1 > NUL"
    } else {
        "sleep 10"
    };
    let separator = if cfg!(windows) { "&" } else { ";" };
    let command = format!("{} {separator} {wait}", large_output_file_command(&cwd));
    let r = execute_tool(
        &c,
        "bash",
        &json!({ "command": command, "timeout_ms": 5_000 }),
    )
    .await;
    assert!(r.is_error, "a timed-out run is an error: {r:?}");
    let details = r.details.as_ref().unwrap();
    assert_eq!(
        details["saved"], true,
        "the large output must be saved before the timeout: {r:?}"
    );
    assert!(
        details["saved_bytes"].as_u64().unwrap() >= 40_000,
        "the saved file is above the threshold on both shells"
    );
    let path = details["saved_path"].as_str().unwrap();
    assert_eq!(
        std::fs::metadata(path).unwrap().len(),
        details["saved_bytes"].as_u64().unwrap(),
        "the saved file holds exactly the captured bytes"
    );
    let text = text_of(&r);

    // Prove the ORDERING explicitly by POSITION:
    //   receipt  →  exit note
    let receipt_pos = text
        .find("Output saved to")
        .or_else(|| text.find("saved"))
        .unwrap_or_else(|| panic!("receipt must be present: {text:?}"));
    let note_pos = text
        .find("timed out")
        .or_else(|| text.find("signal"))
        .unwrap_or_else(|| panic!("the exit note must be present: {text:?}"));
    assert!(
        note_pos > receipt_pos,
        "the exit note must come AFTER the receipt: receipt at {receipt_pos}, note at {note_pos}: {text:?}"
    );
    // The note names the deadline (the actual cause of the kill).
    assert!(
        text.contains("timed out"),
        "the note names the deadline: {text:?}"
    );
}

/// Prove the FULL three-part ordering in one run: diagnostic → receipt →
/// exit note. The fixture carries cmd's trigger sentence (so the diagnostic
/// fires), enough padding to cross the save threshold (so the receipt
/// replaces the full text), and a trailing `sleep` that outlasts the deadline
/// (so the exit note is appended last). Every position is checked explicitly.
#[tokio::test]
async fn bash_large_output_orders_diagnostic_then_receipt_then_exit_note() {
    let cwd = temp_cwd("bash-saved-full-order");
    let (_results, c) = ctx_saved(&cwd, "bash-full-order");
    let separator = if cfg!(windows) { "&" } else { ";" };
    let diagnostic = if cfg!(windows) {
        "echo ERROR: Input redirection is not supported, exiting the process immediately"
    } else {
        "printf 'ERROR: Input redirection is not supported, exiting the process immediately\\n'"
    };
    let wait = if cfg!(windows) {
        "ping -n 11 127.0.0.1 > NUL"
    } else {
        "sleep 10"
    };
    let command = format!(
        "{diagnostic} {separator} {} {separator} {wait}",
        large_output_file_command(&cwd)
    );
    let r = execute_tool(
        &c,
        "bash",
        &json!({ "command": command, "timeout_ms": 5_000 }),
    )
    .await;
    assert!(r.is_error, "a timed-out run is an error: {r:?}");
    let details = r.details.as_ref().unwrap();
    assert_eq!(
        details["saved"], true,
        "the large output must be saved before the timeout: {r:?}"
    );
    let text = text_of(&r);

    let diag_pos = text
        .find("(note) `timeout /t` cannot wait here")
        .expect("the diagnostic must be present");
    let receipt_pos = text
        .find("Output saved to")
        .or_else(|| text.find("saved"))
        .expect("the receipt must be present");
    let note_pos = text
        .find("timed out")
        .or_else(|| text.find("signal"))
        .expect("the exit note must be present");

    assert!(
        diag_pos < receipt_pos,
        "diagnostic must come BEFORE the receipt: diag at {diag_pos}, receipt at {receipt_pos}: {text:?}"
    );
    assert!(
        receipt_pos < note_pos,
        "receipt must come BEFORE the exit note: receipt at {receipt_pos}, note at {note_pos}: {text:?}"
    );
    // The diagnostic is the FIRST LINE.
    let first_line = text.lines().next().unwrap_or_default();
    assert!(
        first_line.starts_with("(note) `timeout /t` cannot wait here"),
        "the diagnostic is the first line: {text:?}"
    );
}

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
    // Keep max_results unchanged: the fixture must exceed the save threshold
    // through the length of each result, not by raising the search limit.
    // 200 long names produce more than 16,000 characters under either the fd
    // path or the walkdir fallback.
    for i in 0..200 {
        let name = format!("file-{i:04}-{}.txt", "x".repeat(100),);
        std::fs::write(cwd.join(&name), "x").unwrap();
    }
    let results = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
        "tool-results-",
        "find",
    );
    let c = ctx_with_tool_results(&cwd, results.path());
    let r = execute_tool(
        &c,
        "find",
        &json!({ "pattern": "*.txt", "max_results": 200 }),
    )
    .await;
    assert!(!r.is_error, "find with saved output: {r:?}");
    let details = r.details.as_ref().unwrap();
    // The existing search metadata is preserved.
    assert!(details["matches"].as_u64().unwrap() >= 1);
    assert!(details.get("truncated").is_some());
    // The large output MUST be saved — the fixture guarantees the threshold
    // is exceeded, so `saved` is unconditionally true.
    assert_eq!(
        details["saved"], true,
        "the large find output must be saved: {details:?}"
    );
    assert!(
        !details
            .get("save_failed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        "the save must not have failed: {details:?}"
    );
    let path = details["saved_path"].as_str().unwrap();
    assert!(
        std::fs::metadata(path).unwrap().len() > 16_000,
        "the saved file is large enough to have tripped the threshold"
    );
    let text = text_of(&r);
    assert!(
        text.len() < 20_000,
        "the receipt is bounded: {}",
        text.len()
    );
    assert!(
        text.contains("Output saved to") || text.contains("saved"),
        "the receipt names the save: {text:?}"
    );
    assert!(
        text.contains("read") && text.contains("grep"),
        "the receipt directs recovery to the dedicated tools: {text:?}"
    );
}

#[tokio::test]
async fn find_walkdir_fallback_large_output_is_saved() {
    // Exercise both search implementations with the same bounded result
    // count and long result lines. Keeping max_results at 200 preserves the
    // existing search semantics; the fixture's filename length supplies the
    // output size needed to cross the save threshold.
    let cwd = temp_cwd("find-saved-fallback");
    for i in 0..200 {
        let name = format!("fallback-{i:04}-{}.txt", "x".repeat(100),);
        std::fs::write(cwd.join(&name), "x").unwrap();
    }
    let results = archimedes_codes_harness_core::test_support::ScratchDir::in_env_temp(
        "tool-results-",
        "find-fallback",
    );
    let c = ctx_with_tool_results(&cwd, results.path());
    let r = execute_tool(
        &c,
        "find",
        &json!({ "pattern": "fallback-*.txt", "max_results": 200 }),
    )
    .await;
    assert!(!r.is_error, "find fallback with saved output: {r:?}",);
    let details = r.details.as_ref().unwrap();
    assert_eq!(
        details["saved"], true,
        "the walkdir fallback must also save large output: {details:?}"
    );
    let text = text_of(&r);
    assert!(
        text.len() < 20_000,
        "the receipt is bounded: {}",
        text.len()
    );
}

#[tokio::test]
async fn grep_large_output_is_saved_and_marks_a_truncated_search() {
    if !rg_available() {
        return;
    }
    let cwd = temp_cwd("grep-saved");
    // Each file has many matching lines with LONG content. `-m` is PER-FILE,
    // so with max_results=200 and 3 files each having 2000 matching lines,
    // rg returns up to 600 lines total, but the OUTPUT is bounded to 200
    // lines. Each bounded line is ~200 chars (long padding), so 200 lines →
    // ~40,000 chars — well above the 16,000-char save threshold.
    for name in ["a.txt", "b.txt", "c.txt"] {
        let mut content = String::new();
        for i in 0..2000 {
            content.push_str(&format!(
                "needle line {i:04} with a very long padding to exceed the save threshold {}\n",
                "x".repeat(100)
            ));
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
        &json!({ "pattern": "needle", "max_results": 200 }),
    )
    .await;
    assert!(!r.is_error, "grep with saved output: {r:?}");
    let details = r.details.as_ref().unwrap();
    // The existing search metadata is preserved: matches counts ALL matches
    // (rg -m is per-file, so the total can exceed max_results), truncated
    // marks the output was bounded by max_results.
    assert!(details["matches"].as_u64().unwrap() >= 200);
    assert_eq!(details["truncated"], true);
    // The large output MUST be saved — the fixture guarantees the bounded
    // output exceeds the threshold, so `saved` is unconditionally true.
    assert_eq!(
        details["saved"], true,
        "the large grep output must be saved: {details:?}"
    );
    assert!(
        !details
            .get("save_failed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        "the save must not have failed: {details:?}"
    );
    // A capped search is NEVER described as a complete SEARCH: search_truncated
    // must be set (or capture_truncated, if the capture itself was truncated).
    assert!(
        details["search_truncated"] == true || details["capture_truncated"] == true,
        "a pre-truncated search output is marked, never claimed complete: {details:?}"
    );
    let text = text_of(&r);
    assert!(
        text.len() < 20_000,
        "the receipt is bounded: {}",
        text.len()
    );
    assert!(
        text.contains("TRUNCATED") || text.contains("truncated"),
        "the receipt flags the truncated search: {text:?}"
    );
    // The receipt must NOT claim the search is complete. It MAY say the
    // captured output is complete (the capture itself was not truncated) —
    // what matters is that it names the search truncation.
    assert!(
        !text.contains("complete search result") || text.contains("NOT the complete search result"),
        "never claims the search is complete when it was truncated: {text:?}"
    );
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
    // The parent must be a ScratchDir-OWNED directory, not `cwd.parent()`:
    // `temp_cwd` mints directly under the env temp root, so `cwd.parent()` IS
    // that root (`/tmp` on Linux) and joining `tool-results` onto it would
    // mint an UNGUARDED `/tmp/tool-results/` — the exact leak the temp-dir
    // census guards against (#96). A ScratchDir here owns the whole
    // `tool-results/` tree and removes it on drop.
    //
    // The prefix is `exec-` (the existing `temp_cwd` prefix used throughout
    // `exec/tests/support.rs`), so the directory is attributed to the
    // `exec/tests/` minter in the census attribution table — NOT a new
    // `t4-sibling-` prefix, which would report UNATTRIBUTED.
    let parent = temp_cwd("t4-sibling-parent");
    let mine = parent.path().join("tool-results").join("session-a");
    let sibling = parent.path().join("tool-results").join("session-b");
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
        &json!({ "path": parent.path().join("tool-results").display().to_string() }),
    )
    .await;
    assert!(r.is_error, "the parent tool-results dir is not readable");
}

/// A symlinked path escaping the session's saved-output directory is denied,
/// even when the link sits inside the boundary.
#[cfg(unix)]
#[tokio::test]
async fn symlink_escape_from_saved_outputs_is_denied() {
    use crate::policy::{AccessPolicy, FilePolicy};
    let cwd = temp_cwd("t4-symlink-cwd");
    let results = temp_cwd("t4-symlink-results");
    let outside = temp_cwd("t4-symlink-outside");
    std::fs::write(outside.join("secret.txt"), "SECRET").unwrap();
    std::os::unix::fs::symlink(outside.path(), results.join("escape")).unwrap();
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
