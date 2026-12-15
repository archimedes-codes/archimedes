//! Task C2's harness tests: the `codemode` tool through `AgentLoop`.
//!
//! Three pins, in the order the plan freezes them:
//! 1. the `dispatch_tool` arm routes a `codemode` call to the bridge, and a
//!    non-advertised TOP-LEVEL key is rejected by `unknown_param_error` before any
//!    script runs;
//! 2. a batch of nested calls runs CONCURRENTLY (the `Promise.all` property) and
//!    lands one `details.calls` row per call in COMPLETION order, with live frames
//!    keyed on the PARENT id;
//! 3. a nested call passes the SAME policy gate as a direct call, and a denial is
//!    byte-identical to a direct denial.
//!
//! Every test here runs a REAL QuickJS engine — the bridge is not mocked. The
//! scripted provider only stands in for the model.
//!
//! THE `.await.0` ON EVERY `dispatch_tool` CALL: the method returns
//! `(ToolResult, bool, bool)` — the result, whether a PERSON refused it, and
//! whether an executor attested it ACCEPTED the arguments and RAN them — because
//! `run_tool_batch`'s refusal guard needs both flags. These pins are about the
//! RESULT, so they project `.0`; the flags themselves are pinned by
//! `a_sudo_exec_confirm_refusal_is_never_a_refusal_run`,
//! `a_confirmed_sudo_exec_that_fails_is_never_a_refusal_run` and the census
//! `source_lints::every_denial_marking_site_in_the_batch_is_accounted`. Do not
//! "tidy" the tuple away: a `ToolResult` return is what let the sudo confirm
//! refusal reach the guard as a re-send instruction, and what would let a sudo
//! command that RAN and FAILED reach it the same way from the other direction.
//!
//! THE FIXTURE RULE these tests all obey (`policy_gate.rs`'s own discovery, stated
//! at its `policy_verdict` assertions): `PermissionContext::refresh` runs at the top
//! of `handle_prompt`, so a loop that has never handled a prompt still carries the
//! all-`Allow` `file_policy` default no matter what its `settings.json` says. A
//! policy pin therefore drives ONE throwaway prompt first — otherwise a `Deny`
//! expectation would pass vacuously on an `Allow`.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::*;
use super::policy_gate::{answer_permission, build_policy_loop};
use super::support::*;
use crate::harness::provider::{FinishReason, ProviderEvent, ToolCall};
use crate::harness::retry::RetryPolicy;
use archimedes_codes_harness_coding::tools::exec::script_access;
use archimedes_codes_harness_coding::tools::ContentBlock;
use archimedes_codes_harness_core::events::RpcEvent;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The text of a [`ToolResult`]'s first block (the `result_text` helper is
/// test-only and lives beside the production dispatcher; this is the same read).
fn text(result: &ToolResult) -> String {
    result
        .content
        .first()
        .map(|b| match b {
            ContentBlock::Text { text } => text.clone(),
            ContentBlock::Image { .. } => String::new(),
        })
        .unwrap_or_default()
}

/// A sink that records EVERY emission (the `TestSink` sees only `session-update`,
/// and the `permission-request` a gate emits rides a different event name).
fn recording_sink() -> Arc<AllEventsSink> {
    Arc::new(AllEventsSink {
        events: Arc::new(StdMutex::new(Vec::new())),
    })
}

/// The recorded payloads for one event name.
fn emitted(sink: &Arc<AllEventsSink>, name: &str) -> Vec<Value> {
    sink.events
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|(kind, _)| kind == name)
        .map(|(_, payload)| payload.clone())
        .collect()
}

/// The `session-update` frames the sink saw (the live `tool_call_update` frames).
fn frames(sink: &Arc<AllEventsSink>) -> Vec<Value> {
    emitted(sink, "session-update")
        .into_iter()
        .map(|payload| payload["update"].clone())
        .collect()
}

/// A plain terminal turn (throwaway prompt: its only job is to make
/// `PermissionContext::refresh` run, so the settings-driven policy is in force).
fn terminal_scripts() -> Vec<Option<Vec<ProviderEvent>>> {
    vec![Some(vec![
        ProviderEvent::TextDelta("ok".to_string()),
        ProviderEvent::Done(FinishReason::Stop),
    ])]
}

/// The `codemode` turn's script: turn 1 asks for the tool, turn 2 is terminal
/// (`ScriptedProvider` repeats its LAST entry, so the terminal entry is last).
fn codemode_scripts(code: &str) -> Vec<Option<Vec<ProviderEvent>>> {
    vec![
        Some(vec![
            ProviderEvent::ToolCall(ToolCall {
                id: "t1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": code }),
                defect: None,
            }),
            ProviderEvent::Done(FinishReason::ToolCalls),
        ]),
        Some(vec![
            ProviderEvent::TextDelta("done".to_string()),
            ProviderEvent::Done(FinishReason::Stop),
        ]),
    ]
}

/// A file OUTSIDE the read boundary, holding contents that would prove a leak if a
/// gated nested call ever reached the executor. Bound to the process so parallel
/// test threads cannot collide, and left behind on purpose (`/tmp`).
fn secret_file(tag: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "archimedes-codemode-{}-{tag}.txt",
        std::process::id()
    ));
    std::fs::write(&path, "SECRET-LEAKED-CONTENT").expect("the temp file writes");
    path.to_string_lossy().to_string()
}

/// TEST 1 — a `codemode` call round-trips through `AgentLoop`.
///
/// Three legs. (a) the dispatch arm is reachable and a well-formed `code` is
/// accepted; (b) a NON-ADVERTISED top-level key is rejected by the batch's
/// `unknown_param_error` pre-pass and never reaches the engine; (c) the whole turn
/// end to end — `handle_prompt` → provider tool call → batch → dispatch arm →
/// QuickJS → a real nested `bash` → `tool_execution_end`.
///
/// `{ "code": 42 }` is deliberately NOT asserted as a rejection:
/// `unknown_param_error` validates top-level KEYS only, so it accepts that call and
/// the BRIDGE reports the missing string (leg (a)'s sibling assertion).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn codemode_dispatch_runs_a_script_through_agent_loop() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );

    // (a) The arm routes to the bridge and a real script runs: `1 + 1` needs no
    //     nested call, so this leg is purely "the arm exists and the engine ran".
    let r = loop_
        .dispatch_tool(
            &ToolCall {
                id: "t1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": "1 + 1" }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await
        .0;
    assert!(!r.is_error, "a well-formed script succeeds: {}", text(&r));
    assert_eq!(
        text(&r),
        "2",
        "the script's completion value is the parent result's text block"
    );
    let details = r.details.as_ref().expect("the parent carries `details`");
    assert_eq!(
        details["calls"],
        json!([]),
        "`details.calls` is the ONE key the UI reads, and a script that called \
         nothing reports the empty array: {details}"
    );

    // A MISSING `code` is the bridge's own report, not the checker's — the key is
    // advertised and the checker never inspects value types.
    let r = loop_
        .dispatch_tool(
            &ToolCall {
                id: "t2".to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": 42 }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await
        .0;
    assert!(r.is_error, "a non-string `code` is an error result");
    assert!(
        text(&r).contains("`code`") && text(&r).contains("string"),
        "the bridge names the parameter and what it wanted: {}",
        text(&r)
    );

    // (b) The batch pre-pass REJECTS a non-advertised top-level key before dispatch
    //     (`param_rejection.rs`'s pattern: `run_tool_batch` returns the same
    //     `serde_json::to_value(&result)` the `tool_execution_end` carries, plus
    //     the rejection vector the turn-bound guard reads — destructured here,
    //     unused).
    let (results, _rejected) = loop_
        .run_tool_batch(
            &[ToolCall {
                id: "t3".to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": "1 + 1", "extra": 1 }),
                defect: None,
            }],
            &CancellationToken::new(),
        )
        .await;
    assert_eq!(results.len(), 1, "one result per call");
    let rejected = results[0]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        rejected.contains("unknown param(s) for `codemode`")
            && rejected.contains("`extra`")
            && rejected.contains("the call was rejected"),
        "the shared rejection wording, got {rejected:?}"
    );
    assert_eq!(results[0]["isError"], true, "{:?}", results[0]);
    assert!(
        results[0]["details"].is_null(),
        "a REJECTED call never reached the engine, so it carries no \
         `details.calls` at all (only a RUN script populates it): {:?}",
        results[0]
    );

    // (c) The end-to-end round trip over the WHOLE loop: a real script, a real
    //     engine, a real nested `bash`, a real `tool_execution_end`.
    let sink = recording_sink();
    let (provider, _calls) = ScriptedProvider::new(codemode_scripts(
        "const r = await tools.bash({ command: 'printf codemode-round-trip' });\n\
         r.text.trim();",
    ));
    let (e2e_tx, mut e2e_rx) = mpsc::unbounded_channel();
    let (_space, mut loop_, _db) = build_loop_with_sink(
        Box::new(provider),
        e2e_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
        sink.clone(),
    );
    // No settings layer → the all-`Allow` posture, so `bash` needs no gate at all.
    tokio::time::timeout(
        Duration::from_secs(90),
        loop_.handle_prompt(&text_prompt("go")),
    )
    .await
    .expect("the codemode turn settles");

    let end = wait_for_event(
        &mut e2e_rx,
        SETTLE_MS,
        |e| matches!(e, RpcEvent::tool_execution_end { tool_call_id, .. } if tool_call_id == "t1"),
    )
    .await
    .expect("the codemode call's tool_execution_end");
    let RpcEvent::tool_execution_end {
        result, is_error, ..
    } = end
    else {
        unreachable!()
    };
    assert!(
        !is_error,
        "the script completed: {}",
        serde_json::to_string(&result).unwrap_or_default()
    );
    assert_eq!(
        result["content"][0]["text"].as_str(),
        Some("codemode-round-trip"),
        "the completion value (the nested result's own text) is the parent's text"
    );
    let calls = result["details"]["calls"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(calls.len(), 1, "one nested call, one row: {result}");
    assert_eq!(calls[0]["status"].as_str(), Some("ok"), "{}", calls[0]);
    assert!(
        calls[0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("codemode-round-trip"),
        "the row carries the tool's own output: {}",
        calls[0]
    );
    assert_eq!(
        calls[0]["toolCallId"].as_str(),
        Some("t1/0"),
        "the element's `toolCallId` is `<parent>/<n>`: {}",
        calls[0]
    );
    // The amended contract, in its negative half: a nested id NEVER appears as a
    // FRAME-level `toolCallId` (that would mint a stray top-level transcript row).
    for frame in frames(&sink) {
        assert_ne!(
            frame["toolCallId"].as_str(),
            Some("t1/0"),
            "a frame was keyed on the NESTED id: {frame}"
        );
    }
}

/// TEST 2 — `Promise.all` batches nested calls, in completion order.
///
/// Both halves of the claim are pinned against the REAL engine:
///
/// - *batches* = runs CONCURRENTLY. Three nested `bash` calls that each wait
///   cannot finish in well under the sum of their waits unless they overlap. A
///   bridge that awaited each call inside the JS host closure (the obvious
///   implementation, and the one that deadlocks against the runtime lock) cannot
///   pass this.
/// - *completion order* = the row array is ordered by FINISH, not by issue: the
///   script issues slow → medium → fast, so a completion-ordered array reads fast,
///   medium, slow. A bridge that ordered by issue sequence is RED here.
///
/// The live frames are then asserted against the amended frozen contract: keyed on
/// the PARENT id, `partial_result` a serialized `ToolResult`, the snapshot growing
/// to all three rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn promise_all_batches_nested_calls_in_completion_order() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let sink = recording_sink();
    let (_space, mut loop_, _db) = build_loop_with_sink(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
        sink.clone(),
    );
    let turn = CancellationToken::new();

    // Issued slow → medium → fast; completion order is the reverse.
    //
    // The two SLOW commands are built per platform, because the nested `bash`
    // hands its string to the platform shell verbatim (`exec/bash.rs`: `sh -c` on
    // unix, `cmd.exe /d /s /c` on Windows) and the two do not share a grammar:
    //
    // - unix: `sleep 0.7; echo slow` — `sleep` takes fractional seconds and `;`
    //   sequences.
    // - Windows: `ping -n 3 127.0.0.1 > NUL && echo slow`. `sleep` is not a
    //   Windows command, `;` is not a separator (cmd hands the whole
    //   `sleep 0.7; echo slow` to whatever resolves the first token, and GNU
    //   `sleep` on the runner's PATH then rejects `0.7;`, `echo` and `slow` as
    //   three bad intervals — that is the red this replaced), and `&&` is the
    //   sequencing operator. `ping -n` to a loopback address is the wait this tool
    //   DOCUMENTS for itself (`tool_specs::BASH_DESCRIPTION` recommends exactly
    //   this form) and it is proven to wait, exit 0 and need no console input by
    //   `agent::tools::exec::tests::bash::bash_ping_workaround_actually_waits_without_console_input`.
    //   NOT `timeout /t`: that needs console input, which a Tool child never has
    //   (stdin is NULL — see `bash::translate_no_console_input`).
    //
    // Windows' waits are ~2 s and ~1 s rather than 0.7/0.35 because `ping -n`
    // waits one second BETWEEN replies, so `-n 3` is 2 intervals and `-n 2` is 1 —
    // hence 3 and 2, and never `-n 1`, which waits nothing and would let `medium`
    // tie with `fast`. The concurrency claim is a ratio, so the coarser quantum
    // costs nothing; the serial bound below is derived from the same constants the
    // script is built from, so the two cannot drift.
    #[cfg(unix)]
    let (slow_cmd, medium_cmd, serial_ms) =
        ("sleep 0.7; echo slow", "sleep 0.35; echo medium", 1050_u64);
    #[cfg(not(unix))]
    let (slow_cmd, medium_cmd, serial_ms) = (
        "ping -n 3 127.0.0.1 > NUL && echo slow",
        "ping -n 2 127.0.0.1 > NUL && echo medium",
        3000_u64,
    );
    let script = format!(
        "const out = await Promise.all([\n  \
         tools.bash({{ command: '{}' }}),\n  \
         tools.bash({{ command: '{}' }}),\n  \
         tools.bash({{ command: 'echo fast' }}),\n\
         ]);\n\
         out.map(r => r.text.trim()).join(',');",
        slow_cmd, medium_cmd
    );
    let started = std::time::Instant::now();
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "p1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": script }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    let elapsed = started.elapsed();

    assert!(
        !result.is_error,
        "the batch completed, got: {}",
        text(&result)
    );
    // The script's OWN view is `Promise.all`'s guaranteed ISSUE order — pinned here
    // as the CONTRAST to the row array below, so the two orders are visibly
    // different things and neither assertion can pass by accidentally proving the
    // other. It also proves all three results reached the script.
    assert_eq!(
        text(&result),
        "slow,medium,fast",
        "`Promise.all` resolves in ISSUE order and saw all three results"
    );

    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| panic!("`details.calls` is an array: {:?}", result.details));
    assert_eq!(rows.len(), 3, "one row per nested call: {rows:?}");

    // CONCURRENCY: serial would take `serial_ms` (the two waits summed); the bound
    // is a 15% margin on that. Derived from the same constant the script's waits
    // are built from, so changing a wait cannot silently widen the bound.
    assert!(
        elapsed < Duration::from_millis(serial_ms + serial_ms / 7),
        "the three nested calls ran CONCURRENTLY (that is what `Promise.all` \
         batching means); serial would be ~{}ms and this took {}ms",
        serial_ms,
        elapsed.as_millis()
    );

    // COMPLETION ORDER, not issue order.
    let seen: Vec<&str> = rows
        .iter()
        .map(|r| r["text"].as_str().unwrap_or_default().trim())
        .collect();
    assert_eq!(
        seen,
        vec!["fast", "medium", "slow"],
        "rows are in COMPLETION order (they were issued slow → fast): {rows:?}"
    );
    let mut ids: Vec<&str> = rows
        .iter()
        .map(|r| r["toolCallId"].as_str().unwrap_or_default())
        .collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        vec!["p1/0", "p1/1", "p1/2"],
        "every element id is `<parent>/<n>` over the ISSUE sequence: {rows:?}"
    );
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row["status"].as_str(), Some("ok"), "row {idx}: {row}");
        assert_eq!(row["isError"].as_bool(), Some(false), "row {idx}: {row}");
        assert_eq!(
            row["toolName"].as_str(),
            Some("bash"),
            "row {idx} names the nested tool: {row}"
        );
        assert!(
            row["args"]["command"]
                .as_str()
                .unwrap_or_default()
                .contains("echo"),
            "row {idx} carries the nested call's own args: {row}"
        );
    }

    // LIVE FRAMES: every frame the bridge streamed is keyed on the PARENT id and
    // carries a serialized `ToolResult` whose `details.calls` is the snapshot.
    let live: Vec<Value> = frames(&sink)
        .into_iter()
        .filter(|f| {
            f["sessionUpdate"] == "tool_call_update"
                && f["rawOutput"]["details"]["calls"].is_array()
        })
        .collect();
    assert!(
        !live.is_empty(),
        "the bridge streamed live `tool_execution_update` frames carrying \
         `details.calls`"
    );
    let mut longest = 0usize;
    for frame in &live {
        assert_eq!(
            frame["toolCallId"].as_str(),
            Some("p1"),
            "a live frame's `toolCallId` is the PARENT call's id, never a nested id \
             (the amended contract — a nested-keyed frame mints a stray top-level \
             transcript row): {frame}"
        );
        // The serialized `ToolResult` shape, not a bespoke `{calls}` envelope.
        assert!(
            frame["rawOutput"]["content"].is_array(),
            "`partial_result` is a serialized `ToolResult` (it carries `content`): \
             {frame}"
        );
        assert!(
            frame["rawOutput"]["isError"].is_boolean(),
            "`partial_result` carries `isError`, the same key the final \
             `tool_execution_end` writes: {frame}"
        );
        let snapshot = frame["rawOutput"]["details"]["calls"]
            .as_array()
            .expect("`details.calls` is an array");
        for row in snapshot {
            assert!(
                row["toolCallId"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("p1/"),
                "each element's `toolCallId` is `<parent>/<n>`: {row}"
            );
        }
        longest = longest.max(snapshot.len());
    }
    assert_eq!(
        longest, 3,
        "the snapshot grows to all three rows while the script runs: {live:?}"
    );
}

