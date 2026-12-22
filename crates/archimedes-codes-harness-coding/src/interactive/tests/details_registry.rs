//! (Finding 5) The `details` wire vocabulary — PRODUCER side.
//!
//! `details` is a VALUE vocabulary inside one frame (not an event *name*),
//! which `src/lib/ipc/events.ts` (:21-31) explicitly endorses pinning by
//! tests on each side. This is the Rust half; the TS half is task07b's
//! `src/lib/toolDetailsRegistry.test.ts`. BOTH halves agree on ONE list —
//! the frozen producer literal below, copied VERBATIM from task07b's plan
//! section "The frozen producer list" (re-derived from the tree ONCE at
//! HEAD 29b16df, vet round 2; re-verified against this tree at HEAD 1483d94
//! by the harness-loop grounding, indexed-assignment emission included).
//! DO NOT re-derive it: a new emitter is a live wire change to report, never
//! a silent edit of this constant.
//!
//! This module was extracted from `interactive/mod.rs`'s inline `mod tests`
//! to keep that baselined file within its file-size ratchet while integrating
//! the context-controls Task 3 bounded-read details contract (the five
//! continuation-metadata keys `offset`, `lines_read`, `total_lines`,
//! `next_offset`, `was_truncated`) and the context-controls Task 4
//! saved-output receipt contract (the keys `saved`, `saved_path`,
//! `saved_bytes`, `capture_truncated`, `search_truncated`, `save_failed`).
//! Behavior is unchanged: the same frozen list, the same fixtures, the same
//! three guards.

use serde_json::{json, Value};

use archimedes_codes_harness_core::core_types::{ContentBlock, ToolResult};

use super::tool_result_response_value;

// THE details wire vocabulary — producer side. 45 keys. FROZEN in
// task07b's plan §"The frozen producer list" (re-derived from the tree
// ONCE at HEAD 29b16df, vet round 2); re-verified against this tree at
// HEAD 1483d94 by the harness-loop grounding (indexed-assignment
// emission included: web/tools.rs:314,317 add `renderer`/`rendererNote`
// post-build). Copy VERBATIM — drift between this Rust copy and the TS
// registry's PRODUCER_KEYS is the guard's own first test subject.
//
// The context-controls Task 3 bounded read grew this list from 34 to 39:
// `offset`, `lines_read`, `total_lines`, `next_offset`, and `was_truncated`,
// the continuation metadata `tools/exec/read_windows.rs`'s `window_details`
// adds to the `read` tool's text-details envelope. `lines` keeps its
// existing meaning (the returned line count) and the binary-image arm keeps
// its `{path, lines}` shape. Landed in the same commit as the producer,
// per the frozen-list rule: a new emitter is a wire change to report.
//
// The context-controls Task 4 saved-output receipt grew it from 39 to 45:
// `saved`, `saved_path`, `saved_bytes`, `capture_truncated`,
// `search_truncated`, and `save_failed` — the receipt metadata
// `tools/exec/saved_outputs.rs`'s `save_or_receipt` merges into the bash /
// find / grep details envelopes. `truncated` keeps its existing meaning
// (capture/search truncation) and is NOT overloaded. Landed in the same
// commit as the producer, per the frozen-list rule.
pub(crate) const PRODUCER_KEYS: [&str; 45] = [
    "bytes",
    "cancelled",
    "capture_truncated",
    "command",
    "customInput",
    "description",
    "diff",
    "dir",
    "entries",
    "error",
    "exitCode",
    "extractor",
    "lines",
    "lines_read",
    "matches",
    "next_offset",
    "occurrences",
    "offset",
    "operation",
    "path",
    "provider",
    "reason",
    "renderer",
    "rendererNote",
    "responseId",
    "resultCount",
    "results",
    "save_failed",
    "saved",
    "saved_bytes",
    "saved_path",
    "scope",
    "search_truncated",
    "skill",
    "skills",
    "status",
    "stderr",
    "stdout",
    "title",
    "todos",
    "total_lines",
    "truncated",
    "url",
    "was_truncated",
    "wordCount",
];

