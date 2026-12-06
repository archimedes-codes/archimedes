---
status: current
last-verified: 2026-12-05
verified-by: "5 researcher angles (4 local code reads, 2 web passes) against `main` at `73a47ea6077466635d6cb930f6c66e8654ab3790` (v0.17.1, 2026-12-04), plus a first-person re-read by the orchestrator of every load-bearing claim: `appView.ts`, `appView.test.ts`, `appMode.ts`, `ModeSwitcher.tsx`, `App.tsx`'s view chain, `mail_session.rs:25-70`, `session/isolation.rs`, `session/mod.rs`'s `SessionStartOverrides` + guards, and the pinned engine's `worker/core.rs` + `harness/dispatch.rs`. Engine internals: `fulcrum-harness` **0.8.0** is the only copy vendored on this machine (the pin is 0.12.1); one angle re-fetched 0.12.1 from static.crates.io and reports SHA256 `0e41bbad44e49cc2155746ca4cf57631245db84e80c788cb489edc1e506a1e6f`, matching `Cargo.lock`. Engine line numbers are VERSION-FUZZY — see Gaps. Web: OWASP LLM Top 10 2025 + Agentic Top 10 2026, Greshake et al. 2302.12173, Beurer-Kellner et al. 2506.08837, Invariant Labs MCP tool poisoning, Willison's lethal trifecta, Anthropic sandboxing + containment posts, Claude Code / Codex / Cursor / Cline / Roo / aider / Copilot / Devin / ChatGPT / Claude Projects docs. Rust and TypeScript were READ, not executed — no test was run for this report."
task: tsk_03cd079a-e877-4b55-9baf-9534486734c2
decisions: D1-D5 answered from the evidence below; D6 (surface = third AppMode segment) recorded from the owner in the research session of 2026-12-05 — approved intent, not a finding.
---

# A "Chat" area is the third **narrowed session tenant**, not a new architecture

**Dated point-in-time record.** Every count, line number, and ledger figure here is a dated coordinate true of `73a47ea`, not an anchor. Re-derive from the paths, symbols, and test names this file carries rather than from any hash — this repo squash-merges, and `AGENTS.md`'s census rule ("take the instrument, not the figure") applies throughout.

## Executive Summary

**The card's grounding is stale, and the stale part is the part it called hard.** The brief was written against `ec5f4f3`; `main` is 50 commits later at `73a47ea` (v0.17.1). Three of its load-bearing premises are now false:

