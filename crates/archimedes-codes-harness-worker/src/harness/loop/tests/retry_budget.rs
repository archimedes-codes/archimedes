//! Worker-level cross-prompt retry isolation (the `reset_for_prompt` hook,
//! `begin_turn` in `turn.rs`).
//!
//! The EXISTING lifecycle tests mostly call `handle_prompt` ONCE, so none of
//! them can see Worker-lifetime accounting: a budget or a pending report that
//! leaked from prompt 1 into prompt 2 was invisible to every single-prompt
//! assertion in `turn_lifecycle.rs`. These two tests drive TWO real prompts on
//! ONE loop and fail under the old cross-prompt accounting:
//!
//! * [`an_exhausted_budget_in_one_prompt_does_not_starve_the_next_prompt`] —
//!   prompt 1 spends a two-attempt budget entirely on empty turns; under the
//!   old loop-lifetime counter prompt 2 would have NOTHING left and could make
//!   only its initial call. With the per-prompt reset it gets a fresh budget
//!   and its retry settles.
//! * [`a_clean_prompt_does_not_report_a_previous_prompts_pending_retry`] —
//!   prompt 1 retires its own pending report through a non-retryable `Fatal`;
//!   prompt 2 is a clean one-call stop and must emit NO `auto_retry_end` at
//!   all. Under the old Worker-lifetime `reported` flag the stale pending
//!   state let prompt 2 announce `auto_retry_end { success: true }` for a
//!   retry it never ran.
//!
//! The WITHIN-prompt share of the budget is pinned by
//! `an_empty_turn_shares_the_retry_budget_with_the_ladder`
//! (`turn_lifecycle.rs`), and the core-policy unit tests
//! (`retry.rs::tests::reset_for_prompt_clears_attempt_and_reported`) pin the
//! reset itself — neither is duplicated here.
//!
//! The retry policy rides the test builders' own `retry:` argument (the same
//! injection mechanism every sibling in this directory uses — there is no
//! builder chain to configure), so `RetryPolicy::new_with(2, …)` below is the
//! real two-attempt budget the loop under test holds.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::support::*;
use crate::harness::provider::{FinishReason, ProviderError, ProviderEvent};
use crate::harness::retry::RetryPolicy;
use archimedes_codes_harness_core::events::RpcEvent;

/// A spent budget in prompt 1 must not starve prompt 2: the retry counter's
/// lifetime is ONE PROMPT (`RetryPolicy::reset_for_prompt` at `begin_turn`),
/// so a prompt AFTER an exhausted one still gets a fresh ladder.
///
/// THE VACUITY WITNESS is prompt 2's `auto_retry_start { attempt: 2 }`: under
/// the old Worker-lifetime accounting prompt 1's empty retry had spent the
/// whole two-attempt budget (`attempt == 2`), so prompt 2's next empty turn
/// would find `next_retry_delay() == None` and make only its INITIAL call —
/// the `attempt: 2` frame asserted below would then be unreachable, and so
/// would prompt 2's `auto_retry_end { success: true }`.
#[tokio::test]
async fn an_exhausted_budget_in_one_prompt_does_not_starve_the_next_prompt() {
    let (events_tx, mut events_rx) = mpsc::unbounded_channel();
    let (provider, calls) = ScriptedProvider::new(vec![
        // Prompt 1, initial call: the #64 empty turn — no text, no tool call.
        Some(vec![ProviderEvent::Done(FinishReason::Stop)]),
        // Prompt 1, retry: empty again — the budget's last attempt, spent.
        Some(vec![ProviderEvent::Done(FinishReason::Stop)]),
        // Prompt 2, initial call: empty once more.
        Some(vec![ProviderEvent::Done(FinishReason::Stop)]),
        // Prompt 2, retry: a real reply — this is what settles it.
        Some(vec![
            ProviderEvent::TextDelta("recovered".to_string()),
            ProviderEvent::Done(FinishReason::Stop),
        ]),
    ]);
    let (_space, mut loop_, _db) = build_loop_with_db(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        // TWO attempts: prompt 1's empty retry spends the budget ENTIRELY, so
        // only the per-prompt reset can leave anything for prompt 2.
        RetryPolicy::new_with(2, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
    );

    // ── Prompt 1: the empty turn takes the retry, the retry is empty again,
    // and the exhausted budget closes the ladder as a failure.
    loop_.handle_prompt(&text_prompt("hello")).await;
    let first: Vec<RpcEvent> = drain_events(&mut events_rx);
    let first_kinds: Vec<String> = first.iter().map(|e| e.kind().to_string()).collect();

    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "prompt 1 spends its whole two-attempt budget (the initial call + the \
         retry), got {first_kinds:?}"
    );
    assert!(
        first
            .iter()
            .any(|e| matches!(e, RpcEvent::auto_retry_start { attempt: 2, .. })),
        "prompt 1's empty turn retried on attempt 2, got {first_kinds:?}"
    );
    assert!(
        first.iter().any(|e| matches!(
            e,
            RpcEvent::auto_retry_end {
                success: false,
                ..
            }
        )),
        "prompt 1's exhausted budget fails LOUDLY, got {first_kinds:?}"
    );

    // ── Prompt 2 on the SAME loop: a fresh prompt, so a fresh budget.
    loop_.handle_prompt(&text_prompt("and now?")).await;
    let second: Vec<RpcEvent> = drain_events(&mut events_rx);
    let second_kinds: Vec<String> = second.iter().map(|e| e.kind().to_string()).collect();

    assert_eq!(
        calls.load(Ordering::SeqCst),
        4,
        "prompt 2 makes TWO more model calls (its initial call + its retry) — \
         the counter restarted at zero for this prompt instead of staying \
         spent at 2, got {second_kinds:?}"
    );
    assert!(
        second
            .iter()
            .any(|e| matches!(e, RpcEvent::auto_retry_start { attempt: 2, .. })),
        "prompt 2's empty turn got a FRESH retry at attempt 2 — under the old \
         loop-lifetime accounting the budget was already spent and this frame \
         would never fire, got {second_kinds:?}"
    );
    assert!(
        second.iter().any(|e| matches!(
            e,
            RpcEvent::auto_retry_end {
                success: true,
                attempt: 2,
                ..
            }
        )),
        "prompt 2's own retry SUCCEEDS and reports success for attempt 2, got \
         {second_kinds:?}"
    );
    assert!(
        !second.iter().any(|e| matches!(
            e,
            RpcEvent::auto_retry_end {
                success: false,
                ..
            }
        )),
        "prompt 2 emits no failure close of its own, got {second_kinds:?}"
    );
    assert!(
        second_kinds.iter().any(|k| k == "agent_settled"),
        "prompt 2 settles normally, got {second_kinds:?}"
    );
}