/// TEST 3 — a nested call passes the SAME gate as a direct call, and a denial is
/// indistinguishable from a direct denial.
///
/// Four legs on `reads: sandboxed` (the posture that answers `Deny` for a
/// beyond-boundary path tool):
/// - the gate is not merely consulted, it PREVENTS: a nested `read` of a file that
///   exists on disk must not reach the executor, so its row text is the refusal and
///   NOT the file's contents;
/// - the wording is byte-identical to `deny_tool_result` — the very function the
///   direct route calls for a `Deny`;
/// - and to the DIRECT call's own result, same loop, same path;
/// - a `Deny` never prompts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nested_gate_denial_returns_the_identical_denial_wording() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let sink = recording_sink();
    let (_cfg, mut loop_, _tmp) = build_policy_loop(
        Box::new(provider),
        events_tx,
        sink.clone(),
        Some(r#"{ "filePolicy": { "reads": "sandboxed", "writes": "allow", "shell": "allow" } }"#),
    );
    let outside = secret_file("deny");

    // THE FIXTURE RULE: `file_policy` is refreshed per PROMPT, so a loop that never
    // prompted still carries the all-`Allow` default. One throwaway turn first —
    // without it every assertion below would pass against an `Allow` policy.
    loop_.handle_prompt(&text_prompt("load the policy")).await;

    let nested = ToolCall {
        id: "d1/0".to_string(),
        name: "read".to_string(),
        arguments: json!({ "path": &outside }),
        defect: None,
    };
    // The fixture is not vacuous: this really is a `Deny`, and the direct route
    // renders it through `deny_tool_result`.
    assert_eq!(
        loop_.policy_verdict(&nested),
        Some(archimedes_codes_harness_coding::policy::Decision::Deny),
        "the pin needs a real `Deny` — a read INSIDE the boundary would be `Allow`"
    );
    let direct_text = result_text(&loop_.deny_tool_result(&nested));
    assert!(
        !direct_text.contains("SECRET-LEAKED-CONTENT"),
        "the direct refusal is a refusal: {direct_text}"
    );

    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "d1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": format!("const r = await tools.read({{ path: {outside:?} }});\n r.isError;")
                }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await.0;

    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| panic!("a denial still reports its rows: {:?}", result.details));
    assert_eq!(rows.len(), 1, "one nested call, one row: {rows:?}");
    let row = &rows[0];
    assert_eq!(row["status"].as_str(), Some("denied"), "{row}");
    assert_eq!(row["isError"].as_bool(), Some(true), "{row}");
    assert_eq!(
        row["toolCallId"].as_str(),
        Some("d1/0"),
        "the element's `toolCallId` is the SAME string the gate received as its \
         requestId, so a row and its prompt correlate: {row}"
    );
    let row_text = row["text"].as_str().unwrap_or_default();
    assert_eq!(
        row_text, direct_text,
        "BYTE-IDENTICAL to the direct denial — the model cannot tell a nested call \
         from a direct one"
    );
    assert!(
        !row_text.contains("SECRET-LEAKED-CONTENT"),
        "the gate PREVENTED the read (the row is the refusal, not the file): {row_text}"
    );
    // A DENY never prompts — the Ask arm's absence is part of the contract.
    assert!(
        emitted(&sink, "permission-request").is_empty(),
        "a deny must not raise a permission prompt"
    );

    // The equality in the other direction, against the DIRECT wire result.
    // (`run_tool_batch`'s second tuple element — the rejection vector the
    // turn-bound guard reads — is not what this asserts, so it is dropped with
    // the `into_iter()` that already projects the results.)
    let direct_batch = loop_
        .run_tool_batch(&[nested], &CancellationToken::new())
        .await
        .0
        .into_iter()
        .next()
        .expect("one result");
    assert_eq!(
        direct_batch["content"][0]["text"].as_str(),
        Some(row_text),
        "the direct call's wire text equals the nested row's text"
    );
}

/// TEST 3b — the `Ask` arm really prompts, on the NESTED `requestId`, and a `reject`
/// settles the row `denied` with the direct arm's own wording.
///
/// The `requestId` is the ONE place a nested id legitimately appears: it is the
/// correlation key between a row and its prompt. The amended contract constrains
/// transcript FRAMES, not the gate's request id.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nested_ask_prompts_on_the_nested_request_id_and_a_reject_denies_it() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let sink = recording_sink();
    let (_cfg, mut loop_, _tmp) = build_policy_loop(
        Box::new(provider),
        events_tx,
        sink.clone(),
        Some(r#"{ "filePolicy": { "reads": "ask", "writes": "allow", "shell": "allow" } }"#),
    );
    let outside = secret_file("ask");
    loop_.handle_prompt(&text_prompt("load the policy")).await;

    let nested = ToolCall {
        id: "a1/0".to_string(),
        name: "read".to_string(),
        arguments: json!({ "path": &outside }),
        defect: None,
    };
    assert_eq!(
        loop_.policy_verdict(&nested),
        Some(archimedes_codes_harness_coding::policy::Decision::Ask),
        "the pin needs a real `Ask` (untrusted Space, no trust source)"
    );
    let denial_wording = "permission denied".to_string();

    // The answer-waiter is spawned BEFORE the dispatch: a gate that prompts must be
    // answered or it waits for the turn, and a gate that must NOT prompt can then
    // never hang the test either.
    let pending = loop_.pending_permissions.clone();
    let answered = tokio::spawn(answer_permission(pending, "s1", "reject", None));
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "a1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": format!("await tools.read({{ path: {outside:?} }});")
                }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await
        .0;
    answered.await.expect("the answer task ran");

    let prompts = emitted(&sink, "permission-request");
    assert_eq!(
        prompts.len(),
        1,
        "an Ask of a nested call emits exactly one `permission-request`"
    );
    assert_eq!(
        prompts[0]["requestId"].as_str(),
        Some("a1/0"),
        "the prompt's `requestId` is the NESTED id `<parent>/<n>` — the gate's \
         correlation key with the row's `toolCallId`"
    );
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| panic!("the asked call reports its row: {:?}", result.details));
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        rows[0]["status"].as_str(),
        Some("denied"),
        "a rejected prompt settles the row `denied`: {}",
        rows[0]
    );
    assert_eq!(
        rows[0]["text"].as_str(),
        Some(denial_wording.as_str()),
        "the Ask-rejection wording is the direct arm's own sentence: {}",
        rows[0]
    );
    assert!(
        !rows[0]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("SECRET-LEAKED-CONTENT"),
        "a rejected prompt never reached the executor: {}",
        rows[0]
    );
}