| Brief's claim | Reality at `73a47ea` |
|---|---|
| "There is no 'Mail' area today" | **Mail mode shipped** (#245; ADRs 0130, 0131, 0132) as a second top-level **mode** |
| The five labelled buttons in `SpacesList` are the navigation | Superseded: `src/components/ModeSwitcher.tsx` renders `spaces \| mail \| settings` at the top of the sidebar; **ADR 0095 amended** in this pull |
| "'no write / no codemode / no bash in this area only' **needs a per-Session tool allowlist on the start path**, not a Settings change. `start_session(cwd)` has no such parameter" | **It exists.** `SessionStartOverrides { system_prompt, enabled_tools, subagent_enabled, skip_upsert_space }` (`src-tauri/src/agent/session/mod.rs:375-393`), consumed at the one production `StartEnv` construction site (`mod.rs:1551-1580`) |

**The decisive finding: this project has already built the requested feature twice.**

- A **Mail Session** (ADR 0132) is exactly the card's shape: a dedicated `<app_data_dir>/archimedes/mail-workspace/` canonical `cwd`, a custom system prompt that bypasses `build_main_prompt`, a narrowed tool allowlist with **no `bash` and no filesystem tools**, zero `upsert_space`, and exclusion from the coding session list and from Settings → Detached.
- The **Task Assistant** (`src-tauri/src/agent/session/task_assistant.rs`, shipped in the commit that also added the per-Space Task Assistant sidecar) is a **second tenant on the same seam**, and its divergences are the evidence for which parts of the shape are essential and which are mail-specific.

Both tenants add roughly five lines to `session/mod.rs` each (`git show` of the Task Assistant commit: `mod isolation;`, `mod task_assistant;`, a 4-line `list_sessions` retain, one guard call). `agent/session/builder.rs` is untouched by either. **The start path is genuinely factored.** The work is a third tenant, and the interesting questions are (a) what goes in its allowlist, (b) which of ~19 enumeration sites must learn about it, and (c) which surface it mounts on — not how to build per-session tool policy.

Two of the five open decisions the card lists are **already ruled by shipped code**; one more is answered by the existence of the Task Assistant; and the enforcement question has a **verified** answer with one real caveat (§5). The research also surfaced **four pre-existing defects**, two of which are durable docs stating a security-relevant allowlist incorrectly (§9).

---

## 1. The template, as shipped

### 1.1 The shared seam

`src-tauri/src/agent/session/mod.rs:375-393` — `struct SessionStartOverrides` (**not `pub`**, reachable only from `agent::session`'s own children), with `default_main()`. The two entry points both take it:

- `establish_worker_session(cwd, resume: Option<ResumeCtx>, overrides, sink)` — `mod.rs:1470-1476`
- `resume_worker_session(session_id, cwd, overrides, sink)` — `mod.rs:1400-1405`

The fold that makes narrowing real (`mod.rs:1551-1580`):

```rust
let enabled_tools = overrides.enabled_tools.or_else(|| {
    if settings.enabled_tools.is_empty() { None } else { Some(settings.enabled_tools.clone()) }
});
let space_trusted = !overrides.skip_upsert_space && db.space_trusted(&cwd).unwrap_or(false);
```

`skip_upsert_space` has exactly two effects: `mod.rs:1558` (`space_trusted`) and `mod.rs:1712` → `record_session(&info, skip)` → `mod.rs:1335` `if !skip_upsert_space { db.upsert_space(…) }`.

The comment at `mod.rs:1638-1662` states the property that makes this safe to extend: *"this is the ONE production `StartEnv` construction in the desktop, and `start_session` and `resume_session` BOTH reach it … there is no second resume path to remember."*

### 1.2 The two reference allowlists (verbatim)

`MAIL_SESSION_TOOLS` — `src-tauri/src/agent/session/mail_session.rs:32-50`, **17 names**:

```
list_mailboxes, search_mail, get_conversation, get_message_attachment,
save_mail_draft, organize_mail, list_spaces_context, link_mail_to_space,
list_board, get_task, create_task, edit_task, get_artifact, write_artifact,
web_search, fetch_content, get_search_content
```

Its doc comment (`:26-30`) names the exclusions *with their reasons*: `bash`, all filesystem tools (`read`, `write`, `edit`, `find`, `grep`, `ls`, `sudo_exec`), `subagent`, `codemode`, `mcp`, and `ask` — the last *"so the Mail sidecar cannot deadlock on an unmounted `AskQuestionCard`"*, a frontend-mounting fact, not a security one.

`TASK_ASSISTANT_TOOLS` — `task_assistant.rs:35-50`, **14 names**:

```
list_board, get_task, create_task, edit_task, move_task,
get_artifact, write_artifact,
read, find, grep, ls,
web_search, fetch_content, get_search_content
```

Both use a byte-identical `effective_*` helper (`mail_session.rs:55-69`, `task_assistant.rs:56-69`): empty settings list ⇒ the whole const; otherwise **const-ordered intersection**. Note this is *stricter* than the global `[]`-means-ALL rule — a narrowed tenant can never be widened by a permissive Settings value.

### 1.3 The 40-step checklist

Angle 1's full extraction is the operational deliverable. The invariant core — the steps both tenants perform and a third must not skip:

| | Step | Mail | Task Assistant |
|---|---|---|---|
| 1 | Decide the `cwd`: dedicated app-data dir **or** an existing Space | `mail/service.rs:93-95` | `task_assistant.rs:156-159` |
| 2 | Own the cwd behind an accessor: create-then-canonicalize + a **non-creating** `Option` variant + a two-spelling matcher | `mail/workspace.rs:29-88` | n/a |
| 3 | `mod <tenant>_session;` in `session/mod.rs:70-76` | `:73` | `:76` |
| 4 | `pub const <T>_SESSION_TOOLS` + doc naming exclusions and *why* | `mail_session.rs:26-50` | `task_assistant.rs:27-50` |
| 5 | `pub fn effective_<t>_tools(settings_enabled)` — empty ⇒ all, else const-ordered ∩ | `:55-69` | `:56-69` |
| 6 | `build_<t>_system_prompt`; route third-party text through the escaper | `:72-98` + `mail/ai_actions.rs:87` | `:71-109` |
| 7 | Per-entity context read **inside `spawn_blocking`** | `:152-190` | `:165-169` |
| 8 | `SessionStartOverrides { system_prompt: Some, enabled_tools: Some(effective_…), subagent_enabled: false, skip_upsert_space: true }` | `:193-198` | `:172-177` |
| 9 | `establish_worker_session(cwd, None, overrides, sink)` | `:200-202` | `:179` |
| 10 | **After** the Worker exists, write the marker row, in `spawn_blocking` | `:203-227` | `:180-186` |
| 11 | Link table: prefer `archimedes.db` + `REFERENCES sessions(id) ON DELETE CASCADE` | `mail/db/mod.rs:196-204` (cross-DB, **no FK** — weaker) | `db/mod.rs:1134-1140` |
| 12 | `…_session_ids() -> HashSet<String>` for the filters | `mail/db/blobs.rs:92-101` | `db/task_assistant.rs:83-92` |
| 13 | `resume_<t>_session`: assert tenant **first**, re-apply `enabled_tools` + `subagent_enabled: false` + `skip_upsert_space: true`, `system_prompt: None` | `:231-258` | `:197-236` |
| 14 | **Guard A** — refuse the tenant through the coding resume path | `session/isolation.rs:14-47` | `isolation.rs:51-75` |
| 15 | Wire Guard A into `resume_session` **before** `resume_native_session` | `mod.rs:1941` | `mod.rs:1942` |
| 16 | **Guard B** — refuse a non-tenant through the tenant resume path | `mail_session.rs:268-296` | folded into `task_assistant.rs:205-218` |
| 17 | Fail **open** when the tenant's service/db is unwired | `isolation.rs:17-20` | `isolation.rs:52-54` |
| 18 | Exclusion in `list_sessions` (id set + cwd backstop) | `mod.rs:1789-1812` | `mod.rs:1789-1792` |
| 19 | The **same** exclusion in `session_recency_rows_filtered` | `commands/history.rs:391-405` | `history.rs:387-390` |
| 20 | Three `#[tauri::command]`s + three `_inner` cores + `generate_handler!` entries + TS wrappers **in the same commit** | `mail/ai.rs:94-125`, `lib.rs:735-737` | `task_assistant.rs:40-70`, `lib.rs:695-697` |
| 21 | A store that never touches the Spaces session store | `src/store/mailAi.ts` | `src/store/taskAssistant.ts` |
| 22 | Tests: allowlist names exist + forbidden verbs absent; `[]`-means-all + intersection drops user-enabled forbidden tools; prompt content + breakout escaping; cwd + `list_spaces().is_empty()` on **start and resume**; both cross-resume directions; key-set parity | `mail_session.rs:472-805` | `task_assistant.rs:329-515` |
| 23 | Integration test over real IPC, seeding both rows directly | `tests/mail_ipc.rs:255-377` | **— (gap)** |
| 24 | ADR + `CONTEXT.md` glossary entry with `_Avoid_` | ADR 0132, `CONTEXT.md:520-522` | **— (gap)** |

**Divergences that are mail-specific** (do not copy blindly): the dedicated workspace directory and all of `mail/workspace.rs`; the cwd-backstop second marker and the crash-window tests; `WorkspaceCwdKeys`' two spellings; the cross-DB link table and its `kind` column; the explicit `delete_mail_sidecar_sessions` cleanup (the Task Assistant gets this from the FK); `<untrusted_email_content>` wrapping; `single_turn.rs` quick actions.

**The load-bearing divergence is step 1 — dedicated dir vs shared Space.** It determines whether a crash-proof second marker exists at all, whether the tenant can ever become a Detached session, whether a Space tab can be opened on it, whether a write-door guard is needed, and whether `space_trusted` can ever be true. Everything else follows from a much smaller decision.

---

## 2. Decision 1 — read tools: **out**

The card frames this as "a chat that can look but not touch, versus zero tools." The evidence says keeping `read` does not buy "look," it buys the disk:

- `FilePolicy` **defaults to `Allow` in all three directions** — `config.rs:783` `file_policy_defaults_to_allow_in_every_direction`; `CONTEXT.md`'s *Beyond-boundary policy* entry says the same.
- The Boundary **is** enforced for reads and the enforcement is correct (`harness/loop/gate.rs:439` `direction_boundary(Read)` → `read_boundary`; `boundary.rs:118-131` `read_roots(cwd)` = canonical cwd first, then the user/space skill and agent dirs; fail-closed on an empty root set).
- **But** `decision_for` short-circuits (`policy.rs:163`: `if !beyond { return Allow }`, and `beyond=true` with `Allow` ⇒ `Allow`), and `boundary::executor_roots(Ask|Allow)` **widens to `[cwd, "/"]`** (`boundary.rs:235`).

So at the shipped defaults, `read` takes any absolute path on the machine, silently, with no prompt — `~/.ssh/id_rsa` included. ADR 0030 states it outright: *"Out of the box an Archimedes agent reads, writes, and runs commands anywhere on the machine, with no prompt and no denial."* The external evidence converges hard on this point (§7, esp. Anthropic's own sandboxing doc: `denyRead` "doesn't stop the `Read` tool").

**Verdict: exclude `read`/`find`/`grep`/`ls`.** They are not read-confinement, and a folder-less chat has no repo to read anyway — the tools would have nothing legitimate to do. Mail agrees (zero filesystem tools). Note that the Task Assistant keeps `read/find/grep/ls` **and** `web_search/fetch_content` in one allowlist: under Willison's lethal-trifecta test that is private-data-read plus egress in a single session. That is a **pre-existing gap in a shipped tenant**, worth its own card; it is not a reason to replicate the pattern in Chat.

## 3. Decision 2 — board verbs: **out, and the question is already answered**

The card's worry was that `write_artifact` "is arguably not file write." Verified, it is not:

- **Zero** filesystem writes in `src-tauri/src/agent/host_tools/exec/*.rs` (grep for `fs::write` / `File::create` / `OpenOptions` / `create_dir` — no hits).
- `write_artifact` → `INSERT INTO task_artifacts`; content lives in the database (`storage/db/artifacts.rs:190`).
- `spec_path` is a **TEXT column** (`db/mod.rs:1003`, `rows.rs:456`) written by `UPDATE … spec_path = CASE…`; it is **never opened, canonicalized, or resolved**. A label, not a path.

So the premise is right and the conclusion still goes the other way: **the board-verbs-in-a-chat product already exists — it is the Task Assistant** (`list_board`, `get_task`, `create_task`, `edit_task`, `move_task`, `get_artifact`, `write_artifact`). Building a board-capable chat inside Chat would fork one tenant into two and split the board verbs across two surfaces.

**Verdict: Chat is the no-board tenant.** One caveat for any allowlist that *does* include board verbs: `mark_done` **advances a real board card** (`exec/session.rs:163-206`) — an externally-visible, practically-irreversible side effect, though anti-spoofing is solid (params read for `outcome` only; a Subagent's call is refused outright).

## 4. Decision 3 — where Chat sessions live: a dedicated `chat-workspace/`

ADR 0132 already weighed and **rejected** the cwd-less session: *"requires an engine crate change, new protocol/startup invariants, and a `crates.io` release to solve a problem already handled cleanly by a dedicated empty directory plus `StartEnv.enabled_tools`."* That ruling stands and nothing has changed it.

The dedicated directory buys one thing that is easy to miss and hard to retrofit. **The marker row is written *after* the Worker exists** (template step 10), so a crash between `establish_worker_session` and the marker write leaves an ordinary-looking `sessions` row whose only evidence of being a tenant session is its `cwd`. `mail_session.rs:734-805` (`mail_workspace_cwd_hides_a_session_whose_sidecar_marker_was_never_written`) asserts the premise (`!mail_sidecar_session_ids().contains(id)`) and then asserts the cwd backstop holds. **`cwd` is the only marker present early enough to be a crash-proof backstop** — and a shared-Space cwd carries no discriminating information, so the Task Assistant structurally *cannot* have that test.

Prefer the Task Assistant's **link-table shape** for the marker itself: `task_assistant_sessions` lives in `archimedes.db` with `REFERENCES sessions(id) ON DELETE CASCADE` (`db/mod.rs:1134-1140`), so it cannot leak, cannot drift, and needs no hand-written cleanup — all three of which the cross-DB `mail_sessions` table pays for (`mail/archimedes_sessions.rs:3-9` names the crash window as its own cost). `db/mod.rs:1180` explains why `sessions.cwd` carries no FK (a `delete_space` cascade would eat a person's workflow); a session→marker FK has no such hazard, and `db/tests/task_assistant.rs:74-88` pins the cascade firing.

## 5. Decision 4 — enforcement layer: the existing override is sufficient

**No new wire is needed.** `enabled_tools` is read at three sites and a denied name is removed from what the model is shown, with the call path re-checked. The real composed surface is **36 names** — 19 engine (`fulcrum-harness`'s `harness/tool_specs.rs:79`) + 17 host (`agent/host_tools/specs.rs`) — not the 27 in the brief; `host_tools/tests/surface.rs:105` asserts 36 against a hand-spelled literal.

Escape-hatch verdicts, ordered by severity:

| Hatch | Verdict | Evidence |
|---|---|---|
| `subagent` + the explicit `tools:[…]` param | **OPEN if the tool is kept.** The Parent rung is passed **verbatim and never gated** (`harness/launch.rs:410-416`; `tools_refused` → `OverrideSource::Parent => None`; pinned by `the_explicit_param_is_never_gated`), and a bare `subagent({task, tools:["bash"]})` with no `agentName` short-circuits at `resolve_launch:612`. The child re-reads the same all-`Allow` `file_policy`, so no prompt follows. | **Closed by the template anyway, twice over:** `subagent_enabled: false` ⇒ `IpcDispatcher` is never constructed (`worker/core.rs:331`) ⇒ `dispatch_subagent` returns `"subagent dispatch is not available in this session"` (`harness/dispatch.rs:285`, **first-person verified**); and omitting `subagent` from the allowlist drops it from advertising. **Do not keep `subagent` in a Chat allowlist.** |
| `mcp` | **OPEN if kept.** MCP server tools have no `ToolSpec` and no executor — invisible to `advertised_tool_specs`, to `narrow`, and to `POLICIED_TOOLS` (`gate.rs:14`). `is_tool_enabled` (`dispatch.rs:197`) is exact-match `any()`: **no wildcard, no `server:*` syntax.** Servers ride the envelope app-wide (`mod.rs:1622`); `SessionStartOverrides` has no MCP field. `disabled: true` per-server is the *only* switch (`docs/features/mcp-known-gaps.md:138`). Reachable from inside a codemode script too (`codemode.rs:1103` special-cases `mcp` before the `script_access` check). |
| `codemode` | **CLOSED if excluded** — correcting the brief's implication. `dispatch_tool` checks `is_tool_enabled` (`loop/tools.rs:102`) *before* the `match`, so the `"codemode" =>` arm is unreachable; and **`CodemodeEngine::new` is called per-invocation inside `exec_codemode` (`codemode.rs:655`), so excluding the name means QuickJS is never constructed at all.** Defense in depth verified: `callable_specs` builds `tools.*`/`ALL_TOOLS` from the already-filtered `advertised_specs`; `run_nested:1031` re-checks `is_tool_enabled`; `dispatch_nested:1111` re-checks `script_access`. |
| `read`/`find`/`grep`/`ls` | **OPEN by default** — the widest real hole, and it is §2. An allowlist keeping `read` is not a read confinement. |
| `sudo_exec` | **CLOSED by name.** Engine loop-internal arm, **not** in `POLICIED_TOOLS` (`turn.rs:1381` — its own confirm prompt is "the only human decision in its path"). It is the **only** process spawner in the app besides `bash.rs`: grep of `host_tools/**` and `mail/**` for `Command::new`/`std::process`/`spawn`/`powershell`/`cmd.exe` returns zero hits. |
| `ask` | **CLOSED for privilege escalation.** The brief's premise was a category error — `ask` is an **engine** loop-internal arm, not a host verb, and it cannot forge an approval: `ask_flow` reads `pending_bridge` (`loop/tools.rs:216`) while `gate_tool` reads `pending_permissions` (`gate.rs:642`) — **two distinct maps, two distinct channels**. The FilePolicy prompt's options are Rust-fixed (`permission.rs:155-190`). Residual: a model can phrase a question that leads a human to click **Allow** on the real prompt after it — human-factors risk, and the reason both tenants exclude it. |
| Board / mail mutation verbs | **CLOSED (DB-only)**, with the `mark_done` caveat in §3. |
| Skills | **CLOSED as an exec grant, and the drop is automatic.** `harness/prompt.rs:131-144` emits the `<skills>` section only if the advertised set contains `read_skill`, else `read`, else `bash` — all three absent ⇒ **no `<skills>` section at all**, gated on the *filtered* spec list (`worker/core.rs:512`). Separately, a custom `system_prompt` bypasses `build_main_prompt` entirely (`worker/core.rs:489` vs `:505-519`), so a narrowed session drops **both** `<skills>` and `<project_context>`. **Incidental, not designed, and unpinned** — good that it removes the channel by which a skill file says "run this shell command," bad that nothing asserts it and that it also silently drops legitimate project instructions. |

`POLICIED_TOOLS` — **exactly seven** (`harness/loop/gate.rs:17-25`): `bash`→Shell; `read`/`find`/`grep`/`ls`→Read; `write`/`edit`→Write. A narrowed session still passes the gate for whatever survives its allowlist, but at all-`Allow` the verdict is `Allow`, so **in practice a default install prompts for nothing.** Narrowing `enabled_tools` is a **capability** control, never a **consent** control (ADR 0127 says so in those words).

**Minimal safe Chat allowlist (satisfiable, all names verified present in the 36):**

```
web_search, fetch_content, get_search_content, specstream_search, manage_todo_list
```

with `subagent`, `mcp`, `codemode`, `ask`, `sudo_exec`, `bash`, `write`, `edit`, `read`, `find`, `grep`, `ls` and every board/mail verb excluded. `ask` and `manage_todo_list` are engine names, both real — add them deliberately: `ask` only if a Chat area mounts an `AskQuestionCard` (Mail's exclusion reason is the unmounted card, not security), `manage_todo_list` only if it mounts a Checklist. **Excluding `subagent`, `mcp`, and `codemode` is not optional** — the first is a `bash` escape, the second is a filesystem/exec escape, and the third is only a hole if it survives.

## 6. Decision 5 — do Chat sessions appear in the Session list: **no, and getting this wrong is a data-loss bug**

An unfiltered chat row, mechanically (`src/store/sessions.ts:510` `storedSessionIds = historySessions.filter(s => s.cwd === space.path)`):

1. **Vanishes from the sidebar** — no Space tab matches `chat-workspace`, so it renders nowhere. No error.
2. **Appears in Settings → Detached** (`sessions.ts:614-645` `detachedSessions` = `!spacePaths.has(s.cwd)`), where `DetachedSessionRow` prints the raw cwd (`SessionsSection.tsx:78`), **Reopen Space** calls `addSpace(row.cwd)` (`:232`) and opens the internal app-data directory as a user tab, and **Clear all** (`:203`) **bulk-deletes every chat transcript behind one confirm.**
3. Is labelled `"chat-workspace"` — `titleFor` (`src/lib/sessionTitle.ts:38-46`) falls back to `basenameOfPath(cwd)` with no title and no transcript.

That is ADR 0132's own words about Mail: *"Clear all would silently wipe Mail Session transcripts alongside closed Spaces."*

The hiding must happen **upstream in Rust** — `src/lib/storedSessionRows.ts` partitions on `archived` + live ids with **no cwd filter at all**, so a chat row that reaches `listSessions` gets filed into the store's lists regardless.

### The blast radius

**Must change:** `session/mod.rs:1941-1943` (third guard) · `mod.rs:1789-1812` (`list_sessions`) · `commands/history.rs:381-408` (`session_recency_rows_filtered`) · `session/mod.rs:70-76` (`mod`) · `storage/db/mod.rs` SCHEMA + mod list + `pub use` (the link table) · `commands/mod.rs` + `lib.rs:506` handler block (3 entries) · `session/isolation.rs` · a TS wrapper module with **literal** `invoke("name", …)`.

**Must check:** `mail/space_index/mod.rs:102-109` (§9) · `commands/mail/links.rs:75-81` (`resolve_space_dir`'s write door) · `storage/db/migrations.rs:282-300` (§9) · `host_dispatch.rs:58` + `host_tools/tests/surface.rs` (only if Chat adds a host verb) · `tests/mail_ipc.rs:72-88` (its hand-maintained local handler list).

**Gates:** `scripts/check-commands.sh` refuses commands-without-wrappers **and** wrappers-without-commands (no allowlist arm for the second direction), and `make check` runs neither — CI only. `check-file-size.sh` refuses a **new** file at 801 code lines with no ledger entry; `mail_session.rs` is 806 raw of which ~410 are its inline test module, so a Chat file that mirrors it lands within ~90 lines of an unbaselined red, while `task_assistant.rs` at 515 raw is the shape that stays clear. `session/mod.rs` is **baselined at 1586 code lines** — zero headroom without a `--update` diff. `agent_layering_census.rs` pins `TEST_SIDE_HITS = 3`: safe **iff** a Chat test under `agent/` does not name `crate::commands::` (the mail suite's note at `mail_session.rs:795-798` exists precisely to stay inside that budget).

**Not affected (verified):** `storedSessionRows.ts`, `detachedSessions`, `set_session_archived`, `delete_session`, `reorder_sessions`, `retention.rs`, the message reads.

## 7. External prior art — the rules it imposes

| Product | Restricted mode | Tool set kept | **Enforcement layer** | Documented bypass |
|---|---|---|---|---|
| Claude Code | `plan`; `--disallowedTools`; `permissions.deny` | reads + read-only shell + plan-file write | Permission-rule engine at call time; **tool-list** only for bare-name deny | Plan mode's blocks "don't hold" in interactive terminals with bypass available; subagent start needs no approval; hooks/plugins/MCP still run under `--restricted` |
| Codex CLI | `read-only` / `workspace-write` / `danger-full-access` | tools always present; the sandbox restricts **reach** | **OS sandbox** (Seatbelt / bubblewrap+seccomp / MXC) + a *separate* approval dial | `node_modules` writes execute **outside** the sandbox; `require_escalated` lets the *model* ask for unsandboxed execution |
| Cursor | **Ask** | read/search only, no edit, no terminal | **Tool-list** + Run Mode + OS sandbox for shell | "Auto-review is **not a security boundary**"; a failed sandboxed command may be retried **outside** the sandbox; default Read Access = System |
| Cline / Roo | Plan vs Act | docs claim reads only | **Historically prompt-only** (Cline); **per-mode tool-list** (Roo `Ask` = `read`,`mcp`) | Cline #4387 + ≥7 sibling issues: *"tool restrictions rely solely on system prompt instructions that models frequently ignore,"* worst after mode switches and near context limits |
| aider | `--chat-mode ask` | reads + repo map | **Code layer** — `AskCoder.get_edits() → []`, so nothing is parsed to write | `--no-auto-commits` ≠ read-only; `/add` silently converts a read-only file to editable; `--yes-always` auto-approves |
| Roo Code | built-in modes | `Ask` = `read`, `mcp` only | per-mode tool-list | a checked-in `.roomodes` re-grants `edit`/`command`; no OS sandbox documented |

**Rules this imposes on the Chat design:**

1. **Remove the tool from the list; do not merely change prompting.** Claude Code redirects `--allowedTools` → `--tools` "to restrict which tools are available"; a bare-name deny "removes the tool from Claude's context entirely." Archimedes already satisfies this: `advertised_tool_specs` applies `enabled_tools`, so a denied name is invisible. **This is the correct layer and it is already the shipped layer.**
2. **Never let a restricted mode's guarantee rest on the system prompt.** Cline is the documented failure case with eight-plus tracked issues. Prefer designs with *no handler at all* — aider's empty edit parser, Cursor's Ask strip. Archimedes' analogue is `subagent_enabled: false` (no dispatcher object exists) and excluding `codemode` (QuickJS never constructed).
3. **A tool allowlist without a matching `filePolicy` tightening leaves everything reachable that survives the allowlist** (§2). Anthropic: *"effective sandboxing requires both filesystem and network isolation. Without network isolation, a compromised agent could exfiltrate sensitive files like SSH keys."*
4. **Never co-exist a private-data read tool with an egress tool in one allowlist** (OWASP LLM06's worked attack is exactly read-mail + a send-capable plugin + indirect injection; Willison's trifecta defines egress to include any HTTP request, image load, or clickable link; MCP tool poisoning shows a plain file-read plus a tool-argument return is a *complete* exfil channel with zero network tools). This is the rule the Task Assistant's current allowlist sits on the wrong side of.
5. **Enumerate the side doors a tool list cannot close: subagents, MCP, hooks/plugins, mode-switch flags.** Every vendor surveyed has at least one; Archimedes' are the ungated explicit `tools:` param and MCP's invisibility to both read sites — and both are closed only by *omitting the tool*, which is why §5 calls their exclusion non-optional.
6. **OWASP LLM06: "avoid open-ended extensions"** — *"run a shell command, fetch a URL"* — in favour of granular ones. Chat's allowlist should be the shortest list that does the job; `fetch_content` is the one entry that is open-ended by that definition, and it is the one worth a product decision.

## 8. Decision 6 (owner's steer) — the surface, and what it costs

**Owner chose: Chat as a third `AppMode` segment, like Mail.** The verified cost of that choice, so the plan inherits it rather than rediscovering it:

- `src/store/appMode.ts:3` `AppMode = "spaces" | "mail"` → add `"chat"`. `modeForLaunch(primaryMode, mailEnabled)` and `modeAfterSettingsChange(...)` are two-mode functions and need re-deriving; `modeChosen` is load-bearing (its comment records a real bug where `mode !== "spaces"` could only ever see a click on MAIL — Greptile caught it).
- `src/components/ModeSwitcher.tsx:32` `Segment.key = "spaces" | "mail" | "settings"` is **exhaustive**; `:119` `const segments = [...workspace, settings]`; **`:132` is `segments.length === 2 ? "grid-cols-2" : "grid-cols-3"` — a fourth segment silently renders 4-in-3.** "Settings third and last always" survives; the `unreadMailCount` badge pattern has a per-segment analogue.
- `settings.primaryMode` (`src/lib/tauri/types.ts`, `GeneralSection.tsx`) gains a third `SelectItem`, and `modeForLaunch`'s "a disabled Mail wins over a `primaryMode` of mail" rule needs a chat analogue — that rule exists so the app can never open into a mode whose button does not exist.
- `src/App.tsx`: the chain is `view === "settings" || onboardingOpen` → `mode === "mail"` → `view === "board"` → `view === "workflows"` → workspace (`:656-957`, second render chain at `:851-907`). Mail is a **full ternary arm** (`:856-857`), so a Chat arm follows it. `sheetMounted` at `:957` reads `mode === "spaces" && view === "workspace" && !onboardingOpen` — a third mode must be decided there explicitly.
- `src/lib/appView.test.ts:33-53`: `ALL_VIEWS` is `satisfies Record<AppView, true>` and `expect(VIEW_NAMES).toHaveLength(4)` with the comment *"If a fifth arm ever needs a door, this is the line that has to be re-derived."* **A third `AppMode` does NOT touch this** — that is the point of the two axes. `App.test.tsx` per-arm cases and an `App.chat.test.tsx` following `App.mail.test.tsx`'s convention (ADR 0113 mirror-test-tree) are the runtime pins; note `App.test.tsx` is already past the 1000-line test-class gate, so new cases belong in the mirror file.
- The alternative that costs none of the above is the **sidecar** pattern (`MailSessionSidecar.tsx`, `TaskAssistantSidecar.tsx`) — recorded here because the evidence says it is materially cheaper, and the owner's choice is a product call about discoverability, not a claim about cost.

## 9. Pre-existing defects found (all verified; none caused by this feature)

1. **Two durable docs misstate a security-relevant allowlist.** `CONTEXT.md:521` and `docs/decisions/0132…:12` both say the Mail allowlist is *"mail host tools + space-context + board + `ask` + web"*. **`ask` is not in `MAIL_SESSION_TOOLS`** — `mail_session.rs:29-30` names it as deliberately excluded and `:507-516` lists it on the forbidden list. A Chat author copying the ADR's phrasing would mis-specify the allowlist. (ADR 0132 is append-only for a merged ADR, so this is a dated correction note, per ADR 0127's own precedent.)
2. **`mail/space_index/mod.rs:102-109` bypasses both filters** — raw `db.list_sessions(false)` and `db.session_recency()`. Incidentally safe for Mail (its cwd is never a `space.path`, and output is grouped by `space.path`), but it is **already leaking Task Assistant session titles** into `list_spaces_context`'s `recent_sessions`, because a Task Assistant cwd *is* a Space path. A Chat session in a Space would leak identically. `mail/workspace.rs:5-16` claims to name all its consumers; this reader is not among them.
3. **The Task Assistant has no ADR, no `CONTEXT.md` entry, and no integration test.** Zero hits for "Task Assistant" across `CONTEXT.md`, `AGENTS.md`, and all of `docs/`. The Detached exclusion is therefore pinned end-to-end for one of the two shipped tenants only. `docs/decisions/0131` is **duplicated** (`0131-draft-only-agent-mail-host-tools.md` and `0131-the-accent-is-not-a-text-colour.md`) — pre-existing, and AGENTS.md's ADR-collision rule already anticipates collisions.
4. **No test pins the `list_sessions`/`session_recency` key-set parity for a third tenant.** `db/sessions.rs:281-285` calls that equality *"the contract"*; the two existing parity tests exercise Mail and Task Assistant. Add a Chat clause to one function and not the other and both stay green.
5. **`storage/db/migrations.rs:282-300` `backfill_spaces_from_sessions`** runs `SELECT DISTINCT cwd FROM sessions` unfiltered and inserts `spaces` rows. Gated on "`spaces` did not exist before SCHEMA ran", so fresh installs are safe; an upgrade-from-ancient install would register `mail-workspace` (later `chat-workspace`) as a Space. Latent, not live.
6. **`mail_sessions.kind` has no CHECK constraint** (`mail/db/mod.rs:196-204`) — enforcement is Rust-only (`blobs.rs:42-47`), and `mail_sidecar_session_ids()` hardcodes `WHERE kind = 'mail_sidecar'`, so a third kind would be silently un-excluded. Another reason to use the Task Assistant's table shape, not Mail's.
7. **The unpinned half of the tool-security pins.** (i) disabled ⇒ not *advertised* is pinned (`worker_e2e.rs:398` `assert_advertised_tools`); (ii) disabled ⇒ not *callable* is pinned engine-side (`tools_enabled.rs:20`, `:96`, `:1483`) but **no desktop test drives a disabled tool's call across a real Worker** — and the desktop's composed registry is its own composition, the exact drift class ADR 0102 exists for. Also unpinned: the codemode `is_tool_enabled` line that ADR 0127 calls *"the feature's whole safety property"*, and the `(Fresh, Some(sp))` skills/AGENTS.md drop.
8. **Retention: `is_subagent = 0` transcripts have no bound at all.** `storage/db/retention.rs:352-365` prunes `is_subagent = 1` only; `docs/research/database-size-unbounded-transcript-growth.md:46` measures ~35 MiB/day attributed to *subagent* growth, and ADR 0118 caps closed subagent transcripts at 24 h. **Chat would be the first tenant producing main-session rows at a chat cadence** — many more sessions/day, with no Space to organize them into. ADR 0130's *"grows `archimedes.db` unboundedly"* argument applies to Chat's transcripts more strongly than it applied to Mail's, because chat transcripts land in `archimedes.db`'s `messages`/`native_messages` whichever link table is used. **This is a real design input, not an afterthought.**

## 10. Gaps / what remains unknown

- **Engine line numbers are version-fuzzy.** Only `fulcrum-harness` **0.8.0** is vendored on this machine; the pin is **0.12.1**. One angle re-fetched 0.12.1 and reports a SHA256 matching `Cargo.lock`, but the orchestrator's first-person verification of the two claims that matter most (`worker/core.rs`'s `env.subagent_enabled.then(…)`, and `dispatch.rs`'s `let Some(dispatcher) else` refusal) was read **in 0.8.0**. Both are structural, both are load-bearing on the security argument, and neither has been re-read in 0.12.1 by the orchestrator. **Re-verify against 0.12.1 before writing the Rust test that asserts the refusal string.**
- **Whether any connected MCP server in a real deployment exports a filesystem/exec tool.** The mechanism is open regardless (§5); the payload is unmeasured. Closing it needs the live `settings.json` `mcpServers` set plus each server's `tools/list`.
- **Whether any installed agent definition ships `tools:` containing `bash`.** Affects `list_agents`' output, not the escape, which needs no definition. Needs `~/.agents/agents/*.md` front-matter.
- **Web-source access dates are inconsistent** (the two angles stamped different dates from the search tool's own reporting). Treat the citations as reachable-as-of-2026-12-05, not as precisely dated. The primary-source claims (OWASP, Anthropic, the two arXiv papers, Cline #4387) are stable documents.
- **Whether `space_trusted` forced false for a Space-scoped tenant is intended.** `mod.rs:1558` derives it from `!skip_upsert_space`; no doc states it as intended and no test pins it for a *shared*-cwd tenant. Irrelevant to a folder-less Chat (its cwd is never a Space), relevant if Chat ever goes Space-scoped.
- **`tests/mail_ipc.rs:72-88` is a fourth hand-maintained registration list** alongside `lib.rs`, `commands/mod.rs`, and `host_tools/tests/surface.rs`. No test asserts the first two agree.
- **No session-kind enumeration exists at all.** `SessionKind`/`session_kind`/`sessionKind` return zero hits repo-wide. The DB's only discriminator is the boolean `is_subagent`; a Chat session is, at the SQL layer, a coding session, and every exclusion is a post-query Rust `retain` that a future query must remember by hand. A `TenantIsolation` trait (`session_ids()`, `matches_cwd()`, `resume_cwd()`) held as a `Vec` on `SessionManager` would collapse the three fail-open-by-omission lists into one registration; the counter-argument is that `mod.rs` is baselined at 1586 code lines, so the generic mechanism costs a ratchet diff that a third copy does not.

## 11. Suggested shape of the work (from the evidence, not a plan)

1. **ADR 0133** — "Chat is the third narrowed session tenant", in ADR 0132's shape (Considered Options / Consequences), ruling on: the dedicated `chat-workspace/` cwd, the allowlist and *why each name is out*, the Task-Assistant-shaped link table with the FK, the two-guard requirement, and the retention answer. Neighbours: 0132, 0127, 0084, 0095 (amended), 0030, 0131. Verify the number against the **directory**, not `git ls-files` — `0131` is already duplicated.
2. **Rust** — `agent/session/chat_session.rs` following the checklist in §1.3; link table in `archimedes.db` with the cascade FK; third guard in `isolation.rs` + its call in `resume_session`; clauses in `list_sessions` **and** `session_recency_rows_filtered` in one commit; three commands + three `_inner` cores + `generate_handler!` entries.
3. **Frontend** — the third `AppMode` segment (§8's cost list), `App.chat.test.tsx` following `App.mail.test.tsx`, ModeSwitcher segment-contract tests including the `grid-cols` arithmetic.
4. **Tests** — the ten semantic pins in §1.3 step 22, plus the two the tree is missing: a desktop-side "disabled tool is uncallable across a real Worker" pin, and a **per-tenant** `list_sessions`/`recency` key-set parity test.
5. **Separate cards, not this one** — the §9 doc corrections (Mail `ask`); the `space_index` filtered-read fix; the missing Task Assistant ADR/CONTEXT entry; the Task Assistant's read+egress allowlist review; chat retention.
