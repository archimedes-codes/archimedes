---
status: live
last-verified: 2026-12-14
verified-by: >-
  Ruled on the task board (card #11, re-scoped from issue (#157)) and every claim below re-measured on this
  tree at `6e34d5a7` (`origin/main`) rather than inherited from the card body or from ADR 0143's prose.
  Tree-side instruments, each run at the sitting: `grep -rn "default_harness|defaultHarness|spaceHarness|space_harness"
  src/ src-tauri/src/` gives **0**; `grep -rn 'api: Some("acp")' src-tauri/src/` gives **0**;
  `grep -ci "space" docs/decisions/0143-external-acp-harnesses-through-unified-model-picker.md` gives **0** at that
  same rev — scoped to `6e34d5a7` on purpose, because ADR 0143's Consequences bullet added later on this branch now
  contains the word "Space" (recording that per-Space was ruled **out**), so the bare instrument answers **1** at
  HEAD and reads as a contradiction of the very bullet it exists to police; `DELETE FROM spaces` is at
  `src-tauri/src/storage/db/spaces.rs:118`; `SessionConfigBlock` has
  exactly ONE non-test mount site (`src/components/SidePane.tsx:345`) and is pinned absent from the New
  Task dialog by `src/components/NewTaskDialog.test.tsx:311`; `startSession` carries `{ cwd }` and
  nothing else (`src/lib/tauri/commands/sessions.ts`); the single harness fork is
  `SessionManager::start_session` (`src-tauri/src/agent/session/mod.rs:2022`) and the board launch
  reaches it through `manager.start_session` (`src-tauri/src/commands/tasks.rs:2019`). **The
  per-harness facts in "Which harnesses speak ACP" are WEB claims dated 2026-12-14, not tree claims** —
  they carry their own source and version per row and will go stale; re-fetch before acting on a
  version number. Rust was READ, not executed: no test reads this file and no `cargo` command was run
  for it, so the citations ARE the instrument.
---

# The external-harness seam, and why a Space does not carry a harness

Two questions this file answers, both from card #11 (originally [issue #157](https://github.com/archimedes-codes/archimedes/issues/157),
"Explore swappable agent harnesses per Space — OpenCode, Claude Code, Pi, ACP"):

1. **Does a Space carry a harness?** No. Ruled 2026-12-14; the ruling and its evidence are §1.
2. **Which harnesses can the shipped ACP seam drive today?** §2, per harness, with dates.

Read this before proposing a per-Space harness default, and before writing "Claude Code" or "Pi" as
though one of them were an ACP agent.

The research this ruling rests on — the per-harness measurements, the Pi ruling, and the five client
defects in §7 — is `docs/research/2026-12-14-harness-acp-seam-and-pi.md`.

## 1. Ruling: harness selection is per-SESSION, and a Space does not carry a default

**The ruling.** A Space does not get a default harness. Harness selection stays where ADR 0143 put
it — per Session, through the unified model picker — and card #11's per-Space half closes with that
sentence. This is not "deferred"; it is answered, and reopening it needs a new argument against
ADR 0066's placement rule (§1.2), not a fresh look at the picker.

Three findings, each measured on this tree, are what the ruling rests on.

### 1.1 There is no pre-start harness picker, so "a Space remembers its harness" has nothing to bind to

The ask was "opening a Space gives you the right agent without choosing." The tree cannot express
that, because **no start surface has a picker**. `SessionConfigBlock` — the Model / Reasoning /
Context lines — has exactly ONE non-test mount site, `src/components/SidePane.tsx:345`, i.e. it
renders for an already-existing active Session. It is not merely absent from the start flow, it is
**pinned absent** by `src/components/NewTaskDialog.test.tsx:311`
(`expect(within(dialog()).queryByTestId("session-config-block")).toBeNull()`), which also asserts the
dialog's source text contains no `./SessionConfigBlock` import.