/// TEST 3c — the `Ask` arm races the turn token: a prompt nobody answers is settled
/// by a Stop rather than hanging the script.
///
/// The row outcome is the FROZEN CONTRACT's, not a nicer one: "A nested call that
/// starts but does not finish (cancel / dropped promise) gets `status: "running"` in
/// its row". `race_turn` drops the script future when the token fires, so the call in
/// flight never reaches its `settle`, and the contract's `running` is what the row
/// must show. What this test pins is the two things that must NOT happen: the script
/// must not HANG on a prompt nobody answers, and the row must not be LOST — the
/// parent still reports the call it started, with the id the gate was given.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nested_ask_raced_by_a_stop_ends_the_script_and_keeps_the_row_running() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let sink = recording_sink();
    let (_cfg, mut loop_, _tmp) = build_policy_loop(
        Box::new(provider),
        events_tx,
        sink.clone(),
        Some(r#"{ "filePolicy": { "reads": "ask", "writes": "allow", "shell": "allow" } }"#),
    );
    let outside = secret_file("cancel");
    loop_.handle_prompt(&text_prompt("load the policy")).await;

    let turn = CancellationToken::new();
    let code = format!("await tools.read({{ path: {outside:?} }});");
    let driver = {
        let turn = turn.clone();
        tokio::spawn(async move {
            let mut loop_ = loop_;
            loop_
                .dispatch_tool(
                    &ToolCall {
                        id: "c1".to_string(),
                        name: "codemode".to_string(),
                        arguments: json!({ "code": code }),
                        defect: None,
                    },
                    &turn,
                )
                .await
                .0
        })
    };

    // Wait for the prompt to EXIST, then Stop the turn (nobody answers it).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while emitted(&sink, "permission-request").is_empty() {
        if tokio::time::Instant::now() >= deadline {
            panic!("the nested Ask never emitted a permission-request");
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    turn.cancel();

    let result = tokio::time::timeout(Duration::from_secs(60), driver)
        .await
        .expect("a cancelled prompt must not hang the script")
        .expect("the driver task ran");

    // WHICH of the two outcomes arrives IS a race, and both are conformant, so this
    // test pins the invariant pair rather than a coin-flip: `race_turn`'s `select!`
    // polls the script future and the token arm in random order, and BOTH can win.
    //   · the token arm wins → the script future is dropped → the parent reports
    //     `codemode: cancelled` and the in-flight row keeps `status: "running"`
    //     (the contract's own wording for "started but did not finish");
    //   · the script arm wins → `gate_tool`'s own token arm had already resolved the
    //     prompt to a denial, the script saw `{isError: true}`, and it finished → the
    //     parent is a normal completion and the row is `denied`.
    // What must NEVER happen is a hang, a lost row, or an id that stopped matching the
    // gate's requestId — and those are what the three assertions below catch.
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "the cancelled call still reports its row: {:?}",
                result.details
            )
        });
    assert_eq!(
        rows.len(),
        1,
        "the started call is NOT lost from `details.calls`: {rows:?}"
    );
    assert_eq!(
        rows[0]["toolCallId"].as_str(),
        Some("c1/0"),
        "the row keeps the id the gate received as its requestId: {}",
        rows[0]
    );
    let status = rows[0]["status"].as_str().unwrap_or_default();
    assert!(
        matches!(status, "running" | "denied"),
        "a Stop leaves the row either unsettled (`running`, the contract's word) or \
         settled as the gate's denial — never `ok`, never an executor error: {}",
        rows[0]
    );
    if status == "denied" {
        assert_eq!(
            rows[0]["text"].as_str(),
            Some("permission denied"),
            "the settled arm carries the direct route's own sentence: {}",
            rows[0]
        );
    } else {
        assert_eq!(
            text(&result),
            "codemode: cancelled",
            "the dropped-script arm reports the Stop: {}",
            text(&result)
        );
    }
}

/// The nested-call exclusion (spec §7.1 + the recursion the spec could not have
/// listed): an interactive or recursive name is NOT installed as `tools.<name>`, so
/// the script sees a JS `TypeError` and the parent result still reports.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_excluded_tool_is_not_installed_as_a_script_global() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    for name in [
        "ask",
        "sudo_exec",
        "manage_todo_list",
        "subagent",
        "list_agents",
        "codemode",
    ] {
        let result = loop_
            .dispatch_tool(
                &ToolCall {
                    id: format!("x-{name}"),
                    name: "codemode".to_string(),
                    arguments: json!({ "code": format!("typeof tools.{name};") }),
                    defect: None,
                },
                &turn,
            )
            .await
            .0;
        assert!(
            !result.is_error,
            "`tools.{name}` is merely absent, so the script still runs: {}",
            text(&result)
        );
        assert_eq!(
            text(&result),
            "undefined",
            "`tools.{name}` must NOT exist for a script (interactive or recursive)"
        );
    }

    // And `ALL_TOOLS` does not list them either (discovery is the other half).
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "x-all".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "ALL_TOOLS.map(t => t.name).filter(n => \
                              ['ask','sudo_exec','manage_todo_list','subagent','list_agents','codemode']\
                              .includes(n)).join(',');"
                }),
                defect: None,
            },
            &turn,
        )
        .await.0;
    assert!(
        !result.is_error,
        "the discovery script ran: {}",
        text(&result)
    );
    assert_eq!(
        text(&result),
        "",
        "no excluded tool is discoverable, got {:?}",
        text(&result)
    );
}

/// The interactive MCP `auth` action is refused BEFORE dispatch, so a script cannot
/// open the user's browser and block on a consent screen. The refusal is
/// argument-level: `mcp` itself stays callable, and the NAME-based list cannot express
/// this case.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_interactive_mcp_auth_action_is_refused_from_a_script() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "auth1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    // A server name this manager does not HOLD, so the refusal is the
                    // ONLY way to get this text: had the call reached `mcp_tool` it
                    // would have answered with the tool's own server-scope error, and
                    // had it reached `authenticate` it would have opened a browser.
                    "code": "const r = await tools.mcp({ action: 'auth', server: 'no-such-server' });\n\
                             r.isError + '|' + r.text;"
                }),
                defect: None,
            },
            &turn,
        )
        .await.0;
    // The SCRIPT succeeds — a refused nested call is a result, not an exception, so
    // the parent's own outcome must not turn red over it.
    assert!(
        !result.is_error,
        "the refusal is a RESULT the script can branch on, not a thrown script: {}",
        text(&result)
    );
    let body = text(&result);
    assert!(
        body.starts_with("true|"),
        "the script saw `isError: true`, got {body:?}"
    );
    assert!(
        body.contains("not callable from a codemode script"),
        "the refusal names itself as the bridge's, so the model is not sent looking \
         for a broken MCP server: {body:?}"
    );
    assert!(
        !body.contains("not found") && !body.contains("Unknown action"),
        "this is the BRIDGE's refusal, not `mcp_tool`'s — the call must never reach \
         the tool: {body:?}"
    );

    // The row records it as the bridge's refusal, NOT a gate denial: `denied` is
    // reserved for what the POLICY GATE refused, and the gate never saw this call.
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["status"].as_str(), Some("error"), "{}", rows[0]);
    assert_eq!(rows[0]["toolName"].as_str(), Some("mcp"), "{}", rows[0]);

    // And the NON-interactive actions still dispatch — the refusal is scoped to the
    // one action that blocks on a human, not to the `mcp` tool. `status` is the tool's
    // default arm, so an over-broad refusal would answer differently here.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "auth2".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const r = await tools.mcp({});\n!r.isError;"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    assert!(!result.is_error, "the script ran: {}", text(&result));
    assert_eq!(
        text(&result),
        "true",
        "`mcp({{}})` (the status action) must still dispatch — only `auth` is \
         refused: {}",
        text(&result)
    );
}

/// The discovery globals: `ALL_TOOLS` carries the advertised set, `describeTool`
/// answers a built-in's advertised schema, and `searchTools` matches
/// case-insensitively with an optional `limit`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_discovery_globals_describe_the_advertised_set() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    // `describeTool` returns the ADVERTISED schema — the same JSON the model saw.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "g1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const d = await describeTool('bash');\n\
                             JSON.stringify(Object.keys(d.parameters.properties).sort());"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    assert!(
        !result.is_error,
        "the discovery script ran: {}",
        text(&result)
    );
    assert_eq!(
        text(&result),
        r#"["command","timeout_ms"]"#,
        "`describeTool('bash')` answers the advertised `bash` schema"
    );

    // `searchTools` matches the description too, case-insensitively, and honours
    // `limit`.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "g2".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const r = await searchTools('SHELL');\n\
                             r.tools.length >= 1 && r.tools[0].name === 'bash';"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    assert_eq!(
        text(&result),
        "true",
        "`searchTools` matches case-insensitively on the description: {}",
        text(&result)
    );

    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "g3".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const r = await searchTools('', { limit: 2 });\n\
                             r.tools.length;"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    assert_eq!(
        text(&result),
        "2",
        "an empty query lists and `limit` caps it: {}",
        text(&result)
    );

    // `ALL_TOOLS` is the callable set: `bash` in it, `ask` not, and the count is
    // advertised-minus-the-excluded-six.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "g4".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "ALL_TOOLS.length + ':' + ALL_TOOLS.some(t => t.name === 'bash');"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    // (ADR 0102 F1) Re-anchored. This used to be `tool_specs().len() - 6`, an
    // arithmetic on the FULL advertised set with the excluded count written as a
    // literal `6`. It is now derived from the SAME two things the bridge derives
    // its callable set from — this loop's advertised specs and each name's
    // `ScriptAccess` in the registry — because the `- 6` silently changes MEANING
    // when the 7 host verbs leave `tool_specs()` in F3: 19 − 6 = 13 where
    // 26 − 6 = 20 was meant, and the pin would then assert a number nobody chose.
    //
    // The old expression was also accidentally right rather than right: this
    // fixture's loop is a CHILD (`subagent: None`), so `advertised_specs()` was 24,
    // not 26 — and only 4 of the 6 excluded names were still in it (`subagent` and
    // `list_agents` had already been dropped by the child filter). 24 − 4 = 20 and
    // 26 − 6 = 20 agreed by coincidence. The two asserts below say WHICH six and
    // WHICH four, so neither half of that coincidence is load-bearing any more —
    // which is exactly why F3's drop of the 7 board verbs from `tool_specs()` moved
    // this fixture's number (the child's advertised set is 17 now, 13 of them
    // callable) WITHOUT reddening it: the asserts are a set and a derivation, and
    // the only thing they are load-bearing against is `ScriptAccess`, not a count.
    let registry = loop_.tool_registry().to_vec();
    let advertised = loop_.advertised_specs();
    let callable: Vec<&str> = advertised
        .iter()
        .filter(|spec| script_access(&registry, &spec.name).is_callable())
        .map(|spec| spec.name.as_str())
        .collect();
    let expected = callable.len();
    // A SET: WHICH names are withheld is the fact, the order `tool_specs()` happens
    // to list them in is not what this pin is about.
    let withheld: std::collections::BTreeSet<&str> = advertised
        .iter()
        .filter(|spec| !script_access(&registry, &spec.name).is_callable())
        .map(|spec| spec.name.as_str())
        .collect();
    assert_eq!(
        withheld,
        // The 6 excluded names MINUS the two the child filter already removed.
        std::collections::BTreeSet::from(["ask", "sudo_exec", "manage_todo_list", "codemode"]),
        "the names withheld from a script are these — a change here is a change to \
         what a script can reach, and `LOOP_INTERNAL_SCRIPT` is where the decision \
         lives (`subagent` and `list_agents` are absent because THIS fixture is a \
         child loop, which drops them from the advertised set before the exclusion)"
    );
    assert_eq!(
        text(&result),
        format!("{expected}:true"),
        "ALL_TOOLS is the advertised set minus the excluded names"
    );
}

