---
status: current
last-verified: 2026-12-14
verified-by: >-
  Six parallel researcher dispatches read the engine and desktop trees, and the empty-capture
  claim was then tested against the ONE real CI failure log still reachable from this host
  (`gh run view 43787599220 --log-failed`, run at head `74e38fa1`), plus a local full-binary
  run (`cargo test --test worker_e2e`, 14 passed, 36.59s). The provenance finding — that the
  failing run pinned `fulcrum-harness` 0.3.3, not 0.12.11 — was read out of `src-tauri/Cargo.toml`
  AT THAT SHA via the GitHub contents API, not inferred from `main`. Every engine citation is BY
  CONTENT (symbol + crate-relative path + test name), never by line number, per this repo's
  locate-by-content rule and ADR 0125's amended anchor rule, and never with a version number inside
  the sentence that names the symbol.
task: tsk_02da2b85-b867-4fba-92a9-105fb4ea0cdb
---

# The empty-capture trigger: what the failing artifact actually says

Card #116 was filed on a premise its own CORRECTION then overturned: that the flake's error string
proves nothing about which guard fired, so the mechanism is "the empty capture", and the trigger is
unexplained. **Both halves need revising, and the revision comes from an artifact nobody had read.**

This record supersedes nothing — `settled-with-no-output-two-guards-one-rule.md` stays `current` and
is right about everything it measured. What it did not have is the *version* the failing CI run
executed. That one fact reorganises the whole card.

## 1. The finding: every observation on this card ran against a tree with BOTH guards alive

The card's six dispatched angles all read `fulcrum-harness` **0.12.11** — the currently pinned
crate, the one PR #59's deletion shipped in. The failing run the card is *about* did not.

| Fact | How measured |
|---|---|
| The only still-reachable failing log is run `43787599220`, **macos-latest** leg | `gh run view 43787599220 --log-failed` → 351,966 bytes; the other three run IDs the registry cites return **0 bytes** (logs expired) |
| That run's head is `74e38fa1`, docs-only: one file, +158 lines | `gh api repos/archimedes-codes/archimedes/commits/74e38fa1…` → `files: ["docs/features/anthropic-output-ceiling-known-gaps.md"]`, `additions: 158` |
| **Its `src-tauri/Cargo.toml` pins `fulcrum-harness = "0.3.3"`** | GitHub contents API at that exact SHA — `fulcrum-harness = "0.3.3"`, line 121 |
| **Guard B was ALIVE in 0.3.3** | `grep -c "settled with no output"` in that version's `src/worker/core.rs` → **2**; its `Inbound::SubagentResult` arm reclassifies an effectively-empty `Completed` with **no tool-activity condition** |
| Guard A was present with the same string and the same condition | `settled_outcome`: `content_is_effectively_empty(&output) && !capture.saw_tool_activity()` |
| `captured_text()` was already last-message-id-only in 0.3.3 | read in that version's `src/worker/manager/subagent_flow.rs` |
| The retry ladder is identical in both versions | `DEFAULT_MAX_ATTEMPTS = 5`, `base_delay = 1s` in `src/harness/retry.rs` of **both** 0.3.3 and 0.12.11 |

So the flake's recorded observations were produced by a crate that still contains the guard the
previous card deleted. **PR #59's deletion is therefore not "unobservable from the desktop" for the
flake's own history — it is a change to the code that produced every observation on this card.**
What is still true, and is the previous card's point, is narrower: no *green* test in either repo can
demonstrate the deletion, because it only fires on an empty capture.

## 2. The chain: the failing run's OWN sibling assertion identifies the guard

The card's CORRECTION is right that the error string alone cannot tell you which guard fired. It was
never tested against **the assertion three lines earlier in the same test, in the same run** — which
can.

`the_definition_permission_deny_refuses_the_child_real_worker` asserts, in file order:

1. `assert_eq!(closed["status"], "completed", "a gate refusal is a tool RESULT the child recovers
   from, got {closed:?}")`
2. `assert!(!sub_is_error, "the dispatch Completed (the refusal is inside the capture), got
   {sub_result:?}")` ← **the one the registry records as failing**

The run's panic text is assertion (2)'s verbatim. **Assertion (1) therefore passed** — a test stops
at its first failed `assert!`, and (1) precedes (2).

Now the ordering that makes this decisive, read in 0.3.3's `subagent_flow.rs`:

- the `Race::Settled` arm computes `output = capture.captured_text()`, calls `settled_outcome`, and
  passes the resulting `outcome` to `finish_subagent`;
- `finish_subagent` emits `subagent-closed` with `"status": "completed"` or `"status": "failed"`
  **from that outcome**;
