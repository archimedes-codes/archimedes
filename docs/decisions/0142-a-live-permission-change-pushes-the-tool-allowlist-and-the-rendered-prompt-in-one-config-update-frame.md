---
status: accepted
date: 2026-12-10
superseded-by:
---

# A live permission change pushes the tool allowlist AND the rendered system prompt in one `config-update` frame

A permission or tool change saved in Settings already reached every live Worker:
`SessionManager::push_config_update` sends `config-update` and the loop applies
it when idle. But the frame carried no tool allowlist, so a Settings toggle could
not reach a running session. Two separate obstacles had to be cleared, and each
had a cheaper-looking alternative that would have shipped a no-op.

## Obstacle 1 — nothing writes `enabled_tools` after construction

`enabled_tools` is a **setter-driven, per-turn** field: `advertised_specs` filters
from it on every model call, and `permissions.refresh` (the per-turn re-apply)
deliberately does NOT touch it — the field is annotated "setter-driven (never
re-read by `refresh`)". So a pushed value would be honoured immediately for model
calls; the obstacle is purely that `apply_config_update` has no parameter for it
and the frame has no field. There is nothing to rebuild and no second source of
truth: one `set_enabled_tools` call in `apply_config_update` is the whole change.

### Rejected: rebuild the registry from `host_tools` on every push

An earlier draft of this ADR claimed the tool registry (`builtins()` +
host entries) had to be rebuilt on push, because a static registry would let a
push only NARROW. Grounding refuted the premise: the seven board verbs ARE host
tools (`src-tauri/src/agent/host_tools/mod.rs`, `session/mod.rs`'s
`env.with_host_tools(host_tool_specs())`), and the board is a live view — so even
a "stale" registry entry dispatches to current data, not stale data. The
supervisor's DEFAULT is exactly those host tools, and Settings' tool checkboxes
are dominantly engine tools, which are always in `builtins()`. So the rebuild
buys a narrow edge (un-ticking a host tool, then re-ticking it) at the cost of
re-sending `host_tools` on the wire. Deferred as a separate card rather than
carried here.

## Obstacle 2 — the prompt is baked at start and the Worker cannot rebuild it

`build_main_prompt` runs only in the `(StartMode::Fresh, None)` arm of
`worker/core.rs`. The `(StartMode::Resume, _)` arm discards a supplied
`system_prompt` outright. The `<tools>` section and Chat's capability clauses are
therefore frozen at seq 0 for the life of the transcript — which is also why
Chat's "Takes effect on new or resumed chats" copy was wrong: a resume DOES
recompute the tool allowlist, but the prompt keeps saying the old thing.

The engine cannot rebuild that prompt on demand. `config_dir` is a private
`#[allow(dead_code)]` field with **no accessor at all**, and `space_cwd` — though
`pub` — is not enough on its own: `PromptContext` also needs the engine-owned
`advertised_specs`, so the Supervisor cannot reconstruct it either.

So the **Supervisor** renders the prompt text and the frame carries it, and
`AgentLoop::apply_config_update` calls a new `replace_system_prompt`. It is a new
method rather than a reuse of `prepend_system` because that one inserts **at most
once** and a second call stacks `[sp2, sp1, …]` — its own docblock warns about
it. `replace_system_prompt` ends in `persist_system_message()`, so the refreshed
text lands on the stored seq-0 row too, which makes a later resume correct **by
construction** rather than needing the separate resume-path fix the gap would
otherwise require.

**The prompt must be replaced as a whole, never partially.** A partial overwrite
would leave the `<tools>` section disagreeing with the toolset just changed —
exactly the defect this change exists to fix. That is why the frame carries
rendered text rather than a delta.

## The trade-off this ADR exists to record

**Two processes now render the `<tools>` section.** ADR 0017 requires that
section be byte-identical to the `tools[]` API param. Today one place renders it;
after this change the engine renders it on `Fresh` and the Supervisor renders it
on push. The invariant therefore rests on both reading the same `enabled_tools`,
and it is held by a **guard test, not by construction**. The cheaper option —
give the loop an accessor for `config_dir` and render the prompt itself — would
make the invariant structural, and was rejected because `config_dir` is
documented as RETAINED only for constructor-signature stability
("nothing reads it", `#[allow(dead_code)]`), and reviving it would resurrect the
very settings-dir read ADR 0030 Deviation 4 removed, plus widen a 23-positional
constructor's dependency surface for a property a test already pins. If the guard
test ever proves leaky, revisit this half.

## Bounds, stated rather than discovered later

- **Apply is idle-time.** The Worker applies a pushed frame between turns, so a
  session mid-turn holds the old toolset until it settles. A manual "Restart
  session" is retained as the deterministic escape hatch; it reuses the existing
  `rewind.rs` shape — detach, await `exited()` under a timeout, resume with the
  stored overrides — so it preserves the transcript and the `session_id`.
- **`providers` and `mcp_servers` stay construction snapshots.** They remain the
  recorded residual holes and are not part of this change.
- **Chat posture is unaffected.** Settings → Permissions posture stays inert for
  Chat because Chat reads `settings.chat.file_policy` ([ADR 0135](0135-chat-as-a-third-narrowed-session-tenant.md)).
  That is the design, not a defect; the UI is corrected to say so instead of
  implying the posture reaches Chat.

## Evidence

- `fulcrum-harness` at the pinned version — `src/harness/loop.rs`'s
  `set_enabled_tools`, `advertised_tool_specs`, `permissions.refresh` and
  `prepend_system`; `src/worker/core.rs`'s start arms and its registry
  composition; `src/worker/protocol.rs`'s `ConfigUpdate`.
- `archimedes` — `src-tauri/src/agent/session/router.rs`'s `push_config_update`,
  `chat_session.rs`'s `effective_chat_session_tools_for` / `file_policy_for_push`
  / `resume_chat_session`, `session/mod.rs`'s `establish_worker_session`, and
  `settings_types.rs`'s `enabled_tools_gate`.
- Consumer copy that becomes false: `src/components/settings/ChatSection.tsx`,
  five switch descriptions.