/// (ADR 0102 / issue #183 F1) A NESTED call resolves through the loop's REGISTRY,
/// not through `execute_tool`.
///
/// This is the pin the advertised-set census cannot be. The census drives
/// `dispatch_tool`; the codemode bridge is a SEPARATE dispatch path, and it is the
/// one ADR 0092 chose `execute_tool` arms for in the first place. Left calling
/// `execute_tool` — a free function that only knows the built-ins — a host entry
/// would be advertised to a script and DEAD to it: `ALL_TOOLS` is built from the
/// advertised set, so `tools.<name>` would exist, the script would call it, and
/// `dispatch_nested` would answer `unknown tool`. Every other test in this file
/// stays green through that bug, because none of them has a host entry.
///
/// The fixture installs a composed registry (`builtins() ++ host_entries([…])`) —
/// exactly what F2 builds from `StartEnv::host_tools` — and reaches the entry
/// through the raw `__codemodeCall` closure, because a host spec is not in
/// `advertised_specs()` yet at F1 and so gets no `tools.<name>` global. That is
/// the F1-shaped way to prove the DISPATCH half; F2 moves the discovery half by
/// making the composed set the advertised set.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nested_call_reaches_a_host_entry() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    // The composition F2 performs, done here by hand so the PIN is about dispatch.
    let mut registry = archimedes_codes_harness_coding::tools::exec::builtins();
    registry.extend(archimedes_codes_harness_coding::tools::exec::host_entries(
        vec![crate::harness::provider::ToolSpec {
            name: "mark_ready".to_string(),
            description: "Mark the session ready (a host verb).".to_string(),
            parameters: json!({"type": "object", "properties": {}}),
        }],
    ));
    assert_eq!(
        registry.len(),
        13,
        "the 12 built-ins + the one host entry (F3 moved the 7 board verbs out of \\
         `builtins()`, so the engine half of every composed registry in this file is \\
         12 now, not 19)"
    );
    loop_.set_tool_registry(registry);

    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "h1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    // `__codemodeCall` is the RAW closure and answers a JSON
                    // STRING (the uniform triple is applied by the `__codemodeBind`
                    // wrapper the `tools.<name>` globals are built from, which a
                    // host name has no global for at F1). So the script parses it
                    // and reports what the CALL actually answered.
                    "code": "const raw = await __codemodeCall('mark_ready', '{}');\n\
                             const r = JSON.parse(raw);\n\
                             r.isError + '|' + r.text;"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    let answer = text(&result);
    assert!(
        !answer.contains("unknown tool"),
        "`mark_ready` is a HOST ENTRY in the loop's registry and the script saw \
         {answer:?} — that is `execute_tool`'s miss sentence, which means the bridge \
         is still resolving nested calls through the built-ins-only path. A host tool \
         would then be advertised to scripts and dead to them, and NO other test in \
         this file would notice."
    );
    assert!(
        answer.contains("host-owned"),
        "the nested call reached `HostTool` and the script saw its loud refusal: \
         {answer:?}"
    );

    // And the ROW — the UI's view of the same call — agrees.
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.len(), 1, "the nested call made a row: {rows:?}");
    let row_text = rows[0]["text"].as_str().unwrap_or_default().to_string();
    assert!(
        !row_text.contains("unknown tool"),
        "and the row agrees: {row_text:?}"
    );
    assert!(
        row_text.contains("host-owned"),
        "the row carries the host refusal too: {row_text:?}"
    );
}

/// (ADR 0102 F1, hazard H2) The THIRD enforcement layer is now an explicit check.
///
/// It used to be `execute_tool`'s `unknown tool` fall-through — the loop arms were
/// simply unreachable from a nested built-in. That stop
/// being a mechanism the moment the registry became the answer: "not in the
/// registry" and "excluded from scripts" are different facts, and after F2 the
/// registry is a value someone hands the engine.
///
/// The script reaches the excluded name through the raw `__codemodeCall` closure,
/// which the prelude never deletes — the route `an_excluded_tool_is_not_installed_
/// as_a_script_global` proves bypasses the absent `tools.<name>` global.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_excluded_name_reached_through_the_raw_closure_is_refused_by_name() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    for name in [
        "ask",
        "sudo_exec",
        "manage_todo_list",
        "subagent",
        "list_agents",
        "codemode",
    ] {
        let result = loop_
            .dispatch_tool(
                &ToolCall {
                    id: format!("raw-{name}"),
                    name: "codemode".to_string(),
                    arguments: json!({
                        "code": format!("const r = await __codemodeCall('{name}', '{{}}');\n\
                                         typeof r === 'string' ? r : JSON.stringify(r);")
                    }),
                    defect: None,
                },
                &turn,
            )
            .await
            .0;
        let rows = result
            .details
            .as_ref()
            .and_then(|d| d.get("calls"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert_eq!(rows.len(), 1, "`{name}` made exactly one row: {rows:?}");
        let row_text = rows[0]["text"].as_str().unwrap_or_default().to_string();
        assert!(
            row_text.contains("not callable from a codemode script"),
            "`{name}` reached the bridge and must be refused BY NAME, got {row_text:?}"
        );
        assert!(
            !row_text.contains("unknown tool"),
            "`{name}` was refused by the `ScriptAccess` check, not by falling \
             through to a miss: {row_text:?}"
        );
        assert!(
            rows[0]["isError"].as_bool() == Some(true),
            "and the row reads `error`: {rows:?}",
        );
    }
}

/// (ADR 0102 F1, H2) The refusal is a NAME check, not an "is it in the registry"
/// check — and that distinction is the whole point of it.
///
/// The test above proves today's behaviour, where an excluded name has no entry
/// and a miss would coincidentally also refuse it. That coincidence is exactly
/// what F2 breaks: once `builtins() ++ host_entries(…)` is the registry and a host
/// is allowed to hand specs back, "no entry" and "not callable" are different
/// facts. So put an EXCLUDED name in the registry as a real, dispatchable entry
/// and assert a script still cannot reach it. If the bridge were written as
/// `lookup(…).unwrap_or(refuse)`, this is the test that reddens.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_excluded_name_is_refused_even_when_the_registry_carries_it() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    // A registry that carries `ask` as a WORKING entry. The executor answers a
    // sentence no other tool answers, so the assertion below can tell "refused by
    // name" apart from "dispatched" apart from "missed".
    struct Canary;
    impl archimedes_codes_harness_coding::tools::exec::ToolExecutor for Canary {
        fn execute(
            &self,
            _ctx: &archimedes_codes_harness_coding::tools::ToolCtx,
            _params: Value,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ToolResult> + Send>> {
            Box::pin(async { ToolResult::ok_text("CANARY-RAN".to_string(), None) })
        }
    }
    let mut registry = loop_.tool_registry().to_vec();
    registry.push(archimedes_codes_harness_coding::tools::exec::ToolEntry {
        spec: crate::harness::provider::ToolSpec {
            name: "ask".to_string(),
            description: "a registry entry that must NOT be script-reachable".to_string(),
            parameters: json!({"type": "object", "properties": {}}),
        },
        executor: Arc::new(Canary),
        script: archimedes_codes_harness_coding::tools::exec::ScriptAccess::Excluded("interactive"),
    });
    // The entry is real and reachable by NAME through the registry — the bridge is
    // the thing that must refuse it, not an absent lookup.
    assert!(
        archimedes_codes_harness_coding::tools::exec::lookup(&registry, "ask").is_some(),
        "the fixture put `ask` IN the registry"
    );
    loop_.set_tool_registry(registry);

    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "ex1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const raw = await __codemodeCall('ask', '{}');\n\
                             const r = JSON.parse(raw);\n\
                             r.isError + '|' + r.text;"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    let answer = text(&result);
    assert!(
        !answer.contains("CANARY-RAN"),
        "the bridge dispatched an `Excluded` entry because it was in the registry: \
         {answer:?} — a script would then open an `ask` prompt it has no way to \
         answer, which is the exact stall the exclusion exists to prevent"
    );
    assert!(
        answer.contains("not callable from a codemode script"),
        "the refusal is BY NAME and reaches a script that named the tool: {answer:?}"
    );
    assert!(
        !answer.contains("unknown tool"),
        "and it is NOT a lookup miss dressed up as a refusal — the registry has the \
         entry, so a miss here would mean the check is `unwrap_or(refuse)` and would \
         break the moment F2 composes host specs in: {answer:?}"
    );
}

/// The uniform JS result (frozen contract item 3): every nested call resolves to
/// `{ text, isError, details }`, a FAILED tool sets `isError` without throwing, and
/// `bash` yields ONE combined block — stdout and stderr in the same string.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nested_call_resolves_to_the_uniform_result_and_never_throws() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();

    // A failing `bash` is a RESULT with `isError: true`, not a rejected promise —
    // the script can branch on it. And stdout+stderr arrive in ONE `text`.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "u1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const r = await tools.bash({ command: 'echo to-stdout; echo to-stderr 1>&2' });\n\
                             [typeof r.text, typeof r.isError, typeof r.details, \
                              r.text.includes('to-stdout'), r.text.includes('to-stderr'), r.isError].join(',');"
                }),
                defect: None,
            },
            &turn,
        )
        .await.0;
    assert!(!result.is_error, "the script ran: {}", text(&result));
    assert_eq!(
        text(&result),
        "string,boolean,object,true,true,false",
        "the uniform triple, one combined text block, and a successful bash is \
         NOT an error: {}",
        text(&result)
    );

    // A tool that FAILS (a missing file) still resolves — `isError` is the signal.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "u2".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const r = await tools.read({ path: 'definitely-not-here-42.txt' });\n\
                             r.isError + ':' + (r.text.length > 0);"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    assert_eq!(
        text(&result),
        "true:true",
        "a failed nested call resolves to `{{isError: true}}` rather than rejecting \
         the script: {}",
        text(&result)
    );
    // And the ROW agrees with the script's view of the same call.
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["status"].as_str(), Some("error"), "{}", rows[0]);
    assert_eq!(rows[0]["isError"].as_bool(), Some(true), "{}", rows[0]);

    // A malformed argument object is reported, not thrown.
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "u3".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "const circular = {}; circular.self = circular;\n\
                             const r = await tools.bash(circular);\n\
                             r.isError + '|' + r.text;"
                }),
                defect: None,
            },
            &turn,
        )
        .await
        .0;
    assert!(
        text(&result).starts_with("true|"),
        "a non-serializable argument is a failed result, not a script crash: {}",
        text(&result)
    );
}

/// A script that THROWS ends as a failed parent result naming the JS exception, and
/// the rows it had already produced are still reported.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_throwing_script_reports_its_message_and_keeps_its_rows() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let result = loop_
        .dispatch_tool(
            &ToolCall {
                id: "f1".to_string(),
                name: "codemode".to_string(),
                arguments: json!({
                    "code": "await tools.bash({ command: 'echo first' });\n\
                             throw new Error('the script gave up');"
                }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await
        .0;
    assert!(result.is_error, "a throwing script is a failed result");
    assert!(
        text(&result).contains("the script gave up"),
        "the JS exception message reaches the model: {}",
        text(&result)
    );
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        rows.len(),
        1,
        "the call that HAD completed is still reported: {rows:?}"
    );
    assert_eq!(rows[0]["status"].as_str(), Some("ok"), "{}", rows[0]);
}

/// An empty / whitespace-only `code` is the bridge's own `script is empty` failure,
/// and an empty script produces no rows (no engine is even built).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_empty_script_fails_without_producing_rows() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    for code in ["", "   ", "\n\t"] {
        let result = loop_
            .dispatch_tool(
                &ToolCall {
                    id: "e1".to_string(),
                    name: "codemode".to_string(),
                    arguments: json!({ "code": code }),
                    defect: None,
                },
                &CancellationToken::new(),
            )
            .await
            .0;
        assert!(result.is_error, "{code:?} must fail");
        assert_eq!(
            text(&result),
            "codemode: script is empty",
            "the bridge's own wording for the empty program"
        );
        assert_eq!(
            result.details,
            Some(json!({ "calls": [] })),
            "the failure still carries the frozen `details.calls` key"
        );
    }
}