/// One producer `details` shape: `(shape name, the details object,
/// whether the producing `ToolResult` is a failure)`.
///
/// One fixture per shape GROUP from the frozen register — the shapes the
/// 39 production emission sites emit (`details: Some(json!({...}))` and
/// the `ok_text(.., Some(json!(..)))` second arg, across `web/tools.rs`,
/// `interactive/mod.rs`, `harness/ask.rs`, `tools/exec/bash.rs`,
/// `tools/exec/fs_tools.rs`, `tools/exec/search.rs`, `tools/exec/skills.rs`).
/// Each fixture is the WIRE shape, not an invented one: the sudo arms carry
/// `exitCode: null` on the never-ran paths (ADR 0080's amendment — never a
/// fabricated `-1`), and `renderer`/`rendererNote` are the OPTIONAL keys
/// `web/tools.rs` adds by indexed assignment only when a renderer was used.
pub(crate) fn producer_details_fixtures() -> Vec<(&'static str, Value, bool)> {
    vec![
        // The single-key failure shape (`web/tools.rs`'s seven error arms).
        ("error", json!({ "error": "boom" }), true),
        // The todo shapes (`interactive/mod.rs`'s todo_apply arms).
        (
            "todo read",
            json!({ "operation": "read", "todos": [] }),
            false,
        ),
        (
            "todo write failure",
            json!({
                "operation": "write",
                "todos": [{ "content": "a", "status": "pending" }],
                "error": "todoList required",
            }),
            true,
        ),
        // The skills shapes (`tools/exec/skills.rs`).
        ("skill list", json!({ "skills": 2 }), false),
        (
            "skill dir",
            json!({ "skill": "tester", "scope": "user", "dir": "/tmp/s" }),
            false,
        ),
        (
            "skill file",
            json!({ "skill": "tester", "path": "SKILL.md" }),
            false,
        ),
        // The file shapes (`tools/exec/fs_tools.rs`).
        //
        // The read TEXT arm carries the full Task 3 bounded-read window
        // details: `path` and `lines` (the returned line count, unchanged
        // in meaning) plus the five continuation-metadata keys. The
        // binary-image arm keeps its own `{path, lines}` shape — it is
        // NOT a text window and has no continuation metadata.
        (
            "read text window",
            json!({
                "path": "/tmp/a.rs",
                "lines": 12,
                "offset": 1,
                "lines_read": 12,
                "total_lines": 100,
                "next_offset": 13,
                "was_truncated": true,
            }),
            false,
        ),
        (
            "read image",
            json!({ "path": "/tmp/a.png", "lines": 0 }),
            false,
        ),
        (
            "write",
            json!({ "path": "/tmp/a.rs", "bytes": 2048 }),
            false,
        ),
        (
            "edit",
            json!({
                "path": "/tmp/a.rs",
                "occurrences": 1,
                "diff": "--- a\n+++ b\n",
            }),
            false,
        ),
        ("ls", json!({ "entries": 3 }), false),
        // The search shapes (`tools/exec/search.rs`).
        (
            "find / grep",
            json!({ "matches": 40, "truncated": true }),
            false,
        ),
        // The bash shape (`tools/exec/bash.rs`).
        (
            "bash",
            json!({ "exitCode": 0, "truncated": false, "cancelled": false }),
            false,
        ),
        // The bash saved-output receipt shape (`tools/exec/saved_outputs.rs`
        // merged into the bash details by `exec_bash`): the receipt keys
        // `saved`, `saved_path`, `saved_bytes`, `capture_truncated` join the
        // existing `{exitCode, truncated, cancelled}` envelope. `save_failed`
        // appears instead of `saved_path` when the save could not complete.
        (
            "bash saved-output receipt (saved)",
            json!({
                "exitCode": 0,
                "truncated": false,
                "cancelled": false,
                "saved": true,
                "saved_path": "/tmp/tool-results/s1/output-123-0.txt",
                "saved_bytes": 40000,
                "capture_truncated": false,
            }),
            false,
        ),
        (
            "bash saved-output receipt (save failed)",
            json!({
                "exitCode": 0,
                "truncated": true,
                "cancelled": false,
                "saved": false,
                "saved_path": Value::Null,
                "saved_bytes": 102400,
                "capture_truncated": true,
                "save_failed": true,
            }),
            false,
        ),
        // The find / grep saved-output receipt shape: the receipt keys join
        // the existing `{matches, truncated}` envelope, and `search_truncated`
        // marks output already bounded by `max_results` / `-m`.
        (
            "find / grep saved-output receipt",
            json!({
                "matches": 600,
                "truncated": true,
                "saved": true,
                "saved_path": "/tmp/tool-results/s1/output-123-1.txt",
                "saved_bytes": 12000,
                "capture_truncated": false,
                "search_truncated": true,
            }),
            false,
        ),
        // The sudo shapes (`interactive/mod.rs`'s eight sudo_exec arms):
        // the ran arm (no `error`) and the failed arm.
        (
            "sudo ran",
            json!({
                "command": "apt update",
                "reason": "install deps",
                "exitCode": 0,
                "stdout": "ok",
                "stderr": "",
            }),
            false,
        ),
        (
            "sudo rejected (never ran: exitCode is null, not -1)",
            json!({
                "command": "  ",
                "reason": "r",
                "exitCode": Value::Null,
                "stdout": "",
                "stderr": "",
                "error": "empty command",
            }),
            true,
        ),
        // The web shapes (`web/tools.rs`).
        (
            "web_search",
            json!({
                "responseId": "r1",
                "provider": "duckduckgo",
                "resultCount": 1,
                "results": [{ "title": "t", "url": "u" }],
            }),
            false,
        ),
        (
            "fetch_content (renderer keys present — the indexed-assignment pair)",
            json!({
                "responseId": "r2",
                "url": "https://example.com",
                "title": "Example",
                "wordCount": 100,
                "status": 200,
                "extractor": "readable",
                "truncated": false,
                "renderer": "webview",
                "rendererNote": "note",
            }),
            false,
        ),
        (
            "get_search_content matches",
            json!({ "responseId": "r3", "matches": [] }),
            false,
        ),
        (
            "get_search_content cached",
            json!({ "responseId": "r4" }),
            false,
        ),
        // The ask shape (`harness/ask.rs`) — the two keys the old 32-key
        // list missed, AND the `results` spanning key.
        (
            "ask",
            json!({
                "results": [{ "question": "q", "selectedOptions": [] }],
                "customInput": Value::Null,
                "description": Value::Null,
            }),
            false,
        ),
    ]
}

