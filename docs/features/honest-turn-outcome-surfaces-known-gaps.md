---
status: live
last-verified: 2026-11-19
verified-by: >-
  Folded from `docs/roadmap/honest-turn-outcome-surfaces.md` and its `-follow-ups.md` (both gitignored,
  neither ever committed — this file is the follow-ups' only durable copy; the plan survives separately as
  a Task-card `plan` artifact on card `tsk_076eb5dd-4ed8-45e7-91ba-1747092deb7d`) at the close of the run
  that shipped engine PR archimedes-codes/fulcrum#33 (`f5cae54`, tag `v0.5.0`, commit `3d7dfb6`, published
  to crates.io) and desktop PR #210 (`1849e53b`, `fulcrum-harness = "0.5.0"`).
  Every claim below was re-measured on the shipped trees, not copied from the plan. Engine at `v0.5.0`:
  `cargo test` **1803 passed / 0 failed / 3 ignored** (baseline before the change was 1603 / 0), clippy
  `--all-targets -- -D warnings` 0 warnings, `cargo fmt --all -- --check` clean, `check-versions.sh`
  agreeing, `PROTOCOL_VERSION` still 1, CI green on ubuntu/windows/macos, and the published `.crate`
  verified by extracting it OUTSIDE any repo (`/home/daniel/publish-verify`, confirmed
  `fatal: not a git repository`) → **1616 passed / 0 failed** (lib 1610 + 6 across five further suites),
  with the shipped manifest carrying no `[workspace]`/`members` and no `fn system_chunk`, and 2 `notice_id`s.
  Desktop at #210: `cargo test` 40 suites ok, `cargo clippy --all-targets` 0 warnings, fmt clean,
  `pnpm test` **189 files / 4606 passed / 1 skipped** (baseline 4603 + 3 new), `pnpm build` clean, CI green
  on ubuntu/windows/macos, `check-file-size.sh` pass (312 files, largest `db.rs` 2154).
  Two findings that changed the ship came from a pre-publish review and BOTH were re-derived before acting:
  the semver level (the reviewer was right, the orchestrator's patch claim was wrong) and a test name the
  orchestrator supplied that does not exist (the implementer was right, the brief was wrong — the real pin
  is `a_later_overflow_in_the_same_turn_gets_its_own_compact_and_retry`).
---

# Honest turn-outcome surfaces — known gaps

Accepted, unfixed defects and deliberately-unbuilt scope in the line of work that makes a **turn's
outcome** readable: the `{stamp}:notice:N` id family that stops harness one-liners welding into one
bubble, the emission order that keeps the truncation notice the newest display row of its turn, and the
`end_turn` whitelist behind the OS alert. Card `tsk_076eb5dd`, issue #190.

## 1. What shipped, so the gaps below have a floor

- **`{stamp}:notice:N`** — one shared counter (`TurnState::notice_seq` + `notice_id()`) for every harness
  one-liner: `auto_retry_start`, BOTH arms of `auto_retry_end`, and `extension_error`. One counter rather
  than one per arm, because the pair that must never weld is `Retrying (attempt N/M…)` followed by
  `Retry failed`, and those come from two different arms. `system_chunk` was **deleted**, so no writer of
  `{stamp}:system` remains. Measured before the fix: **103 of 104** real `:system` rows carried ≥2 welded
  one-liners (`"Retrying (attempt 2/5…)Retry succeededRetrying (attempt 3/5…)…Retry failed"`), because
  same-`messageId` `agent_message_chunk`s are appended with **no separator**.
- **`is_bookkeeping_message_id` is now `system / retract / truncate / cap / notice`.** `notice` had to
  arrive in the same commit as the id family: its only production consumer is
  `SubagentCapture::observe_sink_frame`, which skips a delta *and* refuses to set `last_message_id`, and
  `captured_text()` returns the text of `last_message_id` — an unregistered family would hand
  `"Retrying (attempt 2/5…)"` to a parent as its child's entire answer. `system` is **deliberately kept**
  although nothing writes it: rows older Workers wrote are on disk, and a peer on an older crate can still
  send the key. Pinned by `a_notice_line_is_not_captured_as_child_output`, which feeds the **stamped**
  family — the pre-existing guard hand-wrote `"system"` and would have kept passing while production broke.
- **`turn_truncated` emits after the retired-report `auto_retry_end`**, still before `turn_end` /
  `agent_settled`. See §2.
- **`retry.rs` docblocks corrected** — see §3.
- **The alert is an `end_turn` whitelist**, not a `!== "cancelled"` blacklist, so a `max_tokens` or
  `max_turn_requests` turn no longer announces itself as "finished — waiting for you". Landed separately
  under issue #193; this run verified it rather than building it.
- **The nameless tool-call drop is logged** in all three wires via `tool_call_dropped_with_no_name()`, with
  `a_healthy_tool_call_turn_records_no_drop_line` guarding the Responses `done` de-dup arm from being
  instrumented. Also already landed; verified here.

## 2. The positional footer read — the one way this can be shipped wrong

`dispositionFromRows` reads the disposition off the page's **last row only**. That was safe *because* an
`auto_retry_end` one-liner was an UPSERT on `{stamp}:system`, and `ON CONFLICT … DO UPDATE` sets
`payload_json`/`created_at` but **never `id`** — so a re-written older row never outranked the notice.

Giving the retry lines fresh ids turns them into **INSERTs**, which would outrank the notice and make the
truncated-turn footer silently disappear after a restart — on exactly the sessions most likely to be
truncated. The fix was to reorder the emit, not to widen the read: the four suppression pins
(`looks ONLY at the last row…`, `suppresses when a NEW row is inserted after the notice`, `reads the LAST
element by position, not the highest id`, `reads a re-written (upserted) older tool row as NO suppression`)
forbid the scan-back, and its docblock says so.

**The gap: nothing mechanically links the two repos.** The engine pins the order by display-row position
(`a_truncated_turn_emits_the_notice_after_the_retry_close_and_before_the_settle`, which asserts on
`MemoryStore::display_rows()` rather than on event kinds, because an event-kind assert is a *proxy* — it
stayed green when a synthetic post-notice one-liner was injected). The desktop pins the consequence. **A
reorder in fulcrum's `harness/loop/turn.rs` still reddens nothing in this repo.** The desktop test writes
the reordered arm explicitly (same two rows, one-liner last, must read as *no* disposition) and names the
engine file in its comment. That is documentation, not a guard. A cross-repo pin is the real fix and nobody
has built one.

**If §2's engine half is ever reverted or reordered without the desktop pin, neither repo's suite reddens.**

## 3. `turn_capped` does not retire a pending retry report

`retire_pending_report()` has exactly **TWO** production call sites at HEAD — both named
`handle_truncated_turn`, one per loop: `crates/archimedes-codes-harness-core/src/harness/agent_loop.rs`
(the CORE `CoreAgentLoop`) and `crates/archimedes-codes-harness-worker/src/harness/loop/turn.rs` (the
Worker's). Measured with `grep -rn retire_pending_report --include=*.rs crates/`: **11 hits**, of which
exactly TWO are calls — `agent_loop.rs` and `turn.rs`, both `self.retry.retire_pending_report()` inside
`handle_truncated_turn` — and the other NINE are the `pub fn` definition; `retry.rs`'s inline
`#[cfg(test)]` test (ONE test fn, THREE calls); TWO doc comments (`retry.rs`'s `pub fn` docblock and the
test fn's docblock); and FOUR comment mentions in `turn_lifecycle.rs` / `turn.rs`. The seventh call is the one
`retry.rs`'s inline test makes at the START of its body (the "no retry, nothing to retire" arm); the
other six are its two positive assertions and the second, retired-once assertion. Nothing else calls it.
(The earlier "exactly one production call site" was FALSE — it counted one loop.) **The turn-cap route has
no such call in EITHER loop**, not just the one this section used to name: the CORE cap guard in
`agent_loop.rs`'s `handle_turn` (`state.identical_refusal_runs >= MAX_IDENTICAL_REFUSAL_RUNS` →
`self.emit(RpcEvent::turn_capped)` → `settle_error`) and the Worker's identical guard in `loop.rs` both
reach `settle_error` with no retire, so a turn that retried and then hit its own turn bound leaves the
report outstanding **within that prompt**. What that used to mean for the **next** prompt no longer holds:
`RetryPolicy::reset_for_prompt` runs at the top of `begin_turn` in both loops (§4), so the next prompt's
`note_success()` can no longer inherit the outstanding report and emit a stale
`auto_retry_end { success: true }` — the cross-prompt success is prevented by the per-prompt reset. What
remains open is narrower: the cap route ITSELF still does not call `retire_pending_report`, in either
loop, so the pending report is never closed by the cap route's own settle. Any same-prompt
dangling-notice concern stays a separate accepted gap.

Left deliberately, and RECORDED HERE rather than in the code: `retire_pending_report()` is still called
from exactly those **two** production sites, and this branch deliberately did not widen it. The cancel
settles and the mid-stream-error settle reach the same pending-report state and are deliberately out of
scope. That used to
be declared in `retire_pending_report`'s own docblock as a "SCOPE, deliberately narrow" paragraph; the
branch DELETED that paragraph, and its corrected docblock now reads close to the opposite of a
narrow-scope claim — it argues the retire is still load-bearing precisely for the CLOSE FRAME its caller
emits. Restoring the deleted paragraph would put the accepted-gap text back into a docblock that is arguing
for the fix, so this file is the single home for the gap. The fix is one
`if let Some(attempt) = …` in the cap guard, but it changes an event stream existing tests
pin. **Note the severity moved:** since §1, that stale success line lands on its own `{stamp}:notice:N` id,
so it is now a separate visible bubble rather than text welded onto a neighbour — the unwelding made it
more visible, not more common.

## 4. The retry budget is per prompt (fixed); the ceiling is pinned

`attempt` still moves only by `+= 1` in `next_retry_delay` and `.max(1)` in `note_success` and at the top of
`call_with_retry`, but there is now a reset at the turn boundary: `RetryPolicy::reset_for_prompt()` is
called at the top of `begin_turn` in **both** loops (the worker's and the core `CoreAgentLoop`'s), so the
budget's lifetime is ONE PROMPT. Every model round INSIDE a prompt — the transport-error ladder, the
mid-stream-error route, the emptiness route — keeps sharing the ONE counter, while each new prompt starts
with `attempt = 0` and `reported = false` (the configured `max_attempts` and `base_delay` are untouched).
The per-prompt contract is pinned by `a_later_prompt_retries_with_a_fresh_budget_after_an_exhausted_one`
(`crates/archimedes-codes-harness-core/tests/retry_budget.rs`, through the public builder + direct
`handle_prompt` calls), by `reset_for_prompt_clears_attempt_and_reported` in `retry.rs`, and by the two
WORKER tests that pin the loop's own hook — `an_exhausted_budget_in_one_prompt_does_not_starve_the_next_prompt`
and `a_clean_prompt_does_not_report_a_previous_prompts_pending_retry` (both in
`crates/archimedes-codes-harness-worker/src/harness/loop/tests/retry_budget.rs`); this section's
earlier claim — four retries for the **Worker's** life, shared with the transport-error ladder — is stale.
- **Which test catches which half — a measured coverage asymmetry, and the part a future editor needs.**
  The `attempt` half and the `reported` half are pinned by DIFFERENT tests, and neither is covered by every
  mutation. Measured on 2026-12-18 by deleting ONE statement at a time from `reset_for_prompt` and
  re-running, restoring between runs (`git status --short` clean each time):
  - **The `attempt` half — the reviewer is right, and the earlier "only the CORE integration test
    discriminates it" superlative was FALSE and is dropped.** Deleting ONLY `self.attempt = 0;` reddens
    FIVE tests across two crates: `a_later_prompt_retries_with_a_fresh_budget_after_an_exhausted_one`
    (CORE, `tests/retry_budget.rs`), `an_exhausted_budget_in_one_prompt_does_not_starve_the_next_prompt`
    and `a_clean_prompt_does_not_report_a_previous_prompts_pending_retry` (both WORKER,
    `src/harness/loop/tests/retry_budget.rs`), plus `reset_for_prompt_clears_attempt_and_reported`
    (`retry.rs`'s inline test) and `a_truncated_turn_does_not_leave_a_retry_report_for_the_next_prompt_to_call_success`
    (WORKER, `turn_lifecycle.rs`). The mechanism the reviewer named is confirmed: with `max_attempts = 2`
    and no reset, prompt 2 enters at `attempt == 2`, `next_retry_delay()` returns `None`, and the worker
    test's `calls == 4` assert fails with `left: 3` and its event list already carrying
    `auto_retry_end` / `turn_failed` before any retry frame.
  - **The `reported` half — the inverse, and it is the sharper fact, and NON-blocking:** deleting the
    `self.reported = false;` clear is behaviourally SUBSUMED by the `self.attempt = 0;` reset sitting
    next to it in the same method — walk the three post-reset paths and no loop-level test can observe
    the missing clear: prompt 2 succeeding first reaches `note_success`, whose `attempt.max(1)` yields
    `1` (not `> 1`), so it returns `None` and emits nothing whether or not `reported` was cleared;
    prompt 2 erroring retryably goes through `next_retry_delay`, which sets `reported = false` itself
    before `attempt` can reach 2 (and `note_success` / `retire_pending_report` both gate on
    `attempt > 1`, which no stale `reported` can matter to); and the exhausted arm emits
    `success: false` regardless of the flag. Deleting ONLY `self.reported = false;`
    reddens EXACTLY ONE test: `reset_for_prompt_clears_attempt_and_reported`. Both `retry_budget` suites stay
    **GREEN** (CORE 1 passed; WORKER 4 passed) and WORKER `turn_lifecycle` stays green at 49 passed. So no
    behavioural test in either repo observes the `reported` clear — the only thing watching it is an inline
    test that calls the METHOD directly, and therefore cannot see a missing CALL SITE either.
  - **The `begin_turn` hook is watched by the WORKER suite and NOT by the CORE suite.** Deleting only the
    `self.retry.reset_for_prompt();` line from the WORKER's `begin_turn` leaves
    `cargo test -p archimedes-codes-harness-core --test retry_budget` GREEN (1 passed) — that suite drives
    the CORE loop and so cannot see the worker's hook at all — while both WORKER `retry_budget` tests go RED.
    The core loop's OWN hook is pinned by the CORE integration test: deleting the
    `self.retry.reset_for_prompt();` line from the CORE `begin_turn` (in
    `agent_loop.rs`) reddens it. So the right
    sentence runs the other way from the one this section used to carry: it is the CORE integration suite
    that does NOT notice the **worker's** hook going missing, and the worker tests do notice their own.

- **The per-prompt CEILING is still pinned separately:** `an_empty_turn_shares_the_retry_budget_with_the_ladder`
  calls `handle_prompt` **once**, so it pins the per-prompt ceiling and cannot distinguish that from a
  per-prompt reset — the reset itself is what the new integration test pins.
- **A truncated turn is never re-issued either, but for an unrelated reason**: `handle_truncated_turn`
  returns `TurnFlow::Return` unconditionally and never reaches `next_retry_delay` (ADR 0108 Decision 1).
  Do not attribute that to budget exhaustion.
- **The budget governs only RETRIED calls.** A compaction summary calls `ctx.provider.complete` directly
  and bypasses `call_with_retry` entirely, so a prompt's *total* provider-call count can exceed
  `max_attempts` — pinned at **6 calls with `max_attempts = 5`** by
  `a_later_overflow_in_the_same_turn_gets_its_own_compact_and_retry`.
- `turn.rs`'s "no second counter exists for a reason" is **TRUE** and must not be "fixed" alongside the
  sentences above; it reads like the same error and is not.

## 5. Other accepted gaps

1. **The `terminated` gate swallows the Responses drop log.** `response.incomplete` sets
   `terminated = true` **before** `Done(Length)`, so the stream-end `flush_tool_calls` never runs on an
   `incomplete` + partially-streamed `function_call`, and a log inside it cannot cover that route. Not
   restructured: issue #193 exists to establish which OpenAI-shaped wire is live first.
2. **`end_turn` is invented on IPC failure.** `useChatPromptDispatch`, `usePromptQueueFlusher` and
   `taskLaunch` each write `turnCompleted(id, "end_turn")` in a `catch`, so a rejected send claims a normal
   finish. The whitelist cannot catch it — the value genuinely *is* `end_turn`. It needs those three call
   sites to stop inventing a reason.
3. **No end-to-end proof from a live provider to the footer.** The proof is the router unit test plus the
   pins in §2.
4. **`max_turn_requests` has no *round* construction site any more, and its one producer is live.**
   The engine's per-prompt round bound was deleted in `fulcrum-harness 0.5.1` (ADR 0116); the sole
   producer of `turn_capped` is now the identical-refusal run, which the desktop maps in
   `router.rs::resolve_turn`. So the `attention.ts` `=== "end_turn"` whitelist is **load-bearing**, not
   free: it is the only thing between a refusal-capped turn and a "finished — waiting for you"
   announcement. An earlier version of this gap said the value had *zero* Rust construction sites and
   that the whitelist therefore failed closed for free — that was already false (the router is its
   first construction site) and is doubly false now.
5. **`auto_retry_end`'s `final_error` is write-only in both repos** — 0 readers in `src/`, and `normalize`'s
   `{ success, .. }` arm discards it before a frame is built. Surfacing the real retry reason needs a
   renderer decision.
6. **`unique_system_chunk` is now a misleading name** — its sibling `system_chunk` is deleted, so "unique"
   distinguishes it from nothing, and it is used only by the retraction line.
7. **`AgentLoop::text_acc` is never cleared.** One-liners used to share one key (one entry, one upserted
   row); each now mints a unique id, so entries and rows grow with session length. The row growth is the
   intended unwelding; the `text_acc` growth is incidental.
8. **fulcrum's `normalize.rs` holds four subjects** — `TurnState` plus four id minters, the bookkeeping
   predicate, and two large inline test modules: 1,939 whole-file code lines but only **549 production**.
   Fulcrum has **no file-size ratchet**: `scripts/check-file-size.sh` exists only in this repo and its walk
   (`git ls-files -- src-tauri/src src-tauri/tests src`) never sees fulcrum's `src/`. A look-at signal, not
   a defect.

## 6. The word-set is hand-mirrored across repos and has already drifted

`is_bookkeeping_message_id`'s word list lives in the **engine** and is copied by hand into ADR 0049's
Consequences and its amendments. The 2026-11-15 amendment said `system / retract / truncate`; `cap` then
landed **with no amendment**, so that text was stale twice over before `notice` arrived. ADR 0049's
2026-11-19 amendment records the drift rather than tidying it away. **Do not trust what the ADR says the
set is** — run `grep -n 'field == "notice"' src/normalize.rs` in the fulcrum tree and read what the engine
does. No CI in either repo verifies this.

## 7. Semver: why a `pub` field forced a minor, twice now

`TurnState` is a plain `pub struct`, every field `pub`, **no `#[non_exhaustive]`**. Adding a field breaks
any consumer that builds it with a struct literal, which is breaking under 0.x semver. That no literal
construction exists today (`src-tauri/tests/normalize_display_db.rs` uses `TurnState::stamped(..)`) is
evidence about **one consumer**, not an API guarantee.

The load-bearing half is the pin range: the desktop declared `fulcrum-harness = "0.4.2"` = `^0.4.2`, so a
published `0.4.3` would sit **inside** that range and any re-resolve — a bare `cargo update`, a lock
refresh, a CI run whose lock stopped matching — could pull the changed crate in before this repo's
`normalize_display_db` update landed. `0.5.0` sits outside `^0.4.2`, so the desktop stayed on 0.4.2 until
PR #210 moved the pin deliberately. This is the same reasoning `fd4dd9c` recorded for the `ToolCtx` field;
the version number is doing compatibility work, not decoration.