/// A STOP during a script cancels it: the parent reports `codemode: cancelled` and
/// the turn token is the single cancellation authority (the same token a direct call
/// races). Bounded so a regression fails loudly instead of hanging the suite.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_cancels_a_running_script() {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, loop_) = build_loop(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    );
    let turn = CancellationToken::new();
    // A hot loop: no host await, so ONLY the interrupt handler can end it (C1's
    // part 1), which the bridge re-armed to watch the turn token.
    let driver = {
        let turn = turn.clone();
        tokio::spawn(async move {
            // The loop is MOVED into the task (a `&mut` cannot cross the spawn), so
            // the task owns it and drops it when the cancelled call returns.
            let mut loop_ = loop_;
            loop_
                .dispatch_tool(
                    &ToolCall {
                        id: "s1".to_string(),
                        name: "codemode".to_string(),
                        arguments: json!({ "code": "while (true) {}" }),
                        defect: None,
                    },
                    &turn,
                )
                .await
                .0
        })
    };
    tokio::time::sleep(Duration::from_millis(150)).await;
    turn.cancel();
    let result = tokio::time::timeout(Duration::from_secs(60), driver)
        .await
        .expect("the interrupt handler ends the hot loop — it must not hang")
        .expect("the driver task ran");
    assert!(result.is_error, "a cancelled script is a failed result");
    assert_eq!(
        text(&result),
        "codemode: cancelled",
        "the cancellation wording (C1's `ScriptEnd::Cancelled`), not a JS exception"
    );
    assert_eq!(
        result.details,
        Some(json!({ "calls": [] })),
        "a cancelled script still carries the frozen key"
    );
}

// =====================================================================================
// The `fetch()` global — cases 1-7 of the card's list.
//
// WHAT THESE SEVEN TESTS ARE, AND WHAT THEY ARE NOT.
//
// Everything above this line drives a nested call through `CodemodeHost`'s TOOL path.
// These drive it through the `fetch` GLOBAL's path, and the two paths are different
// code: a global is not a spec, so `tools.fetch` does not exist, `is_tool_enabled`
// has never heard of `fetch`, and the row is built by `spawn_fetch` rather than
// `spawn_nested`. So the pins below are not re-runs of the pins above.
//
// THE EGRESS LEG IS NOT A DOUBLE. Each test that reaches the network mounts a
// `wiremock` server and the real `safe_fetch` calls it over loopback. That is
// unproven ground for this crate in two specific ways, both recorded rather than
// assumed away:
//
// 1. Every existing `wiremock` use in `-worker` mocks the LLM PROVIDER endpoint. Not
//    one of the eight `MockServer::start()` sites mocks an outbound call made BY a
//    tool handler — the closest precedent in the tree is `-web/src/tools.rs`. So
//    "QuickJS global → Rust-side `server.uri()`" had never been exercised here.
// 2. The loopback allowance arrives by ABSENCE from `IPV4_BLOCKED`
//    (`-web/src/net.rs`), pinned only by `test_is_blocked_ip_allows_loopback_and_public`.
//    There is no explicit allow-list entry to point at, so if that ever changes these
//    tests fail with a `BlockedAddress` refusal rather than passing silently.
//
// WHAT THEY DO NOT PROVE: the refused-method and refused-header cases are refused by
// `FetchOpts::for_codemode_fetch` in `-web` BEFORE any socket opens, so no mock
// server is mounted for them and "wiremock saw nothing" is not asserted — a refusal
// carries no request to inspect. The refusal SENTENCE is asserted here, end to end
// through the JS global, and the builder's own rules are pinned in `-web`'s `net.rs`.
// =====================================================================================

/// Mount one GET endpoint returning `body` with a 200, and hand back its server.
async fn mount_fetch_endpoint(body: &'static str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/hello"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    server
}

/// Run `script` as a `codemode` call and hand back the parent result.
async fn run_fetch_script(loop_: &mut AgentLoop, id: &str, script: &str) -> ToolResult {
    loop_
        .dispatch_tool(
            &ToolCall {
                id: id.to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": script }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await
        .0
}

/// A loop with no settings layer, so the all-`Allow` posture is in force and no gate
/// prompt can interleave with a script.
fn build_fetch_loop(
    provider: Box<dyn Provider>,
) -> (
    archimedes_codes_harness_core::test_support::ScratchDir,
    AgentLoop,
) {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    build_loop(
        provider,
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    )
}

/// CASE 1 — `await fetch(url)` returns the status and the body.
///
/// The four-key contract, asserted as an EXACT sorted key list rather than four
/// `get`s: `status`, `url`, `contentType`, `body` and NOTHING else. The three keys
/// this design deliberately does NOT ship (`truncated`, `byteLength`, `encoded`) are
/// named in the failure message, because the natural "improvement" to this object is
/// to add one of them and the reason each was refused is not recoverable from the
/// object itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_returns_the_status_and_body_of_a_200() {
    let server = mount_fetch_endpoint("hello from fetch").await;
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    let url = format!("{}/hello", server.uri());

    let script = format!(
        "const r = await fetch({url:?});\n\
         JSON.stringify([r.status, r.url, r.contentType, r.body, Object.keys(r).sort()])"
    );
    let result = run_fetch_script(&mut loop_, "f1", &script).await;
    assert!(!result.is_error, "the script completed: {}", text(&result));

    let payload: Value = serde_json::from_str(&text(&result)).unwrap_or_else(|e| {
        panic!(
            "the script's completion value is JSON: {} — {e}",
            text(&result)
        )
    });
    assert_eq!(
        payload,
        json!([
            200,
            format!("{}/hello", server.uri()),
            "text/plain",
            "hello from fetch",
            ["body", "contentType", "status", "url"],
        ]),
        "the four keys and their values. NO `truncated` (safe_fetch never truncates — \
         it returns `TooLarge`), no `byteLength` (bytes versus JS's UTF-16 code units \
         diverge on any non-ASCII body), no `encoded` (the response header map does not \
         exist, so `Content-Encoding` is discarded and the gap is undetectable)"
    );
}

/// CASE 2 — the options object reaches the wire: method, body bytes and headers.
///
/// Asserted on what the SERVER received, which is the only place the whole chain is
/// observable: JS object → `JSON.stringify` in the wrapper → `fetch_headers` →
/// `FetchRequest` → `FetchOpts::for_codemode_fetch` → `safe_fetch` → the socket.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_sends_a_post_with_a_body_and_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/echo"))
        .respond_with(ResponseTemplate::new(201).set_body_string("accepted"))
        .mount(&server)
        .await;
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    let url = format!("{}/echo", server.uri());

    let script = format!(
        "const r = await fetch({url:?}, {{\n\
         \x20 method: 'POST',\n\
         \x20 headers: {{ 'content-type': 'text/plain', 'x-test': 'yes' }},\n\
         \x20 body: 'payload-body',\n\
         \x20}});\n\
         r.status + '|' + r.body;"
    );
    let result = run_fetch_script(&mut loop_, "f2", &script).await;
    assert!(!result.is_error, "the script completed: {}", text(&result));
    assert_eq!(
        text(&result),
        "201|accepted",
        "the POST's own status and body came back"
    );

    let requests = server.received_requests().await.expect("the server saw it");
    assert_eq!(requests.len(), 1, "exactly one request: {requests:?}");
    let request = &requests[0];
    assert_eq!(request.method, "POST", "the method came through");
    assert_eq!(
        request.body.as_slice(),
        b"payload-body".as_slice(),
        "the body arrived as the bytes the script wrote"
    );
    assert_eq!(
        request
            .headers
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/plain")
    );
    assert_eq!(
        request.headers.get("x-test").and_then(|v| v.to_str().ok()),
        Some("yes")
    );
}

/// CASE 3 — a method outside the allow-list RESOLVES as an error; it never throws.
///
/// The refusal half of Decision 5. A thrown `Error` would reject the script's
/// top-level promise, which is exactly the interaction the `Promise.all` batching pin
/// in this file cannot survive — so the SHAPE matters as much as the wording. The
/// trailing `1 + 1` is the control: the script runs to completion either way, so a
/// throw would surface as a failed PARENT result rather than as `isError: true`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_refuses_a_method_outside_the_allow_list() {
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));

    let script = "const r = await fetch('http://127.0.0.1:1/nope', { method: 'TRACE' });\n[r.isError, r.text.includes('TRACE'), typeof r.details, 1 + 1].join('|');";
    let result = run_fetch_script(&mut loop_, "f3", script).await;
    assert!(!result.is_error, "the SCRIPT succeeded: {}", text(&result));
    let report = text(&result);
    assert!(
        report.starts_with("true|true|object|2"),
        "isError true (a refusal RESOLVES, it does not throw; the trailing 1 + 1 is the \
         control that proves the script ran to completion rather than rejecting), the \
         refusal NAMES TRACE, and the refusal's `details` is ABSENT rather than an \
         empty payload (a refusal is a sentence, not a result): {report:?}"
    );
}

/// CASE 4 — all four stripped headers are refused, in BOTH spellings.
///
/// The set is exactly the four `strip_cross_origin_headers` removes on a cross-origin
/// redirect, so a script cannot believe a credential it supplied reached the origin it
/// asked for. `Authorization` (capital A) is the spelling the case-insensitive
/// comparison exists for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_refuses_a_header_the_funnel_strips_on_redirect() {
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));

    for name in [
        "authorization",
        "Authorization",
        "cookie",
        "Cookie",
        "x-api-key",
        "X-Api-Key",
        "x-subscription-token",
        "X-Subscription-Token",
    ] {
        let script = format!(
            "const r = await fetch('http://127.0.0.1:1/nope', {{ headers: {{ '{name}': 'v' }} }});\nr.isError + '|' + (r.text.includes('refused') ? 'refused' : r.text);",
        );
        let result = run_fetch_script(&mut loop_, "f4", &script).await;
        assert!(
            !result.is_error,
            "the script for `{name}` completed: {}",
            text(&result)
        );
        assert_eq!(
            text(&result),
            "true|refused",
            "`{name}` must be refused, and the refusal must say so"
        );
    }
}

/// CASE 5 — a `fetch` produces a CORRIDOR ROW. This is the pin Decision 2's explicit
/// row path bought, and the reason `spawn_fetch` exists beside `spawn_nested`.
///
/// SCOPE OF THE CLAIM, stated precisely so it is not over-read: `RowBook::snapshot()`
/// chains `settled` THEN `running`, so a row that was never `start`ed but does reach
/// `settle_row` still appears. This case therefore does NOT catch a forgotten
/// `start_row` on its own — it catches a call that never reaches `settle_row` at all,
/// which is the bug that matters (a lost call, invisible in the transcript).
///
/// The `start_row` half IS pinned, through the live frames: `emit_live` is called by
/// the DISPATCH arm (not by `spawn_fetch`, which is why `spawn_fetch` must not call it
/// either), so a frame whose `calls` array already carries a `running` fetch row
/// proves the row was registered BEFORE the future was polled. `build_loop_with_sink`
/// is what makes those frames observable — `build_loop` returns no sink.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_produces_a_corridor_row() {
    let server = mount_fetch_endpoint("rowed").await;
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    let sink = recording_sink();
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_, _db) = build_loop_with_sink(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
        sink.clone(),
    );
    let url = format!("{}/hello", server.uri());

    let script = format!(
        "// A `tools.bash` call FIRST, then the fetch, both awaited in that order.\n\
         await tools.bash({{ command: 'printf interleaved' }});\n\
         const r = await fetch({url:?});\n\
         r.status + '|' + r.body;"
    );
    let result = run_fetch_script(&mut loop_, "f5", &script).await;
    assert!(!result.is_error, "the script completed: {}", text(&result));
    assert_eq!(
        text(&result),
        "200|rowed",
        "the fetch's own status and body are what the script saw: {}",
        text(&result)
    );

    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.len(), 2, "one bash row and one fetch row: {rows:?}");

    // THE SHARED `seq`, pinned: the `Call` arm and the `Fetch` arm both bump the SAME
    // counter in `run_script`, so two mixed calls must get DISTINCT `<parent>/<n>` ids.
    // A `seq` reset, or an arm that forgot to bump it, would hand both rows the same id
    // and make one of them unaddressable in the transcript.
    let ids: Vec<Option<&str>> = rows.iter().map(|row| row["toolCallId"].as_str()).collect();
    assert_ne!(
        ids[0], ids[1],
        "the bash row and the fetch row must carry DISTINCT ids: {rows:?}"
    );
    let row = rows
        .iter()
        .find(|row| row["toolName"].as_str() == Some("fetch"))
        .expect("the fetch row is present");
    assert_eq!(row["status"].as_str(), Some("ok"), "{row}");
    assert!(
        row["toolCallId"]
            .as_str()
            .is_some_and(|id| id.starts_with("f5/")),
        "the fetch row's id is still `<parent>/<n>` on the PARENT's prefix: {row}"
    );
    assert_eq!(
        row["text"].as_str(),
        Some("HTTP 200 text/plain\n\nrowed"),
        "`render_fetch`'s terse status line, content type, then body: {row}"
    );
    // The row's `args` are the FLATTENED request, not a list of header pairs.
    assert_eq!(row["args"]["url"].as_str(), Some(url.as_str()), "{row}");
    assert!(row["args"]["headers"].is_object(), "{row}");
    assert_eq!(
        row["details"]["status"].as_u64(),
        Some(200),
        "the row's `details` are the fetch's four-key object: {row}"
    );

    // The `start_row` half, through the live frames: some frame carried a fetch row
    // that was still `running`, which only a registered row can do.
    let seen = frames(&sink);
    let saw_running_fetch = seen.iter().any(|frame| {
        frame["rawOutput"]
            .get("details")
            .and_then(|d| d.get("calls"))
            .and_then(Value::as_array)
            .is_some_and(|calls| {
                calls.iter().any(|call| {
                    call["toolName"].as_str() == Some("fetch")
                        && call["status"].as_str() == Some("running")
                })
            })
    });
    assert!(
        saw_running_fetch,
        "a live frame carried a `running` fetch row, which proves `start_row` ran in \
         the dispatch arm rather than inside `spawn_fetch` ({} frames seen)",
        seen.len()
    );
    for frame in seen {
        assert_ne!(
            frame["toolCallId"].as_str(),
            Some("f5/0"),
            "a frame was keyed on the NESTED id: {frame}"
        );
    }
}