/// (Finding 5 (b)) Every producer `details` shape round-trips through
/// [`tool_result_response_value`] UNCHANGED — byte-identical `Value`
/// equality — and the envelope's two documented `isError` behaviours hold
/// (a success omits it, a failure carries it). This is the gap the
/// pre-existing todo/sudo/ask round-trip pins never covered: the WEB and
/// exec shapes had no interactive-module round-trip at all.
#[test]
fn details_producer_shapes_round_trip_through_tool_result_response_value() {
    let fixtures = producer_details_fixtures();
    assert!(
        !fixtures.is_empty(),
        "the fixture collection is non-empty (the vacuity guard — a collapsed \
         list must fail, not pass silently)"
    );

    for (name, details, is_error) in &fixtures {
        let result = ToolResult {
            content: vec![ContentBlock::Text {
                text: format!("the `{name}` shape"),
            }],
            details: Some(details.clone()),
            is_error: *is_error,
        };
        let envelope = tool_result_response_value(&result);

        // The `details` value survives VERBATIM (no key renamed, dropped,
        // added, or re-cased on the way through the envelope).
        assert_eq!(
            &envelope["details"], details,
            "the `{name}` details shape round-trips byte-identically through \
             tool_result_response_value"
        );

        // The envelope's documented `isError` behaviour.
        if *is_error {
            assert_eq!(
                envelope["isError"],
                Value::Bool(true),
                "a failure carries `isError` (`{name}`)"
            );
        } else {
            assert!(
                envelope.get("isError").is_none(),
                "a success OMITS `isError` entirely (`{name}`) — not a false, \
                 not a null"
            );
        }

        // The `content` key is always there (the envelope's own shape pin).
        assert!(
            envelope["content"].is_array(),
            "the envelope carries the `content` array (`{name}`)"
        );
    }
}

/// (Finding 5 (c)) The fixture union's key set EQUALS the frozen producer
/// list — set-equality BOTH ways, so a producer key with no reader-side
/// fixture and a fixture key that is not on the frozen list both fail the
/// same test. Plus the repo-census vacuity guards.
#[test]
fn details_producer_key_union_equals_the_frozen_list() {
    use std::collections::BTreeSet;

    // Vacuity guard 1: the frozen list itself is non-empty and is the
    // declared width (a collapsed/edited-down array reddens here, not
    // silently).
    assert!(
        !PRODUCER_KEYS.is_empty(),
        "PRODUCER_KEYS is non-empty (the census vacuity guard)"
    );
    assert_eq!(
        PRODUCER_KEYS.len(),
        45,
        "the frozen producer list is the declared 45 keys — a member added or \
         removed here is a WIRE change to report, not a list edit"
    );
    let frozen: BTreeSet<&str> = PRODUCER_KEYS.into_iter().collect();
    assert_eq!(
        frozen.len(),
        PRODUCER_KEYS.len(),
        "the frozen list carries no duplicate key"
    );

    let fixtures = producer_details_fixtures();
    assert!(!fixtures.is_empty(), "the fixture groups are non-empty");

    // The union of every fixture's keys.
    let mut union: BTreeSet<&str> = BTreeSet::new();
    for (name, details, _) in &fixtures {
        let obj = details
            .as_object()
            .unwrap_or_else(|| panic!("the `{name}` fixture is a details OBJECT"));
        assert!(
            !obj.is_empty(),
            "the `{name}` fixture carries at least one key"
        );
        for key in obj.keys() {
            union.insert(key.as_str());
        }
    }

    // Set-equality BOTH ways (the finding's (c): a key on one side and not
    // the other is drift between the two halves' copies of the agreement).
    let missing_from_fixtures: Vec<&&str> = frozen.iter().filter(|k| !union.contains(*k)).collect();
    let not_on_the_frozen_list: Vec<&&str> =
        union.iter().filter(|k| !frozen.contains(*k)).collect();
    assert!(
        missing_from_fixtures.is_empty(),
        "every frozen PRODUCER_KEYS key appears in >= 1 fixture group — these \
         do not: {missing_from_fixtures:?} (the cross-coverage guard against \
         silent list <-> fixture drift)"
    );
    assert!(
        not_on_the_frozen_list.is_empty(),
        "no fixture emits a key that is NOT on the frozen producer list — \
         these are unregistered: {not_on_the_frozen_list:?} (a new emitter is a \
         live wire change to REPORT, never a silent edit of PRODUCER_KEYS)"
    );
    assert_eq!(
        union.len(),
        45,
        "the fixture union is exactly the 45-key producer vocabulary, got {}",
        union.len()
    );
}