The start wire carries one field. `startSession(cwd)` → `invoke("start_session", { cwd })`
(`src/lib/tauri/commands/sessions.ts`), registered at `src-tauri/src/lib.rs:559`. Both interactive
doors — the sidebar `+` (`src/components/SpacesList.tsx:377`) and ⌘N (`src/hooks/useAppShortcuts.ts:77`)
— call the same store action `startSessionInActiveSpace` (`src/store/sessions.ts:1650`), which passes
the Space path and nothing else.

So the only lever that exists before a Session is `Settings.default_model`, which is global. A
per-Space default would have to be *read after the fact and applied to the Session that just opened* —
a different, weaker feature than the one asked for, wearing the same words.

### 1.2 ADR 0066 already ruled against the storage shape, and cut the feature once

ADR 0066 (`docs/decisions/0066-agent-overrides-live-in-the-store-not-the-database.md`) is titled by
its own conclusion: per-Space configuration does not live on the `spaces` row, **because closing a
Space tab deletes that row** (`DELETE FROM spaces WHERE path = ?1`, `src-tauri/src/storage/db/spaces.rs:118`)
while ADR 0043 promises a re-opened folder returns with its history. Its sentence is the whole
argument:

> an override that a UI gesture can delete is not a preference, it is an accident waiting to happen.

And ADR 0066 has a `## Deferred: per-Space` section (`:28`) that **designed** per-Space storage —
the nested `{ global, spaces }` shape, the canonical-path key, the second resolver rung — and then
deliberately cut it "to keep one editing surface for one global config". The door is left open on
purpose, with `space_key` named as the hazard to carry forward.

Three per-Space columns have shipped since (`spaces.trusted`, `board_strict`, `auto_max_steps` /
`auto_ceiling_usd` — the last two at `src-tauri/src/storage/db/mod.rs:1007-1008`, gated at `:666`
and `:670`), and that is a real counter-precedent. But the shipped ones were argued as states
*expected to be re-granted* — a security posture and a spend bound. **A default harness is a
preference in exactly the shape ADR 0066 rejected.** Building it means either amending that ADR or
finding a home outside `spaces` (its own Deferred section designed the `settings.json` shape).

### 1.3 The seam exists and is narrow — which is why reversing the ruling costs nothing for an unrestricted Session

Had the ruling gone the other way, the work was small and well-localised, and recording that is what
makes this reversible rather than merely closed. The single fork is `SessionManager::start_session`
(`src-tauri/src/agent/session/mod.rs`) — the ONLY function both harness branches pass through
(`try_start_external_session` in `src-tauri/src/agent/session/external/mod.rs` covers external,
`SessionStartOverrides::default_model` covers native, and since the model *is* the harness selector a
half-injected default silently starts the wrong backend). It also happens to be where `cwd` is already
canonicalised, so the Space lookup needs no second canonicalisation, and it is the function the board
launch reaches too — `start_task_session_inner` in `src-tauri/src/commands/tasks.rs` calls
`manager.start_session(cwd, sink)` as its first statement, and the `#[tauri::command] pub async fn
start_task_session` below it only adds the link write — so a default injected there covers board
launches for free, while one injected at the `start_session` *command* would not.