- only then does it call `sink.deliver(state, parent_session_id, wire, outcome)`;
- **guard B sits downstream of `deliver`**, in the parent's `Inbound::SubagentResult` arm.

Consequence: if guard A had returned `Failed`, `finish_subagent` would have emitted
`status: "failed"` and assertion (1) would have reddened **first**, with a different message.

| Observed | Implies |
|---|---|
| assertion (1) passed (`status == "completed"`) | guard A returned **`Completed`** — its tool-activity exemption fired, exactly as it must for a child that announced `bash` |
| assertion (2) failed with `isError: true` | the `Failed` was manufactured **after** the close event, downstream of `deliver` |
| both | **guard B fired.** The guard contradiction is the mechanism, measured from the artifact |

This is a stronger claim than "the string is ambiguous", and it is not a mutation and not a green
test — it is a reading of one real failure against the code that version executed. **VERIFIED FACT**
for the ordering and the emission sites; the conclusion is an **INFERENCE** that rests on assertion
(1) having passed, which the libtest ordering guarantees.

**One honest limit.** Assertion (1) passing is an inference from libtest's fail-fast behaviour, not a
printed line — CI shows the failure, not the passes in between. It is a sound inference (a
`assert_eq!` that fails aborts the test body), but it is an inference.

## 3. What the empty capture still is, and what is now refuted

Guard B explains the **mislabelling**. It does not explain why the capture was empty, and that half
of the card stands. Six angles enumerated it; four candidates die by code:

