---
status: current
last-verified: 2026-12-14
task: tsk_65fe29fc-46ab-4585-9e4d-2d01eb545e2a
verified-by: >-
  The engine fix was measured, not inferred, in `archimedes-codes/fulcrum` at the branch head of
  `feature/settled-with-no-output-two-guards` (PR (#59)): both new pins are mutation-proven
  RED-then-green, and the run's gate recorded `cargo test` with a non-zero pass count plus a clean
  `cargo clippy --all-targets -D warnings`. Every claim below about engine code was read against
  that tree; every claim about the desktop was read against this checkout. Citations are BY
  CONTENT — a symbol, a file relative to the crate root, an issue number — never by line number and
  never with a version number in the sentence, per this repo's locate-by-content rule and ADR
  0125's amended anchor rule. Two claims are recorded as OPEN rather than settled: the
  empty-capture trigger (card (#116)) and whether the native Responses endpoint rejects an empty
  `function_call_output` (unmeasured; see §6).
---

# Two #122 guards, one rule: a child that ran a tool and said nothing is a success

This is the durable record for a **real defect mislabelled as a flake** for most of its life. The
symptom was a subagent that ran a tool, settled without streaming any text, and was handed to its
parent as a **failure** — `isError: true`, `"the subagent settled with no output"` — while
`subagent-closed` reported `status: "completed"` at the same instant. Two channels disagreeing to
the user's face, intermittently enough that `docs/agents/flake-registry.md` carried it as a
load-timed flake under the "re-run before investigating" rule.

It was never a flake. Two copies of the same guard disagreed, and the copy that fired last had no
exemption the copy that fired first had.

## 1. The two guards, by symbol

Both were born in the same engine commit — `8ab8d9c`, *"fix: clear the whole open backlog — #79
#122 #124 #28"* — and **disagreed from the start**. That commit's message never mentions the
tool-activity exemption it introduced in the same breath.

**Guard A — `settled_outcome`** (`worker/manager/subagent_flow.rs`). The supervisor's disposition
rule, and the one that survives. Its empty-output branch is

```rust
} else if content_is_effectively_empty(&output) && !capture.saw_tool_activity() {
```

so an empty answer from a child that **announced a tool call** falls through to the final `else`
and is a `Completed`. That exemption is the whole finding: a child that ran a tool and had nothing
to say is a success with an empty answer, not a failure.

**Guard B — the `Inbound::SubagentResult` arm** (`worker/core.rs`). The child-side edge. It
reclassified an effectively-empty `Completed` into

```rust
SubagentOutcome::Failed { reason: …Other, error: "the subagent settled with no output", … }
```

with **no tool-activity condition at all**. It could not have one: `SubagentOutcome::Completed`
carries no such field, so at that edge the announcement is not even knowable. Guard B was not a
considered second opinion on guard A — it was a guard written without knowledge of A's exemption.

**The fix is a deletion, not a merge.** Guard A keeps its exemption and becomes the single rule by
default once B stops overruling it. `content_is_effectively_empty` is gone from `worker/core.rs`
entirely (the deleted arm was its only caller there), and the arm is now a pass-through: resolve
the `IpcDispatcher` waiter, `tx.send(outcome)`, delivery never dropped.

## 2. Why A always ran first — the topology

Guard A is **strictly upstream and synchronous**. `settled_outcome` returns a value; that value is
moved into `SubagentOutcomeSink::deliver`. So on the production path B was not an independent
check — it was a veto over a decision already taken, which is why A's exemption was
**unconditionally dead**: every empty `Completed` that reached B had already been through A and
been *deliberately* left `Completed` by A's tool-activity exemption.

`SubagentOutcomeSink` has exactly two variants, and the second is the one that kills the usual
defence of a guard like B:

| Variant | Delivery path | Ever passed through B? |
|---|---|---|
| `Requester` | `send_subagent_result` → a `SubagentResult` frame → the requesting worker's `Inbound::SubagentResult` arm | yes — this is B's only real traffic |
| `Oneshot(…)` | resolves the in-process dispatch's oneshot **directly** | **never** |

So B's third stated hazard — *"a future caller might need it"* — was **already false when written**.
B has never been universal. Its other two hazards were also unreachable:

- *"a stale worker"* — the only non-test sender of `Inbound::SubagentResult` is
  `subagent_flow.rs`'s `send_subagent_result`, in the **same executable** as the receiver
  (`fulcrum/src/worker_factory.rs` self-execs `current_exe()`). A stale *supervisor* would be stale
  in the process that *runs* guard A.
- *"a race with the settle"* — impossible, per the topology above: A returns before `deliver`.

## 3. Why no test in EITHER repo can see guard B — including the one this card believed

The engine's suite could not see it, which is why the bug survived. Every manager test drives the
parent through **`fake_worker_core`** (`src/fixtures/worker.rs`), whose `Inbound::SubagentResult`
arm **echoes the outcome verbatim** and never constructs a `WorkerCore`. Guard B lived only in
`worker/core.rs`, reachable only from that file's own inline `#[cfg(test)] mod tests` — no
`tests/*.rs` target can name it.

Consequence: `manager::tests::a_child_inside_a_tool_call_is_never_reaped` asserts `Completed` for
exactly the shape B converted to `Failed`, and **passes on a tree where a real parent sees
`Failed`**. The engine's suite was structurally green over the bug, and would have stayed green
over a half-applied fix.

⚠ **CORRECTION TO THIS CARD'S OWN PREMISE, measured — not inherited.** The plan asserted that
`worker_e2e.rs::the_definition_permission_deny_refuses_the_child_real_worker` is *"the only test in
either repo where both guards ran, so it is the first real proof"* of the fix. **That is false, and
the falsification is a mutation, not an argument.** Guard B was restored in the engine (the exact
deleted arm, plus the two imports its deletion removed) and the desktop worktree rebuilt against
that tree:

| Test, with **guard B restored** | Result |
|---|---|
| `the_definition_permission_deny_refuses_the_child_real_worker` | **ok** — 1 passed, 0 failed, exit 0 |
| `subagent_dispatch_end_to_end_real_workers` | **ok** — 1 passed, 0 failed, exit 0 |

Both e2e tests pass on a tree **containing** the bug, because **neither one's child has an empty
capture** — and guard B only fires on an empty `Completed`. What the two tests actually assert is
**not** the same kind of string, and conflating them sends the next reader to the wrong assertion:

- `the_definition_permission_deny_refuses_the_child_real_worker` asserts the capture **contains**
  `"refused by the file-access policy"` — that is the child's denied **`bash` tool result**, which it
  checks separately. The child's own **final streamed answer** is a different string
  (`"blocked by the definition"`, from its second SSE stream), and the test's own comment says the
  capture is the refusal's text. `"all done"` is the **PARENT's** second stream, not the child's.
- `subagent_dispatch_end_to_end_real_workers` asserts `metrics["output"] == "the answer is 42"` —
  the child's captured **final answer**.

So the non-empty witness differs per test: for `:129` it is the refusal wording in the capture, for
`:113` it is the final answer. In both cases it is non-empty, so `content_is_effectively_empty` is
false, guard B's guard condition is never entered, and the deletion is invisible to both. **The
engine tree was reverted after the measurement** (`md5sum` verified byte-identical to the committed
`ffbb93c`).

The deeper reason the mutation is green is worth stating exactly, because the obvious explanation is
**wrong**. Guard B sits in the **parent's** `worker/core.rs` — `send_subagent_result` resolves
`parent_session_id` — so it IS on the ordinary one-level subagent path, and **one-level desktop
subagents do reach it**: the parent session is itself a worker that dispatched a child, so the
child's result comes back through the parent's `Inbound::SubagentResult` arm. Nothing about desktop
dispatch bypasses the guard, and the deletion is **not** confined to engine-internal callers. What
actually makes the mutation green is only that **both tests' captures are non-empty**, so the
condition that fires guard B is never met.

That is the whole finding: **on the healthy path guard B never fires, and it can only fire when the
capture is empty — which is precisely the flake condition.** A test that passes cannot distinguish
the two guards, because the only input that separates them (an empty capture) is the input the flake
provides. So the deletion is not observable by any test that is green, in either repo, and pinning
it needed the unit grain:
`core::tests::an_empty_completed_reaches_the_waiter_unreclassified` (RED measured when the arm is
restored). For the same reason, **the flake's own failure text cannot tell you which guard produced
it** — the string is emitted by `settled_outcome` (untouched by the fix) as well as by the deleted
arm.

## 4. The production consequence was real, not test-only

The desktop's real dispatch always ran guard B. `InProcessDispatcher` is only **re-exported** in
`src-tauri/src/agent/harness/mod.rs` with **zero** production construction anywhere in
`src-tauri/src/`, so no desktop code path bypasses the child-side edge. And the two channels really
do disagree, because `subagent-closed` is emitted in `finish_subagent` from the outcome guard A
produced — **before** `deliver` ships anything to the parent. Half the symptom is therefore
written and immutable by the time the parent's edge sees it.

## 5. The two shapes that were NOT taken

**Shape 1 — carry `saw_tool_activity` on `Completed`. Rejected by the owner.** It adds a field to a
`pub` enum (≈29 sites), and its `#[serde(default)]` resolves to `false` — which is the *wrong*
default, silently re-creating the bug for a stale peer. It would also promote a weak witness into a
cross-process contract: the flag is set on the tool-call **announce** (`tool_execution_start`
only), never on completion, so it means "the child *named* a tool", not "the child did work".

**Shape 3 — shield `harness/dispatch.rs`'s `Completed` arm. REFUTED, not merely rejected.** Two
independent measured reasons:

1. `subagent-closed` is emitted in `finish_subagent` **before** `deliver`, so half the symptom is
   already immutable (§4).
2. `harness/dispatch.rs` hardcodes `is_error: true` on the **`Failed`** arm. B produces a `Failed`,
   so the outcome **never reaches the `Completed` arm** whose shield the proposal wanted to add. A
   shield on a branch the outcome cannot take is a no-op.

Making `is_error` false would mean changing the `Failed` arm itself — which destroys the salvage
banner for genuinely dead children.

⚠ The engine has **two** `dispatch.rs`. The one that matters is `harness/dispatch.rs`;
`worker/dispatch.rs` has no `Completed` arm and no `is_error` at all.

## 6. The Responses wire had to be closed in the same commit

B's own deletion argument is that an empty `Completed` is caught **downstream at the wire**. That
argument was true on **two of three** wires when this card was filed:

| Wire | Tool-result shield before | Shield |
|---|---|---|
| OpenAI completions | ✅ | `tool_content_wire` (`harness/provider/openai.rs`) |
| Anthropic | ✅ | `anthropic_tool_result_content` (`harness/provider/anthropic.rs`) |
| Responses | ❌ — verbatim | **new** `responses_tool_output_wire` (`harness/provider/responses.rs`) |

`responses_content_wire` was `Text(t) => Value::String(t.clone())` with no emptiness check, and it
fed the `function_call_output` item. `WireApi::OpenAiResponses` is reachable and is a **default
provider in the desktop's own config** (OpenCode Go/Zen), so the empty `tool` row B was defending
against would have been live on that wire. Issue #148's own commit touched `openai.rs` +
`anthropic.rs` only.

**The decided move was a tool-specific helper, not an edit to `responses_content_wire`.** That
function takes only `&MessageContent` — **no role parameter** — and has **two** call sites: the
`function_call_output` path this fix is about, and the user/assistant `message`-item path. Shielding
inside it would change what user/assistant content serialises to. So `responses_tool_output_wire`
is additive and is called **only** from the tool site — the convention `openai.rs` already states
for `MessageContent::to_wire` ("stays untouched *because* it also serves user / assistant
content").

⚠ **The load-bearing branch is `Blocks`, not `Text`.** A real subagent result arrives as
`MessageContent::Blocks`, because the turn loop builds the tool row from a `ToolResult`'s
`Vec<ContentBlock>`. Shielding only `Text` would ship a no-op fix and leave the #122 symptom
untouched. The rule: keep `Image` blocks always, drop effectively-empty `Text` blocks, and if
nothing is left substitute the placeholder string — **never an empty array**. Emptiness is
`content_is_effectively_empty`, an **exact match**, never a substring, so a child that legitimately
ends its answer with the banner sentence keeps it.

**Honest limit, and it is deliberate:** this record does **NOT** claim the native Responses
endpoint rejects an empty `function_call_output`. The #148 failure was
LiteLLM→Vertex/Anthropic-specific (`cache_control cannot be set for empty text blocks`). Whether the
*native* Responses endpoint 400s on one is **unverified**. The shield is justified by cross-wire
consistency and the durable-transcript discipline, not by a measured provider rejection. If a 400
is ever measured, record it then.

## 7. What the desktop's pin bump actually buys — and what it does not

The engine and the desktop are two repos. The desktop consumes the engine **by version from
crates.io** and does **not** build from the sibling checkout — `.cargo/config.toml` is absent here,
so `cargo tree -i fulcrum-harness` prints a bare version with **no path suffix**. So nothing in the
desktop changes until the crate is published and `src-tauri/Cargo.toml`'s requirement plus the
**repo-root** `Cargo.lock` move to it.

**Be precise about what that bump delivers, and equally precise about what it does not.** The guard-B
deletion **is** reachable from the desktop: guard B lives in the parent's `worker/core.rs`, so
every one-level subagent dispatch passes through it — a parent that dispatched a child receives the
child's outcome through that arm. So the deletion changes real desktop behaviour, and a maintainer
should not dismiss it as engine-internal.

What is true, and is the whole of §3, is narrower: **no test in either repo can prove the deletion**,
because it only fires on an empty capture and both e2e tests' captures are non-empty. Unproven by a
green test is not the same as unreachable, and the two claims are easy to slide into each other.

The desktop also gains **Half 2 — the `responses_tool_output_wire` shield**, unconditionally
reachable (`WireApi::OpenAiResponses` is a default provider in the desktop's config, OpenCode Go/Zen)
and a real behaviour change on the parent's next request. So the bump delivers both halves; only the
deletion's *verification* is limited to the unit grain.

**Still open — do not read this card as closing it.** Two things:

1. **The empty-capture trigger is unexplained — card #116.** This fix makes an empty capture surface
   as a *successful-but-silent* child instead of a loud failure, so the trigger is now **harder to
   see, not gone**. Candidates named there, neither ruled out: `captured_text()`
   (`worker/manager/subagent_flow.rs`) returns **only the last message id's text**, and
   `is_bookkeeping_message_id` (`src/normalize.rs`) drops chunks whose id contains
   `system` / `retract` / `truncate` / `cap` / `notice`. **No `worker pump lagged` line appears in
   the failed log**, so the `Lagged` frame-drop theory is unconfirmed and must not be repeated as
   measured.

   ⚠ **And the observed flake is not obviously the guard contradiction at all.** Both registry
   entries' quoted failures are `isError: true` with the string `"the subagent settled with no
   output"` — but that string is produced by **guard A** (`settled_outcome`), which this fix does
   not touch, and guard A's condition is `content_is_effectively_empty(&output) &&
   !capture.saw_tool_activity()`. So a captured-text assertion that reddens with that string is
   evidence about the **capture being empty**, not about the two guards disagreeing. The registry
   entry's mechanism was filed as a guard contradiction on the strength of the string; the string
   does not distinguish the two guards, and guard B is unreachable whenever the capture is non-empty
   — which is the healthy path (§3).
   **Whoever picks up #116 should establish WHY the capture was empty rather than assuming either
   guard produced the failure.**
2. **The `:113` sibling entry stays OPEN.** `subagent_dispatch_end_to_end_real_workers`
   **additionally** asserts on captured text (`metrics["output"] == "the answer is 42"`), so an
   empty capture reddens it **even with guard B gone**. Its entry in
   `docs/agents/flake-registry.md` is annotated to point here; it is deliberately **not** marked
   fixed.

## 8. Three facts a future reader should not re-derive

1. **Restoring guard B reddens NOTHING outside `worker/core.rs`'s own unit tests.** Two independent
   measurements agree. (a) **Mutation, measured:** with the deleted arm restored in the engine and
   the desktop rebuilt against that tree, BOTH real-worker e2e tests
   (`the_definition_permission_deny_refuses_the_child_real_worker` and
   `subagent_dispatch_end_to_end_real_workers`) still pass, exit 0, 1 passed each. (b) **The
   mechanism, read:** guard B's guard condition is `content_is_effectively_empty(&output)`, and both
   tests' captures are non-empty (see §3 for WHICH string is the capture in each — the tool result
   and the final answer are different strings, and only one of them is the capture), so the condition
   is never entered. It fires only on the empty-capture flake input. So guard B's split is pinned at
   the **unit grain only** — `core::tests::an_empty_completed_reaches_the_waiter_unreclassified` — and
   **no e2e pin exists, in either repo, that this deletion could break.** Do not go looking for one;
   §3 says why. Unreachable from a green test is NOT the same as unreachable in production — the
   deletion does reach desktop one-level dispatch.
2. **The only mutation that reddens the exemption's e2e pin** is removing `observe_event`'s
   tool-activity marker — `saw_tool_activity`'s sole production writer. The positive leg is pinned
   by `manager::tests::a_child_that_ran_a_tool_and_settled_empty_is_completed`, which asserts both
   the ack **and** the `subagent-closed` status channel.
3. **`AGENTS.md` and the litellm doc both used to be cited as documenting this flake.** `AGENTS.md`
   has **zero** `worker_e2e` hits; the registry is `docs/agents/flake-registry.md`. The litellm
   doc's §7 item 3 said "AGENTS.md documents this one" and "two OSes" — the registry records
   **three** (3 macOS, 1 Windows, 1 ubuntu). Both are corrected on this branch.

## 9. The naming rule this fix leaves behind

Guard A's exemption was described, in the card that filed this bug and in three engine source
comments, as **required by ADR 0055**. That is a misattribution worth correcting, because it is the
kind of citation that survives a wrong belief:

**ADR 0055 does not decide this.** It is ~40 lines and is about **reaping** — a silence bound on a
liveness signal — not outcome classification. The sentence *"a child that ran a tool and had nothing
to say is STILL a `Completed`"* **is not in it**. It exists only in engine comments that *cite* the
ADR. ADR 0055 is the **spirit** the exemption follows, and nothing more; this record and any
successor must not cite it as authority for the disposition rule.