The cost that made it a decision rather than a task: THREE files in that path are frozen at a recorded
figure and a per-Space default would touch all three — `src-tauri/src/agent/session/mod.rs`,
`src/store/sessions.ts` and `src-tauri/src/lib.rs` — but the freezing reaches only the FIRST TWO: those
two are BASELINED, so they are frozen at their recorded code-line count in
`scripts/file-size-baseline.txt` (read the ledger rather than restating its numbers here — they move
whenever a guard run re-stamps it), and a baselined file may not grow by even one. The third is the odd
one out, and it is worth stating precisely
because the obvious reading is wrong: `lib.rs` has **no** row in that ledger — it measures 671 code
lines, under the ratchet's production seed, so nothing there binds it — which makes `check-lib-size.sh`
the live guard for it, not a formality: that script reads the ledger's recorded figure when it has one
("SO THE DEFAULT IS THE LEDGER'S RECORDED FIGURE, READ AT RUN TIME") and stamps its own `limit=800 #
FALLBACK` when it has none, and a file with no row is exactly the "no ledger row" case — which is also
the case `scripts/check-lib-size.sh`'s own header states BACKWARDS ("`lib.rs` HAS an entry, so that
gate does not apply to it"), a stale claim of that script's and not this file's to correct. A new
`#[tauri::command]` registration is one line more than a line that file may add. The three restricted
tenants split the other way — **Chat, Task Assistant and Scratchpad** — and by two different mechanisms,
not one: `SessionManager::assert_unrestricted_for_external_harness`
(`src-tauri/src/agent/session/external/mod.rs`) refuses
the operation with a per-tenant error ("external ACP harnesses are not supported in Scratchpad
sessions" and the matching Chat and Task Assistant strings). It has TWO call sites, and the
shape of them decides which tenants it can catch — `SessionManager::prepare_native_after_handoff` in that
same file, for a handoff back to native Fulcrum, and `SessionManager::try_set_config_option_external`'s
cross-harness branch in `src-tauri/src/agent/session/external/config.rs`, for a switch toward an ACP
target — and **not** `try_start_external_session`,
so the refusal is exact at those two doors rather than at session start; a per-Space default
injected at the fork would have to route through the guard itself. Its doc comment states the reason
the tenants are restricted: their "tool allowlists / file policies cannot be enforced by an external
ACP process". **Chat reaches the seam by config write alone, and Scratchpad by two doors** — the
config write goes out as `setSessionConfigOption` (`src/lib/tauri/commands/sessions.ts`), and exactly
THREE store actions call it: `useChat`'s `setConfigOption` (Chat) and `useChat`'s
`setScratchpadConfigOption` — both in `src/store/chat.ts`, the former for a Session of Chat's own, the
latter for its scratchpad Session — plus `useScratchpad`'s own `setConfigOption` in
`src/store/scratchpad.ts`. Their UI reaches the write through `SessionConfigBlock`, mounted once
outside its own test file by `SidePane`, which `ChatWorkspace` feeds from `useChat` and
`ScratchpadWorkspace` from `useScratchpad`. **Task Assistant has neither door** —
`useTaskAssistant` (`src/store/taskAssistant.ts`) carries no config-write action at all, its sidecar
(`TaskAssistantSidecar`) mounts no `SessionConfigBlock`, and `start_task_assistant_session` in
`src-tauri/src/agent/session/task_assistant.rs` reaches `SessionManager::establish_worker_session`
directly, the shape below's Scratchpad case; it is
restricted by the guard's refusal strings, not by any path into the seam. For the two that do write,
`SessionManager::set_config_option` (`src-tauri/src/agent/session/mod.rs`) tries the external
branch first — `SessionManager::try_set_config_option_external` in `src-tauri/src/agent/session/external/config.rs` —
and the guard refuses there; the refusal on that branch is only reachable
that way. No Rust crate names the command — a `--include='*.rs'` grep for it across `src-tauri/src` and
`crates` hits only the three places Rust must name its OWN half: the
`#[tauri::command] set_session_config_option` in `src-tauri/src/commands/sessions.rs`, its wire-name
literal in the `logged(..)` call beside it, and its registration in `src-tauri/src/lib.rs` — because
the command is reached from the frontend by wire name only.
**Scratchpad's session-start is the other case** — it reaches
`SessionManager::establish_worker_session` directly, from
`SessionManager::start_scratchpad_session` and from `SessionManager::start_chat_scratchpad_session`
(`src-tauri/src/agent/session/scratchpad.rs`) and so never reaches the fork at all, and
the guard's Scratchpad arm can fire only at those same two doors, not at session start. A per-Space default would
therefore have to decide what those three tenants get — stay native, or have the guard's
reason re-examined — before the fork change meant anything for them. One item IS an unbuilt cost:
**subagents never inherit a parent's harness at all**, because child dispatch is
engine-side and `archimedes-codes-harness` has no notion of an ACP child.

## 2. Which harnesses speak ACP (verified 2026-12-14 — WEB claims, dated)

The shipped seam drives whatever ACP CLI the user configures (`Settings.external_harnesses`,
`src-tauri/src/config/settings_types.rs:685`), so most of the original card's list is a
*configuration* question rather than a build question. It is not all of it, and the two exceptions are
the ones worth writing down — **Claude Code** (no ACP of its own; an adapter speaks for it) and **Pi**
(ruled out of this seam, below). The **Codex** row is here for the same reason as Claude Code's, and is
*not* one of the original card's four names: it was added because `settings_types.rs:57` invites the
reader to configure it (§3).

| Harness | Speaks ACP? | How it enters | Publisher | Version / date |
|---|---|---|---|---|
| **OpenCode** | **Yes, first-party** | `opencode acp`, documented in OpenCode's own docs | OpenCode team | v2.5.1, 2026-12-09 |
| **Claude Code** | **No — via an adapter** | `@agentclientprotocol/claude-agent-acp`, which drives the Claude Agent SDK | **ACP org, NOT Anthropic**; origin `@zed-industries/claude-code-acp`, now deprecated on npm | adapter 0.117.1, 2026-12-11; needs `claude` ≥ 2.1.328 |
| **Codex** | **No — via an org-hosted adapter** | `npx -y @agentclientprotocol/codex-acp`, which starts Codex's own App Server (`codex app-server`) — a protocol OpenAI labels experimental | **ACP org** (authors OpenAI + JetBrains + Zed) | adapter 2.14.1, 2026-12-13; bundles a compatible `@openai/codex`, override with `CODEX_PATH` |
| **Pi** | **No** | third-party `svkozak/pi-acp` MVP adapter only — the adapter **spawns `pi --mode rpc`**; Pi's own surface is `pi --mode rpc --no-session` strict JSONL, not ACP | third-party | pi 1.10.0 (~2026-12-12); pi-acp v0.0.36, 2026-12-09 |
| **Google Antigravity** | Yes | `agy acp` — the preset that shipped | — | the shipped `ANTIGRAVITY_PRESET` |

Three consequences a reader should not have to re-derive. The §2 table's Pi row is a routing fact, not an
open question — the bullet titled "**Pi is ruled OUT of this seam (2026-12-14), not left open**" carries
the ruling and the reason it was made.

- **The seam already covers a large slice of the market for free.** The ACP Registry
  (`agentclientprotocol.com/get-started/registry`, ~50 entries, release `v2026.12.13-591a3c8`) lists
  Copilot, Cursor, Gemini CLI, Codex, Kiro, Kimi, Junie, Grok Build, Devin, Factory Droid, Qwen,
  Poolside, goose and Antigravity alongside OpenCode. The highest-leverage follow-up is **not**
  building new ACP integrations — it is discoverability (the registry is published as machine-readable
  JSON at `cdn.agentclientprotocol.com/registry/v1/latest/registry.json`) and pre-seeding the **three**
  adapter cases where "type a command" is wrong (Claude Code, Codex and Pi — §2's table names each
  command). Being in that list is not the same as speaking ACP: the registry mixes first-party entry
  points and adapters in one array with no field telling them apart (§3's second correction).
- **Pi is ruled OUT of this seam (2026-12-14), not left open.** Two alternatives were considered and
  declined: accept the 0.0.x third-party adapter `svkozak/pi-acp` — Zed-centric and self-declaredly lossy
  (no `fs/*` or `terminal/*` delegation, MCP servers accepted in params but not wired through,
  extension-UI dialogs cancelled) — or give Pi its own integration on `pi --mode rpc --no-session`,
  documented, version-stable, and explicitly "for language-independent integrations, process isolation,
  IDEs, and custom user interfaces". The decisive reason was neither one's quality: `pi-acp` accepts
  `mcpServers` on `session/new` and stores them **without wiring them through**, while Pi 1.10.0 carries
  `@earendil-works/pi-mcp` as a direct dependency — so hosting Pi behind ACP is a **capability
  regression**, it removes a capability Pi has today (research report §3(c)). The reasoning is
  `docs/research/2026-12-14-harness-acp-seam-and-pi.md` §3; the earlier mapping of the RPC surface onto
  the session model (`docs/research/pi-rpc-replaces-acp.md`, `status: retired`, 2026-09-24) still holds
  structurally, though its pi-version figure is stale (0.87.1 then, 1.10.0 now) and its protocol findings
  were re-confirmed unchanged at 1.10.0.
- **Do not bump the protocol.** `protocolVersion: 1` is the stable major; v2 reached Preview
  2026-11-20 and is explicitly *not frozen*, and v2 exists to be negotiated down to a v1 peer. The
  correct follow-up on the wire is a **capability-advertising audit**, not a version bump — under-
  advertising `clientCapabilities` silently degrades every harness behind the seam, because an agent
  MUST NOT send elicitation / compaction / subagent updates to a client that did not ask for them.

## 3. Two corrections to the record

- **ADR 0143 §2's wording does not match the code it describes.** The ADR says enabled harnesses
  "contribute `Model` entries tagged `api: Some("acp")`". Nothing in the tree does that
  (`grep -rn 'api: Some("acp")' src-tauri/src/` → 0). The shipped discriminator is a **`base_url`
  prefix**: `ACP_BASE_URL_PREFIX = "acp://"` with `is_acp_model(model) = model.base_url.starts_with(…)`
  (`src-tauri/src/agent/acp/discovery.rs:28`, `:31`), and the reason is stated in that file's own doc
  comment — `Model::is_selectable()` requires a parseable `WireApi`, so `api` had to stay a valid wire
  value (`"openai-completions"`) or ACP models would be unselectable. The ADR's *conclusion* (select a
  model, select the harness) shipped; only its mechanism sentence is wrong. ADR 0140's condensation
  convention makes this a fold candidate, not a new ADR.
- **`src-tauri/src/config/settings_types.rs:57` names harnesses that do not speak ACP natively.** The doc
  comment reads "(e.g. Antigravity via `agy acp`, Claude Code, Codex, Pi)" — of those four, **three** reach
  the seam only through an adapter: **Claude Code** via `@agentclientprotocol/claude-agent-acp`, **Codex**
  via `@agentclientprotocol/codex-acp`, and **Pi** via `svkozak/pi-acp`. Only Antigravity is first-party
  (`agy acp`). The comment is right that all four are driveable and wrong if read as four ACP speakers, so
  the fix worth making is to say *which* of the four need an adapter and to name the command for each.
  Harmless as prose; misleading as an invitation to type `claude acp` or `codex acp`.

  **Being in the ACP registry is not evidence that a harness speaks ACP itself.** The registry is a list of
  *entry points*, and it puts first-party modes and adapters in one array with no field distinguishing
  them — `codex-acp`'s own `description` reads "ACP adapter for OpenAI's coding assistant" and its
  `distribution` is `npx @agentclientprotocol/codex-acp`, yet a reader scanning only the *names* column
  sees "Codex" next to Cursor and Gemini CLI and infers a native `codex acp` that does not exist. Classify
  a harness from its registry **description and distribution fields**, never from its presence in the list;
  the same trap makes `pi-acp`'s entry read as first-party Pi.

## 4. What is NOT claimed here

- **Nothing was built.** No code, no ADR, no preset. This file is the ruling and the measured
  per-harness facts; the presets and the registry-catalog idea in §2 are recorded as the open,
  unblocked work, not as a plan.
- **No harness was run.** The ACP rows are documentation and registry claims read on 2026-12-14, not
  conformance results from this app. A harness appearing in the registry says it speaks ACP; it does
  not say it speaks *our* subset of it.
- **Per-Space harness selection is not "impossible", it is answered.** §1.3 records the seam and its
  baselined cost, and the shipped guard a reverser would reuse rather than rebuild. Reversing the
  ruling needs an argument against ADR 0066's placement rule; the picker work is the small half
  *for a Session with no tenant in the way*. What §1.3 does NOT price is the other half — what the
  three restricted tenants get when a Space default reaches them, which is an open question, not a
  measured cost.