/// A clean prompt must not report an EARLIER prompt's pending retry as
/// successful. Prompt 1 here retries (empty turn, attempt 2) and then its
/// retry ends through the non-retryable `Fatal` route, which settles the turn
/// WITHOUT ever reaching `note_success()` — the retry report is still pending
/// when prompt 1 is over. Prompt 2 is a clean one-call stop: it has no retry
/// of its own, so it has no report to make and must emit NO `auto_retry_end`
/// at all.
///
/// THE VACUITY WITNESS is the `auto_retry_start` precondition plus the total
/// call count: the `success: true` frame the old Worker-lifetime `reported`
/// state let prompt 2 emit for prompt 1's retry required prompt 1 to HAVE
/// retried (the precondition below) and prompt 2 to reach `note_success()`
/// with the stale flag intact (the `auto_retry_end` absence below rules that
/// out).
#[tokio::test]
async fn a_clean_prompt_does_not_report_a_previous_prompts_pending_retry() {
    let (events_tx, mut events_rx) = mpsc::unbounded_channel();
    let (provider, calls) = ScriptedProvider::new(vec![
        // Prompt 1, initial call: the #64 empty turn — this is what leaves a
        // retry report pending.
        Some(vec![ProviderEvent::Done(FinishReason::Stop)]),
        // Prompt 1, retry: a non-retryable error ends the turn through the
        // model-error route — `note_success()` is never reached, so the
        // report the retry opened stays PENDING for prompt 2 to (not) inherit.
        Some(vec![ProviderEvent::Error(ProviderError::Fatal(
            "fatal".to_string(),
        ))]),
        // Prompt 2: a clean one-call reply — no retry of its own.
        Some(vec![
            ProviderEvent::TextDelta("clean".to_string()),
            ProviderEvent::Done(FinishReason::Stop),
        ]),
    ]);
    let (_space, mut loop_, _db) = build_loop_with_db(
        Box::new(provider),
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(2, Duration::from_millis(1)),
        vec![fake_model("m1")],
        None,
    );

    // ── Prompt 1: the empty turn retries; the retry dies on the fatal error.
    loop_.handle_prompt(&text_prompt("hello")).await;
    let first: Vec<RpcEvent> = drain_events(&mut events_rx);
    let first_kinds: Vec<String> = first.iter().map(|e| e.kind().to_string()).collect();

    assert!(
        first
            .iter()
            .any(|e| matches!(e, RpcEvent::auto_retry_start { attempt: 2, .. })),
        "precondition: prompt 1 DID retry (that is what leaves a pending \
         report for prompt 2), got {first_kinds:?}"
    );

    // ── Prompt 2: a clean stop with no retry of its own.
    loop_.handle_prompt(&text_prompt("and now?")).await;
    let second: Vec<RpcEvent> = drain_events(&mut events_rx);
    let second_kinds: Vec<String> = second.iter().map(|e| e.kind().to_string()).collect();

    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "prompt 1's two calls + prompt 2's single clean one — prompt 2 never \
         retried, got {second_kinds:?}"
    );
    assert!(
        !second.iter().any(|e| matches!(e, RpcEvent::auto_retry_end { .. })),
        "prompt 2 emits NO `auto_retry_end` at all: prompt 1's pending report \
         must not ride into this prompt. A `success: true` here is the old \
         pending `reported` state announcing \"Retry succeeded\" for a retry \
         prompt 1 never finished (and a `success: false` would be just as \
         wrong — prompt 2 opened no card of its own), got {second_kinds:?}"
    );
    assert!(
        second_kinds.iter().any(|k| k == "agent_settled"),
        "prompt 2 settles normally, got {second_kinds:?}"
    );
}