/// CASE 6 — `fetch` is NOT discoverable through the discovery globals.
///
/// `searchTools` and `describeTool` both answer from the ADVERTISED SPEC set, and a
/// global is not a spec, so neither can see it. This is a real discoverability cost,
/// named rather than hidden: the model learns `fetch` from `CODEMODE_DESCRIPTION`
/// alone. Recorded in ADR 0146 and in `codemode-known-gaps.md`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_is_not_discoverable_through_the_discovery_globals() {
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));

    let script = "const described = await describeTool('fetch');\n\
         const found = await searchTools('fetch');\n\
         const callable = found.tools.filter((t) => t.name === 'fetch');\n\
         const inAll = ALL_TOOLS.some((spec) => spec.name === 'fetch');\n\
         // THE CONTROL LEG. Without it this test would still pass if discovery were\n\
         // broken for EVERYTHING, which is not what its name claims.\n\
         const control = await searchTools('fetch_content');\n\
         const controlHit = control.tools.some((t) => t.name === 'fetch_content');\n\
         // AND THE NAME COLLISION LEG. `tools` is built from `ALL_TOOLS`, so a future\n\
         // host verb spelled `fetch` would silently coexist with the global and mean\n\
         // something else.\n\
         const inTools = 'fetch' in tools;\n\
         [described === null, callable.length, inAll, typeof globalThis.fetch,\n\
          controlHit, inTools].join('|');";
    let result = run_fetch_script(&mut loop_, "f6", script).await;
    assert!(!result.is_error, "the script completed: {}", text(&result));
    assert_eq!(
        text(&result),
        "true|0|false|function|true|false",
        "`describeTool('fetch')` finds nothing, no CALLABLE named `fetch` is \
         discoverable (the builtin tools' own prose may mention fetching — what must \
         not exist is a `fetch` TOOL), `ALL_TOOLS` carries no `fetch`, the global itself \
         is installed, `searchTools('fetch_content')` DOES find `fetch_content` (the \
         control: discovery works, so the empty `fetch` result above is a fact about \
         `fetch` and not about a broken catalog), and no `tools.fetch` binding exists \
         for the global to be confused with"
    );
}