| Candidate | Verdict |
|---|---|
| `captured_text()` spans two message ids | **Refuted as an emptying path.** An empty-text final message never reaches the capture at all — `normalize`'s `message_start` arm returns `Vec::new()` and emits no frame — so `last_message_id` keeps the *previous* message and the capture is **stale-non-empty**, a different defect |
| `is_bookkeeping_message_id` drops a real answer | **REFUTED, twice over.** The predicate is **exact `:`-field equality**, not substring (the card's phrasing was wrong), and **no wire carries a `messageId`** — `ProviderEvent` and `RpcEvent` have no id variant; every id is minted by `TurnState` as `{6-hex}:m{n}`, and a hex stamp can never equal any of the five words |
| a cancel lands between the two adjacent emits | **NOT REACHABLE.** `Inbound::Abort` needs a *parent* cancel (neither test issues one); `Inbound::Close` comes only from `detach_worker`/`reap_all`/`finish_subagent`, none of which touch a child's `drives` entry mid-turn; the `Race::Dead` arm is **disabled** while a tool call is in flight and its bound is 30 minutes |
| `feed_capture`'s missing-`drives` early return, `Dead`/`Cancelled`/`Exited` | **Ruled out** — wrong error strings; the observed string exists only in `settled_outcome`'s `Race::Settled` arm |
| **`Lagged` on the parent's 256-slot broadcast** | **OPEN.** The only place a frame is discarded in normal operation. Its pin, `lagged_frames_log_continue_and_preserve_partial_salvage`, proves exactly what a lag costs a capture — and nothing observes a lag |
| **the child's two stdout writers reorder** | **OPEN, and unmeasured.** The loop task writes `SinkFrame`s, a spawned pump task writes `Outbound::Event`s; `stamp_outbound` runs **outside** the per-line mutex and **no reader verifies `frameSeq`**. Enqueue-order ≠ write-order across those two writers. Same-channel order IS guaranteed (one pump task drains in order) |

The two survivors are both **feed-side**, and they make opposite predictions about latency — which is
the discriminator the card needs and nobody has run.

## 4. The 15 s is the retry ladder, and it does NOT discriminate

The forced reproduction (deleting the child's streamed `content` delta) reddens
`subagent_dispatch_end_to_end_real_workers` with **byte-identical** text to the CI failure, in
**15.09 s against 0.08 s healthy**. That 190× was unexplained; it is now explained, and the
explanation *removes* it as evidence:

`acc.text.is_empty() && acc.tool_calls.is_empty()` → `handle_empty_turn` → `retry_abandoned_attempt`
→ `RetryPolicy` exponential backoff, `base_delay = 1s`, `DEFAULT_MAX_ATTEMPTS = 5` → **1+2+4+8 =
15.000 s** against a measured 15.09 s. The empty capture is a *sibling symptom* of five empty turns,
not a cause of the latency.

So: the forced route proves an empty capture is **sufficient** for test 1's exact CI text. It does
**not** prove the CI capture emptied by that route, and on the interleave route `Race::Settled` fires
immediately and the 15 s is absent. **The two open candidates predict different durations, and the
failing run's duration cannot settle it** — the full local healthy binary run is **36.59 s** against
the failing run's 30.68 s for the same file, so the failing run was not slow.

## 5. Why this flake survived: the frame path is instrumented once, and that one instrument is unarmed

The registry's negative evidence — "no `worker pump lagged` line appears in the failed log" — is
**VACUOUS**, and not for the reason the previous card guessed:

- `diagnostics::record` appends to a **file** (`diagnostics.log`), never stdout, and returns
  immediately unless a host armed a directory with `diagnostics::init`.
- The test harness builds its `StartEnv` through `from_parts`, whose `diagnostics_dir` is `None` —
  the engine's own doc calls that "the load-bearing default, not an omission".
- The test process never calls `diagnostics::init` (only `src-tauri/src/lib.rs::run()` does, and no
  integration test reaches `run()`). The **child** is unarmed too.
- The `ARCHIMEDES_DEBUG=1` route is inert here for the same reason: a missing `init`, not a missing
  var. Measured — a scratch `XDG_DATA_HOME` produced **zero** files.

Enumerating every hop from the child's stdout to `feed_capture` yields **eleven sites**, of which two
can drop frames in normal operation (`Lagged`; `feed_capture`'s silent `else { return; }`, which has
**no log at all on any channel**) and the rest are terminal or refuted. **None is observable in a CI
log for these two tests.** That is the answer to "why did this survive": a frame can vanish at six
places and the log cannot say which, and the one site with a purpose-built always-on line writes to a
file nobody opens.

## 6. Two registry defects, and one wrong attribution

| Defect | Evidence |
|---|---|
| **`43787599220` is labelled "ubuntu, `push`"; the failing job is `macos-latest`** | the run's jobs: ubuntu `success`, windows `success`, **macos `failure`** — and the panic line carries `Lint, test, and build (macos-latest)` |
| **the `grep -c` = 0 check is void** | §5 — the artifact that would contain the line is unarmed and deleted with the test's scratch dir |
| **the mechanism note's capture witness is wrong for this test** | it says "the capture carries the child's **denied `bash` tool result**". A tool result never becomes an `agent_message_chunk`, and `SubagentCapture` is fed only from the `session-update` stream. The capture's non-empty witness is the child's **final answer**; the note's own closing instruction ("start from the child's FINAL ANSWER") is right and the sentence above it points at a string guard A can never see |

The first two are worth fixing where they stand, because both send the next reader the wrong way:
one tells them which OS is affected, the other tells them a hypothesis was tested when it was not.

## 7. Gaps — the handoff

1. **Why the capture was empty is STILL OPEN.** §3 narrows it to two feed-side candidates that make
   opposite latency predictions. Nobody has run the discriminator.
2. **The instrument that would settle it does not exist.** Two changes, neither made:
   - arm the always-on channel in the test process — `diagnostics::init(Some(<the test's temp dir>))`
     in `worker_e2e.rs`'s `E2e::new()` (it already mints a scratch dir that outlives the body), plus
     `StartEnv::with_diagnostics_dir` so the **child's** `harness:` lines are alive;
   - assert `frameSeq` monotonicity at the parent's read task. `frameSeq` is already on the wire
     (`stamp_outbound`), **no reader consumes it today**, and one assertion converts an invisible
     interleave into a byte-named failure. This is the cheapest instrument that ends the question.
3. **Only one failing log remains reachable.** Three of the four cited run IDs return 0 bytes; logs
   expire. The remaining observation is `43787599220`, and §2 reads it. **Any future observation
   should be archived into the repo on the day it is seen** — the registry's own advice to "cite the
   run ID" is right about the handle and wrong about its shelf life.
4. **Whether 0.3.3's guard B is the same shape as the deleted one was checked only for the string
   and the condition**, not line-by-line against 0.12.11's deleted arm. The conclusion in §2 does not
   depend on the difference, but a fix does.
5. **Test 1's five observations were never read against their own pins.** `43787599220` proves the
   *deny* test's failure was guard B; the sibling test additionally asserts
   `metrics["output"] == "the answer is 42"`, so an empty capture reddens it even with guard B gone.
   Its logs are expired, so the same treatment is not available.
6. **A documentation defect found, not fixed:** `src-tauri/src/bin/fake_worker.rs`'s module header
   claims the `worker_e2e` flake family spawns *that* binary. It does not — both tests spawn the real
   binary via `RealWorkerFactory` / `CARGO_BIN_EXE_archimedes`. Anyone who reaches for `fake_worker`'s
   scripted scenarios is aiming at the wrong process.

**Next step:** plan the instrumentation in gap 2 from this report. It is two small test-side changes
in the desktop repo, neither touches the engine, and it is the first thing in this card's history
that can *distinguish* the two surviving candidates rather than argue about them.