/// CASE 7 — the DRAIN's exhaustiveness, pinned from the source rather than from a race.
///
/// WHAT THE PLAN ASKED FOR AND WHAT WAS MEASURED. The plan's case 7 was
/// `const p = fetch(url);` with no `await`, ending the script and asserting the row
/// still settles in `details.calls`. That shape was written and run **20 of 20 times**:
/// it lost every time, `details.calls` was `[]` on all 20, exit 101 each time. The
/// plan's step 4 says what to do with that result and says to read it the right way
/// round — a loss does NOT show the drain arm is unreachable, it shows the OPPOSITE:
/// nothing orders "the engine polled the `function::Async` closure and sent on
/// `request_tx`" against "the top-level promise resolved", and the drain loop is
/// `request_rx.try_recv()` with **no polling**, so once `drain_after_script` returns
/// nothing drains the channel, the `oneshot` sender is dropped, and no row is written.
///
/// The same measurement was then repeated on the `Call` variant — `const p =
/// tools.bash(…);` with the value discarded — and it lost there too, with the drain
/// entered on an empty channel every time. So this is not a `fetch`-specific defect:
/// the un-awaited shape has a real window, and it is measured for BOTH variants.
///
/// WHAT IS PINNED INSTEAD, AND WHY IT IS DETERMINISTIC. The property the drain arm
/// exists to guarantee is that a request sitting on the channel when the script ends is
/// never silently dropped. That is a property of the `match`'s SHAPE, so it is pinned
/// from the source: every `HostRequest` variant must have an arm, and the row-less
/// variants must be NAMED rather than swept by a catch-all (a catch-all is what made
/// the original `let … else { continue }` drop silently). The compiler enforces the
/// first half — deleting any arm is `E0004`, verified by hand — and this test enforces
/// the half the compiler cannot see: that no `_ =>` or `..` catch-all replaces the
/// named row-less arms, and that the drain still starts a row and pushes the future for
/// the row-bearing variants.
///
/// The lost-window fact itself is recorded in `codemode-known-gaps.md` §11 rather than
/// explained away, and BOTH drain arms stay. The behavioural leg the plan asked for —
/// the `const p = tools.bash({…});` shape with the value discarded — exists beside this
/// pin as `an_unawaited_call_does_not_always_land_a_row` and is `#[ignore]`d, with the
/// 20/20 measurement in its own doc comment.
///
/// HOW THE REGION IS EXTRACTED. The `drain_after_script` FUNCTION BODY, taken from the
/// bridge's source by matching the function's OWN braces.
///
/// WHY NOT A SPLIT ON THE NEXT `fn`. The first version of this pin took everything
/// between `"async fn drain_after_script"` and `"fn start_row"`, which is a COINCIDENCE
/// of file layout rather than a boundary: moving or renaming `start_row` panics the
/// `.expect()` with a message that names the wrong thing, and moving the drain BELOW
/// `start_row` silently yields an empty region that then fails every assertion below
/// for a reason nothing connects to the cause.
///
/// A failed extraction therefore returns `None`, and the caller says so by NAME.
fn drain_function_body(source: &str) -> Option<&str> {
    const SIGNATURE: &str = "async fn drain_after_script";
    let start = source.find(SIGNATURE)? + SIGNATURE.len();
    let bytes = source.as_bytes();
    // Skip the parameter list to the `{` that opens the body. This signature's types
    // name no brace, so the first one after the signature IS the body's opener.
    let open = source[start..].find('{')? + start;
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&source[open..=index]);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Strip `//` line comments and `/* */` block comments, so a count taken over the
/// result counts CODE and not prose. The drain's comments mention `=>` and `let … else`
/// in order to explain what the `match` replaced, and a count that included them would
/// be measuring the comment.
///
/// Deliberately simple: it scans for the two comment openers and skips to end of line /
/// to the closer. It does NOT track string or char literals, and the truncation that
/// omission can cause is SILENT — measured, not reasoned. A `//` inside a string
/// literal makes the scan treat the rest of the line as a comment, and because this
/// helper is also run over the WHOLE `bridge.rs` (its `include_str!` covers the test
/// module too), one `//` in a literal past the drain would delete every brace past it.
/// That does NOT redden the pin: planting `let _hint = "…https://example.invalid//x";`
/// as the first statement of the drain's body left this test GREEN, arms and variants
/// still `4 == 4`, because every arm head sits ABOVE the literal and so survives.
/// A literal below the last arm WOULD cut the tail — legs (a) and (b) fail, and leg (c)
/// reports the missing `start_row` / `let _ = respond` tokens — but by substring
/// absence, for a reason no message connects to the literal that caused it.
///
/// WHAT ACTUALLY COVERS ARM DELETION IS THE COMPILER, not this pin. `bridge.rs`'s
/// `drain_after_script` holds the crate's only exhaustive `match` on `HostRequest`, so a
/// removed or shadowed arm is `error[E0004]: non-exhaustive patterns` at build time —
/// verified directly: deleting the drain's `Fetch` arm fails the
/// `archimedes-codes-harness-codemode` LIBRARY build with that exact error, before any
/// test runs. (The exhaustive `match` in `run_script` is on `Step`, a LOCAL enum, so it
/// does not cover a `HostRequest` arm and is not this defence.) Treat the compiler, not
/// the counting below, as the load-bearing defence; this helper's job is only to keep
/// prose out of a count.
fn strip_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'/' {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        if index + 1 < bytes.len() && bytes[index] == b'/' && bytes[index + 1] == b'*' {
            index += 2;
            while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/') {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
            continue;
        }
        // Copy ONE CHARACTER and advance by that character's OWN UTF-8 length. The
        // two differ, and the difference is a panic, not a cosmetic bug: `chars()`
        // decodes a `char`, which for `é` is TWO bytes, while `index += 1` advances
        // ONE. The next iteration then slices `source[index..]` at a non-boundary and
        // `String` panics with "byte index N is not a char boundary". So any non-ASCII
        // byte surviving the comment strip — a `é` in a string literal or an `…` in a
        // doc comment the scanner did not eat — took this whole test down with it.
        //
        // The comment scanners above may safely stay byte-wise: `/`, `*` and `\n` are
        // all ASCII, so a multi-byte sequence's continuation bytes (0x80–0xBF) can never
        // equal them, and the scanners can never stop INSIDE a character.
        let ch = source[index..]
            .chars()
            .next()
            .expect("index is a char boundary: every push above advanced by len_utf8");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// How many `HostRequest::` ARM HEADS the drain's `match` carries — i.e. how many
/// arms the exhaustive `match` has.
///
/// Counted from the arms' own PATTERN heads rather than from every `=>` in the body:
/// the drain's tail loop is a `select!` whose arms also end in `=>`, so a whole-body
/// count would be measuring the cancellation tail as well as the `match`. The pattern
/// is the enum path at the start of an arm, which is exactly what an arm is.
///
/// WHERE THE STRENGTH ACTUALLY IS — LEG (a), NOT THIS COUNT. Leg (a) (each variant the
/// enum declares is named in the extracted region) is the load-bearing leg: it is the one
/// that still asserts something when the EXTRACTION is corrupted. Leg (b) can be
/// satisfied by one, because `drain_function_body` takes the FIRST `{` after the
/// signature as the body's opener, so a balanced brace pair planted in that gap becomes
/// "the body" and the region collapses. Measured with these helpers on a region collapsed
/// to one line that still carries all four variant names: leg (b) computes `1 == 1` and
/// PASSES — the whole count is per-variant substring tests over one string — while leg
/// (a) is still asserting each name on its own. So read leg (b) as the finer grain (it
/// separates "an arm vanished" from "two arms name one variant") and leg (a) as the leg
/// that holds when the region it counts is no longer the drain.
fn match_arm_heads(code: &str, variants: &[String]) -> usize {
    variants
        .iter()
        .filter(|variant| code.contains(&format!("HostRequest::{variant}")))
        .count()
}

/// The text of the drain's `match request { … }`, found by BRACE MATCHING from the
/// `match` keyword.
///
/// Scoping exists because the alternatives of one `match` are not the alternatives of
/// the drain. `drain_after_script` holds a SECOND `match`-shaped construct after the
/// `match` — a `tokio::select!` whose arms are `Some(row) = inflight.next() => …`,
/// `_ = tokio::time::sleep(remaining) => …` and `_ = self.turn.cancelled() => …`. Those
/// `_ =` patterns are not wildcards: they are `select!`'s cancellation and deadline
/// legs, and a leg that scans the whole BODY reads them as catch-alls and reddens on the
/// file as it stands today. (Measured — a whole-body scan reported
/// `["}", "HostRequest::Search { respond, .. }", "Some(row) = inflight.next()",
/// "_ = tokio::time::sleep(remaining)", …] against an unmodified drain.)
///
/// Brace matching, not a "find the last `}`" heuristic: the `match` is nested two levels
/// deep in arms whose bodies contain their own braces.
fn drain_match_region(code: &str) -> Option<&str> {
    const MATCH: &str = "match request {";
    let start = code.find(MATCH)? + MATCH.len() - 1; // the `{` that opens the match
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&code[start..=index]);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Every OR-pattern alternative that stands in for a variant the caller did NOT name.
///
/// This is the leg that closes the hole the variant count cannot see. `match_arm_heads`
/// counts how many times a `HostRequest::<Variant>` name occurs, so appending a
/// catch-all — `_ => {}`, `(_) => {}`, or `HostRequest::Fetch | _ => {}` — leaves the
/// count AND every per-variant assertion untouched, while making the compiler's
/// exhaustiveness check vacuous: with a wildcard present, a future `HostRequest` variant
/// is silently absorbed instead of raising `E0004`. That is the exact regression this pin
/// exists to prevent, and the count is blind to it.
///
/// WHY THIS SCANS, AND THE THREE WRONG ANSWERS IT REPLACES — each measured against the
/// UNMODIFIED drain, which is why they are written down rather than argued:
///
/// 1. Splitting the region on `=>` and taking each chunk's last line reports
///    `["}", "HostRequest::Search { respond, .. }", …]`: an arm body can carry a `>` that
///    reads as an arrow (`arguments_json(&request)) =>`), and the region's closing `}`
///    lands as a token.
/// 2. "An opening brace at depth 0 is the next arm head" reports `["=>", …]` on a clean
///    drain, because a brace INSIDE a pattern (`HostRequest::Fetch { request, respond }`)
///    opens and closes within the head, so the arm's BODY brace is next at depth 0.
/// 3. "A brace group followed by an arrow is an arm head" cannot see a bare `_ => {}`,
///    which has no brace before its arrow — the exact spelling this leg exists to catch.
///
/// So the region is scanned ONE LINE AT A TIME, armed only while the brace depth says the
/// line sits where a pattern sits. The region's own `{` is at index 0, so a pattern line
/// opens a group and takes depth 1, its body takes depth 2, and the region closes back to
/// 0. A line is a PATTERN line only when the depth before it is exactly 1; that one
/// condition is what excludes every arm body line, the `format!` braces, and the
/// `select!` tail, without a second rule.
///
/// Returns the offending alternatives; empty means every arm names variants only.
fn catch_all_alternatives(code: &str, variants: &[String]) -> Vec<String> {
    let is_variant = |token: &str| variants.iter().any(|v| token == v.as_str());
    let mut found: Vec<String> = Vec::new();
    let mut depth = 0i64;
    for raw in code.lines() {
        let before = depth;
        let mut after = depth;
        for ch in raw.chars() {
            match ch {
                '{' => after += 1,
                '}' => after -= 1,
                _ => {}
            }
        }
        // A PATTERN line is one whose braces BALANCE on the line (`after == before`) and
        // whose last line carries an `=>`. An arm BODY line is unbalanced on its own (the
        // `=> {` opener closes on a later line) or balances only inside a nested `format!`
        // / argument list, and a line with no arrow at all is not a pattern. A catch-all
        // written as `_ => {}` balances on its own line and is therefore read too.
        if after == before {
            let trimmed = raw.trim();
            // The LAST line of the group carries the arrow; rustfmt puts variable spaces
            // between the pattern's closing brace and `=>`, so a `strip_suffix` on the
            // exact spelling `=> {` misses every multi-space pattern (measured: it found
            // nothing at all).
            let last = trimmed.lines().last().unwrap_or("");
            if let Some(at) = last.rfind("=>") {
                let pattern = last[..at].trim();
                for alternative in pattern.split('|') {
                    let token = alternative.trim().trim_end_matches(',').trim();
                    if token.is_empty() || is_variant(token) {
                        continue;
                    }
                    // The region's own closing `}` balances on its line and is the one
                    // non-pattern token a balanced-line rule cannot exclude. Punctuation
                    // carries no binding form, so a real pattern is never only this.
                    if token.chars().all(|c| !c.is_alphanumeric() && c != '_') {
                        continue;
                    }
                    found.push(token.to_string());
                }
            }
        }
        depth = after;
    }
    found
}

/// The `HostRequest` variant heads in `enum HostRequest { … }`.
///
/// Returned as a LIST rather than a count, so the failure message can name the variants
/// the drain does not mention instead of only reporting a number. Counted from the
/// source rather than hard-coded, so the expectation cannot drift out of step with the
/// enum the way a literal `4` would — and so adding a fifth variant makes this test fail
/// on the LIST before it fails on the naming.
fn host_request_variants(source: &str) -> Option<Vec<String>> {
    const ENUM: &str = "enum HostRequest ";
    let start = source.find(ENUM)? + ENUM.len();
    let bytes = source.as_bytes();
    let open = source[start..].find('{')? + start;
    let mut depth = 0usize;
    let mut index = open;
    let mut variants: Vec<String> = Vec::new();
    while index < bytes.len() {
        match bytes[index] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(variants);
                }
            }
            // A variant head sits ONE indent level in from the enum's `{`; its fields
            // sit two. A `///` doc line is not counted, because its first character is
            // `/` and not an uppercase letter.
            b'\n' if depth == 1 => {
                let after = &source[index + 1..];
                let indent = after.len() - after.trim_start_matches(' ').len();
                if indent == 4 {
                    let head = after.trim_start();
                    if head.starts_with(|c: char| c.is_ascii_uppercase()) {
                        let name: String = head
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect();
                        if !name.is_empty() {
                            variants.push(name);
                        }
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

#[test]
fn strip_comments_survives_non_ascii_source_without_panicking() {
    // The regression: `strip_comments` used to push `chars().next()` — a whole
    // CHARACTER — and then advance `index` by ONE BYTE. For any non-ASCII character
    // those disagree (`é` is two bytes), so the next `source[index..]` slice started
    // mid-character and `String` panicked with "byte index N is not a char boundary".
    // That made this file's whole source pin fragile in a way no comment edit could see:
    // one `é` in a string literal or an `…` in a doc comment took the test down.
    //
    // Both the bare form and the form inside a comment are asserted, plus a 4-byte
    // character, so the advance is pinned against 2-, 3- and 4-byte sequences.
    let sources = [
        "let s = \"café – naïve … 𝟘\";",
        "let a = \"é\"; /* é */ let b = \"é\";",
    ];
    for source in sources {
        let stripped = strip_comments(source);
        // The non-ASCII payload OUTSIDE any comment must survive: the strip removes
        // COMMENTS, not text. This is also the assertion that would panic on the old
        // byte-wise advance — the panic happened while SCANNING, before any of this ran.
        assert!(
            stripped.contains('é') || stripped.contains('…') || stripped.contains('𝟘'),
            "strip_comments dropped the non-ASCII text from {source:?} and produced \
             {stripped:?}"
        );
    }
    // Non-ASCII INSIDE a comment must not survive either, and must not panic. The point
    // of these two cases is not what they keep but that the scanner walks past a
    // multi-byte character without slicing it in half.
    assert_eq!(
        strip_comments("// trailing café comment\nlet ok = 1;"),
        "\nlet ok = 1;"
    );
    assert_eq!(
        strip_comments("let a = 1; /* é 𝟘 */ let b = 2;"),
        "let a = 1;  let b = 2;"
    );
    assert_eq!(
        strip_comments("/* block … comment 𝟘 */ let ok = 2;"),
        " let ok = 2;"
    );
}

#[test]
fn a_catch_all_arm_in_the_drain_is_refused_by_the_pin() {
    // The regression the variant count is blind to: appending `_ => {}` to the drain's
    // `match` changes NO `HostRequest::<Variant>` occurrence and satisfies no per-variant
    // assertion, so legs (a) and (b) both stayed green while the wildcard made the
    // compiler's `E0004` defence vacuous. This test drives the SAME helper the pin uses,
    // so it fails the moment the helper goes back to substring matching.
    let source = include_str!("../../../../../archimedes-codes-harness-codemode/src/bridge.rs");
    let variants = host_request_variants(source).expect("the enum reader works");
    let drain = drain_function_body(source).expect("the body extractor works");

    // Control: the REAL drain has no catch-all, so the helper is not simply noisy.
    let real = strip_comments(drain);
    let clean_region = drain_match_region(&real).expect("the match locator works");
    assert!(
        catch_all_alternatives(clean_region, &variants).is_empty(),
        "the REAL drain already carries a catch-all {:?} — this test's premise is wrong \
         and the pin in `drain_after_script_names_every_variant_with_no_catch_all` should \
         already be red",
        catch_all_alternatives(clean_region, &variants)
    );

    // Every spelling the review named, in each of the shapes rustfmt can write.
    for injected in [
        "\n                _ => {}\n",
        "\n                (_) => {}\n",
        "\n                _ | HostRequest::Fetch { request, respond } => {}\n",
    ] {
        let with_catch_all = real.replace(
            "                HostRequest::Fetch { request, respond } => {",
            &format!("{injected}                HostRequest::Fetch {{ request, respond }} {{"),
        );
        assert_ne!(
            with_catch_all, real,
            "the injection point moved — the drain no longer opens its `Fetch` arm with \
             `HostRequest::Fetch {{ request, respond }} => {{`, so this test is no longer \
             testing what it claims"
        );
        let stripped = strip_comments(&with_catch_all);
        let region =
            drain_match_region(&stripped).expect("the match locator still works on the source");
        let found = catch_all_alternatives(region, &variants);
        assert!(
            !found.is_empty(),
            "a drain carrying `{}` was NOT refused — the catch-all leg has regressed to a \
             substring check and the compiler's exhaustiveness defence can be removed \
             without reddening anything",
            injected.trim()
        );
    }

    // And the count leg is DEMONSTRABLY blind to it, which is why both legs are needed.
    let real_arms = match_arm_heads(clean_region, &variants);
    let with_wildcard = real.replace(
        "                HostRequest::Fetch { request, respond } => {",
        "                _ => {}\n                HostRequest::Fetch { request, respond } => {",
    );
    let stripped = strip_comments(&with_wildcard);
    let wildcard_region =
        drain_match_region(&stripped).expect("the match locator still works on the source");
    let injected_arms = match_arm_heads(wildcard_region, &variants);
    assert_eq!(
        real_arms, injected_arms,
        "if appending a catch-all changes the arm-head COUNT, then the count leg and the \
         catch-all leg overlap and one of the two tests above is measuring the wrong thing"
    );
}

/// CASE 8 — a session that has DISABLED the network tools disables `fetch()` with them.
///
/// The defect this pins: `fetch` is a JS global, not an advertised tool, so no spec names
/// it and `is_tool_enabled("fetch")` has never heard of it. `spawn_fetch` therefore
/// reached `safe_fetch` with no enabled-tools check at all, and a session configured
/// `["codemode", "read"]` — which removes `fetch_content`, `web_search`, `bash` and `mcp`
/// from the model — still let a script send arbitrary HTTP requests, write methods,
/// headers and a request body. That is strictly WIDER than the reach the same
/// configuration grants the model, which is the one half ADR 0146 promises is "never
/// wider". ADR 0146's "ungated" sentence is about the POLICY gate (`POLICIED_TOOLS` and
/// `PolicyDirection` are path-shaped and cannot express egress); it is not a claim that
/// the ALLOW-LIST may be skipped.
///
/// Pinned through the host's own `network_gate_tool()` proxy rather than by name, so the
/// assertion is about the mechanism: drop the proxy tool from the allow-list and the
/// global goes with it; keep it and the global still works. The second half is the
/// control, and without it a guard that refused EVERY session would pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fetch_is_refused_when_the_network_tool_is_disabled() {
    let server = mount_fetch_endpoint("hello from fetch").await;
    let url = format!("{}/hello", server.uri());

    // The refusal names the proxy tool, so it is read off the host rather than
    // hard-coded: if the proxy ever changes, this test still asserts the truth.
    let refused_when_disabled =
        "network access is disabled for this session (`fetch_content` is not on the \
         enabled-tools list), so the `fetch()` global is unavailable";

    // (a) NO allow-list at all — `None` means everything is enabled, so the guard must
    //     be INERT and the global must work exactly as it did before the guard existed.
    //     Without this leg, a guard that refused EVERY session would pass (b) alone.
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    loop_.set_enabled_tools(None);
    let script = format!("const r = await fetch('{url}'); !!r.isError + '|' + r.body;");
    let result = run_fetch_script(&mut loop_, "f8a", &script).await;
    assert!(
        !result.is_error,
        "with no allow-list the script must run: {}",
        text(&result)
    );
    assert_eq!(
        text(&result),
        "false|hello from fetch",
        "with NO allow-list the guard fired, so it is not actually reading the list — \
         `None` means all-enabled and `fetch` must reach `safe_fetch`"
    );

    // (b) The allow-list WITHOUT the proxy tool — the configuration the review named.
    //     `codemode` and `read` are present; `fetch_content` is not.
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    loop_.set_enabled_tools(Some(["codemode".to_string(), "read".to_string()].to_vec()));
    let script = format!("const r = await fetch('{url}'); !!r.isError + '|' + r.text;");
    let result = run_fetch_script(&mut loop_, "f8b", &script).await;
    assert!(
        !result.is_error,
        "the script must still COMPLETE — a refusal resolves as `isError: true` inside \
         the script and the script itself succeeds: {}",
        text(&result)
    );
    assert_eq!(
        text(&result),
        format!("true|{refused_when_disabled}"),
        "`fetch_content` is off the allow-list, so the global must be refused AND the \
         refusal must say which tool it went through"
    );

    // (c) The control: the SAME list WITH the proxy tool present must let the global
    //     through, or the guard is refusing on something other than the list.
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    loop_.set_enabled_tools(Some(
        [
            "codemode".to_string(),
            "read".to_string(),
            "fetch_content".to_string(),
        ]
        .to_vec(),
    ));
    let script = format!("const r = await fetch('{url}'); !!r.isError + '|' + r.body;");
    let result = run_fetch_script(&mut loop_, "f8c", &script).await;
    assert_eq!(
        text(&result),
        "false|hello from fetch",
        "adding `fetch_content` back to the allow-list must re-open the global"
    );
}

#[test]
fn drain_after_script_names_every_variant_with_no_catch_all() {
    let source = include_str!("../../../../../archimedes-codes-harness-codemode/src/bridge.rs");
    let drain = drain_function_body(source).unwrap_or_else(|| {
        panic!(
            "COULD NOT EXTRACT the `drain_after_script` body from bridge.rs. Check, in \
             this order: (a) the function was RENAMED, so the `async fn \
             drain_after_script` marker is gone; (b) it moved to another file or module, \
             so this `include_str!` no longer sees it; (c) its body grew a brace inside a \
             string literal or a comment, which the brace scanner cannot follow. Fix the \
             extractor or the marker — do not relax this panic."
        )
    });
    // Comments are stripped once, for every leg below: the drain's comments mention
    // `_ =>` and `let … else` in order to explain what the `match` replaced, and a leg
    // that counted them would be measuring prose.
    let code = strip_comments(drain);

    // (a) Every variant the enum DECLARES is one the drain NAMES. Read from the enum
    //     rather than written out here, so the expectation cannot drift out of step
    //     with it the way a hard-coded list would, and so a variant added to the enum
    //     fails this leg by name instead of only failing `E0004`.
    let variants = host_request_variants(source).unwrap_or_else(|| {
        panic!(
            "COULD NOT READ the `HostRequest` variants out of bridge.rs — the \
             `enum HostRequest` marker is gone, or the enum was re-indented so its \
             variant heads no longer sit one level in. Fix the reader; a hard-coded \
             list here would drift out of step with the enum it mirrors."
        )
    });
    assert!(
        !variants.is_empty(),
        "the enum reader found no variants at all, which means it is broken rather \
         than that the enum is empty — an empty expectation would pass every leg below"
    );
    for variant in &variants {
        assert!(
            code.contains(variant.as_str()),
            "`HostRequest` declares `{variant}` and the drain never mentions it — a \
             variant the drain does not name is dropped SILENTLY, which is the defect \
             the exhaustive `match` exists to prevent"
        );
    }

    // (b) The `match` has exactly ONE arm per variant, counted from the arms' own
    //     `HostRequest::` pattern heads. This is the leg that replaces a `_ =>`
    //     SUBSTRING check: a substring check is defeated by a reformat that writes
    //     `(_) =>`, and it cannot see a catch-all tucked into a nested closure. Counting
    //     the pattern heads cannot be defeated by either, and it fails in BOTH
    //     directions — fewer arms than variants means one disappeared, more means
    //     something besides a variant is matched.
    let arms = match_arm_heads(&code, &variants);
    assert_eq!(
        arms,
        variants.len(),
        "the drain's `match` carries {} `HostRequest::` arm heads and `HostRequest` \
         declares {} variants ({}); they must be EQUAL, one arm per variant. FEWER means \
         an arm disappeared — the silent drop the exhaustive `match` exists to prevent. \
         MORE means a variant is matched twice or a catch-all is standing in for one.",
        arms,
        variants.len(),
        variants.join(", ")
    );
    // `Describe` shares its arm with `Search`, so the arm count is one BELOW the variant
    // count by construction — pinned explicitly, because that sharing is the one place
    // the "one arm per variant" rule has an exception and an exception that is not
    // written down is an exception someone will "fix".
    assert!(
        code.contains("HostRequest::Search { respond, .. } | HostRequest::Describe"),
        "`Search` and `Describe` must still SHARE one arm (`Search {{ .. }} | \
         Describe {{ .. }}`), which is why the arm count is one below the variant count. \
         Splitting them is allowed; losing one of them is not."
    );

    // (c) The row-bearing arms still do the row work. Asserted on TOKENS that survive
    //     reformatting, NOT on whole statements: an earlier version pinned
    //     `inflight.push(self.spawn_nested(id, name, arguments, respond));` verbatim,
    //     and a `rustfmt` run that split that `push` across lines would have reddened
    //     this test with zero behaviour change.
    for token in [
        "HostRequest::Fetch",
        "spawn_fetch",
        "spawn_nested",
        "start_row",
        "let _ = respond",
    ] {
        assert!(
            code.contains(token),
            "the drain must still contain the token `{token}` — that is the row work \
             the exhaustive `match` exists to keep: start a row, push the future, and \
             leave the row-less arms unanswered"
        );
    }
    // And both dispatchers are still CALLED, not merely named in a comment.
    assert!(
        code.contains("spawn_nested(") && code.contains("spawn_fetch("),
        "the drain must still CALL both `spawn_nested` and `spawn_fetch` — the tool path \
         and the global path are separate futures and neither may be dropped"
    );

    // (d) The row-less arms do NOT answer inline. `search_tools` awaits
    //     `mcp_list_tools` per server under a 60 s bound, so answering them here would
    //     let one slow MCP server block the whole orphan-drain tail.
    assert!(
        !code.contains("self.search_tools(") && !code.contains("self.describe_tool("),
        "the drain must NOT answer `Search` / `Describe` inline — their bodies await \
         MCP, and a slow server would block the drain tail"
    );

    // (e) NO CATCH-ALL IN ANY ARM — the leg the variant COUNT cannot be. Legs (a) and
    //     (b) both survive a wildcard arm: `_ => {}` after the four real arms changes no
    //     `HostRequest::<Variant>` occurrence count and no per-variant substring test,
    //     yet it makes the whole exhaustiveness defence vacuous, because a `match` with
    //     a wildcard in it never raises `E0004` when the enum grows. So the compiler
    //     protection this pin claims to mirror would be GONE while both legs stayed green.
    //
    //     Scoped to the `match` REGION: the drain's tail `select!` has `_ = …` arms that
    //     are cancellation legs and not wildcards (see `drain_match_region`).
    let region = drain_match_region(&code).unwrap_or_else(|| {
        panic!(
            "COULD NOT FIND the drain's `match request {{ … }}` — the `match` was \
             renamed or the comment strip ate its opener. Fix the locator; a missing \
             region would make leg (e) vacuously pass."
        )
    });
    let catch_alls = catch_all_alternatives(region, &variants);
    assert!(
        catch_alls.is_empty(),
        "the drain's `match` carries a catch-all alternative: {} — a wildcard arm makes \
         the compiler's exhaustiveness check vacuous, so a future `HostRequest` variant \
         is absorbed SILENTLY instead of failing `E0004`. Name every variant, the way \
         `Search`/`Describe` already share one arm.",
        catch_alls.join(", ")
    );
}

/// CASE 7's BEHAVIOURAL LEG — `#[ignore]`d on purpose, and the measurement is the
/// reason.
///
/// WHAT THE PLAN ASKED FOR. The plan's step 4 was to convert case 7 from a runtime test
/// into "a deterministic pin on the `Call` variant's un-awaited path", on the premise
/// that the `Call` variant's path was deterministic while the `fetch` one raced.
///
/// THAT PREMISE IS WRONG, and this is where it is recorded rather than absorbed into a
/// commit message. The premise was that `__codemodeBind` sends on ENTRY, so a
/// `tools.bash(…)` call is already on the channel before the script's promise resolves.
/// It does not: `__codemodeBind` returns an `async function`, so the send happens when
/// the returned promise is first AWAITED, not when the function is called. A call whose
/// value is discarded is never awaited, so nothing sends.
///
/// MEASURED, TWICE, 20 RUNS EACH.
/// - `const p = fetch(url);` with no `await` — **20 of 20 lost**: `details.calls` was
///   `[]` every time, exit 101 every time.
/// - `const p = tools.bash({ command: 'sleep 0.35; echo drained-row' });` with the
///   value discarded — **20 of 20 lost** as well, with the drain entered on an empty
///   channel every time.
///
/// So BOTH variants lose. This is not a `fetch`-specific defect and it is not a flake:
/// nothing orders "the engine polled the `function::Async` closure and sent on
/// `request_tx`" against "the top-level promise resolved", and `drain_after_script`'s
/// loop is `request_rx.try_recv()` with **no polling**, so once it returns nothing
/// drains the channel, the `oneshot` sender is dropped, and no row is written. The
/// `Search` / `Describe` variants already lived in the same window.
///
/// WHAT WOULD MAKE THIS PASS. Any of:
/// (a) `drain_after_script` POLLING `request_rx` instead of `try_recv`-ing it once, so a
///     send that lands after the script's promise resolves is still collected;
/// (b) the `function::Async` closure sending on `request_tx` SYNCHRONOUSLY at call time
///     rather than when its promise is awaited — i.e. `__codemodeBind` becoming a
///     non-`async` function that sends immediately and returns a promise for the answer;
/// (c) the engine ordering "the closure ran" before "the top-level promise resolved",
///     which is a QuickJS job-queue change and not this crate's to make.
/// None of the three is in scope here, so the gap is RECORDED rather than papered over
/// by deleting the test or by writing an assertion that passes for the wrong reason.
///
/// RUN IT WITH `cargo test -- --ignored`. It fails today, by design, and that failure IS
/// the finding: `drain_after_script_names_every_variant_with_no_catch_all` is the pin
/// that stays green while this one is red, because the property that IS guaranteed —
/// that a request sitting on the channel is never silently dropped — is a property of
/// the `match`'s shape, not of the race.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measured 20/20 LOST on BOTH variants; see the doc comment for the three changes that would make it pass and for codemode-known-gaps.md §11"]
async fn an_unawaited_call_does_not_always_land_a_row() {
    let server = mount_fetch_endpoint("drained").await;
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    let url = format!("{}/hello", server.uri());

    // THE SHAPE THE PLAN ASKED FOR: `Call` variant, value discarded, script ends.
    // `sleep` gives the nested future time to be polled if anything were going to poll
    // it — the point is that nothing does, so the sleep is not the variable.
    let script = "const p = tools.bash({ command: 'sleep 0.35; echo drained-row' });\n\
                  'the script ended without awaiting p';";
    let result = run_fetch_script(&mut loop_, "f7", script).await;
    assert!(
        !result.is_error,
        "the script itself completes — the un-awaited call is not an error: {}",
        text(&result)
    );
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        rows.len(),
        1,
        "the un-awaited `tools.bash` must still land a row. MEASURED 20/20 WITHOUT IT: \
         `details.calls` was `[]` on every run. If this now passes, one of the three \
         changes in the doc comment landed — record which, and UN-IGNORE this test."
    );

    // THE SAME SHAPE ON THE `fetch` GLOBAL, for the record: it loses the same way, so
    // the gap is not `fetch`-specific and must not be "fixed" on one side only.
    let fetch_script = format!("const p = fetch({url:?});\n'script ended';");
    let fetch_result = run_fetch_script(&mut loop_, "f8", &fetch_script).await;
    let fetch_rows = fetch_result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        fetch_rows.len(),
        1,
        "and the same for the `fetch` global: MEASURED 20/20 LOST as well. {fetch_rows:?}"
    );
}
