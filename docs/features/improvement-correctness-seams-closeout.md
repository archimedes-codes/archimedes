---
status: live
last-verified: 2026-10-31
verified-by: >-
  read against this tree at `29d9563` (the post-merge gate); the Gate 1 figures are kept as what was measured at the branch's LAST PRE-MERGE CODE/GATE COMMIT (PR (#137)), not silently rewritten (see the two-gate note below and *Corrections on re-derivation* at the end). A THIRD pass (2026-10-31, at the branch's last docs commit, PR (#137)) re-derived the prose rather than the numbers: the `needs-auth` unblock recipe's acceptance claim was FALSE and has been rewritten from a throwaway-worktree implementation (see *Third pass* and the recipe's measured tables), and the Gate 2 commit counts are pinned to `29d9563` instead of `HEAD` — the two branch-side merge coordinates this doc retains as re-run addresses are named and justified under *Re-run coordinates* below
re-verified: >-
  2026-11-20 — three of this recipe's steps were checked against HEAD and **none of them landed as
  written**: `settings_error_kind_spellings_are_frozen` still does not exist in `src-tauri/`, and neither do the
  two command-level pins (`test_mcp_server_a_401_on_an_oauth_server_is_the_auth_kind`,
  `test_mcp_server_a_non_auth_failure_keeps_the_test_failed_kind`), so `mcp_auth_failed` is now frozen by the
  gate at `src-tauri/tests/error_wire_gate.rs` but the 401→auth-kind *routing* is still unproven by any test.
  **CORRECTED THE SAME DAY: the clause that followed — "Step 1 itself did land (`commands/settings.rs:217` maps
  the 401 onto `SettingsError::McpAuthFailed`)" — was FALSE. Step 1 did not land either.** `:217` is the
  `.map_err` on `authenticate_server` inside **`auth_mcp_server`** (declared `:198`), NOT `test_mcp_server`
  (declared `:185`), and `git log -1 -L 217,217:src-tauri/src/commands/settings.rs` dates that line to `eb8ac18b`
  (2026-11-05, "Move the engine into fulcrum-core: harness, tools, mcp, providers, worker"), months before this
  card existed. `test_mcp_server` still ends in the blanket `.map_err(SettingsError::McpTestFailed)` at `:193`
  with no arm for `test_server`'s raw `"needs-auth"` marker before the wrap, and the wrapper at
  `src/lib/tauri/commands/settings.ts:67` still states in prose that `kind` is `mcp_test_failed` for EVERY test
  failure — so the routing (401 → `mcp_auth_failed`) is **unshipped and unproven**, and the new gate freezes the
  *spelling* only, exactly as the body section argues. The instrument trail for all of it is in *"Two other steps
  of this recipe also never landed"* below. The ratchet reason is recorded at the recipe's file-list row 2 and in
  *The missing drift pin*, and that section's code sketch was re-checked: `SettingsError` has 12 variants, not the
  nine the sketch claimed. Re-run in this correction: the three greps this block itself names (the missing
  fourth pin, the two command-level pins), the 12-variant recount, the gate's existence, the
  `src/lib/errors.ts` deletion, and every line number this block or the correction below cites. **No other
  figure in this record was re-run** — the Gate 1 / Gate 2 counts, the probe tables and the marker censuses
  still carry only the measurements they were written from.
---

# improvement-correctness-seams — close-out record

This doc is the **surviving home** for the facts the `docs/roadmap/improvement-correctness-seams-*`
family recorded, because that family is deleted on ship and squash-merge orphans the per-commit hashes
the roadmap cites. It records: the gates, the false findings that survived an audit, the open
`needs-auth` work, and the unblock recipe.

> ### Re-run coordinates — the two revs this doc still names are deliberately NOT re-anchored
>
> **Read this before treating any hash below as a citation.** Exactly two revs survive in this doc, and
> **neither is a citation of a change** — one is the **post-merge gate tree** (33 sites), the other is
> **task09's branch-side merge** (2 sites). Enumerate them with the sweep's own instrument:
> `git ls-files docs/features/improvement-correctness-seams-closeout.md | xargs grep -Eno '\b[0-9a-f]{7,8}\b'`,
> filtered to objects that resolve and are not ancestors of `main`. Each is a **tree-state address**: the
> argument position in a command the reader is told to re-run (`… — re-run at <rev>, same`,
> `measured at <rev>, not at HEAD`, `git rev-list --count <rev> --not origin/main`,
> `git diff --name-only origin/main...<rev> | wc -l`). Both are **branch-side merge coordinates** and both
> are `parents=2` merge commits (`git cat-file -p <rev> | grep -c '^parent'` → **2** for each), which is why
> neither has a `main`-reachable form and why no PR number can stand in for either: the squash-merge that
> would mint that PR number is precisely the operation that erases the tree the rev denotes. Substituting a
> number would delete the only thing that makes those commands re-runnable. They are therefore **deliberately
> retained as re-run addresses and marked historical** — they name branch-side trees that existed and no
> longer exist anywhere, and every figure quoted from one is dated to it rather than asserted at `HEAD`.
> **This repo squash-merges feature branches into `main`** (AGENTS.md, `## Conventions`), so both are
> unreachable from `main` **by construction, not by neglect** — that parent count is the reason — and this
> enumeration is deliberately left uncounted because any total goes stale the moment a mention is added; the
> greps and test names in this doc are the durable instrument (ADR 0125 §2 rank 1). **Every other hash this
> doc used to carry is gone**: all 85 remaining sites were re-anchored to the PR they landed in, which is
> what this doc's own instruction at the commit-inventory table asked for and what ADR 0125 §2 ranks above a
> hash.

> **This doc carries TWO gates.** Gate 1 is the branch's final gate at its last CODE /
> gate commit before `origin/main` was merged in — that commit and the one after it both landed in
> **PR #137**, whose squash is their only `main`-reachable form, so this doc names them by their place in
> the branch rather than by a hash that the squash erased. The branch tip at the moment of the merge was
> one docs commit later (this close-out record, the only commit between them). Gate 2 is
> the post-merge gate at `29d9563` — the tree
> that will actually be squash-merged. Gate 1's numbers are not stale: they are the record of what was
> measured at that pre-merge code/gate commit. They are simply no longer HEAD's numbers. The re-derivation that produced
> Gate 2 also caught figures that were WRONG at every commit — grep artifacts and names that do not
> exist in the tree. Those are corrected in place; the full split (superseded vs wrong) is
> *Corrections on re-derivation* at the end of this doc.


---

## Gate 1 — the final gate at the branch's last pre-merge code/gate commit (PR #137; `main` untouched at the time)

| layer | result |
|---|---|
| rust (src-tauri) | **1,761 passed / 0 failed / 4 ignored** — the baseline at the end of task11 (the last of its 4 `mcp/http.rs` contract-test commits, PR #137) was 1,757; +4 = 3 drift guards + 1 isolation test (re-checked per-commit at Gate 2: task12 commit 3a +53/−50 attrs = the 3 mapper drift guards, task12 commit 3b +1 = the gate-cluster isolation test, task12b +70/−70 = pure move; all PR #137 — the per-commit split is what Gate 2 re-checked, so it is named by task, since the squash erased those hashes) |
| rust clippy | **0 warnings** (`--all-targets`) |
| rust fmt | clean |
| mingw check | `cargo check --target x86_64-pc-windows-gnu --all-targets` — clean (compile-shape only, no wine, no Windows behaviour claimed) |
| frontend (repo root) | `pnpm test` — **157 files / 3,300 passed + 1 skipped** ; `pnpm build` — clean |
| versions | `bash scripts/check-versions.sh` — **versions match: 0.9.1** (re-confirmed at Gate 2 in a worktree checked out at Gate 1's commit — the last pre-merge code/gate commit, PR #137 — the script prints `0.9.1` there) |
| commands | `bash scripts/check-commands.sh` — 46 registered, 45 consumed names, both directions agree (re-run at `29d9563`: unchanged) |

**Branch scale at Gate 1** (vs the branch base `3a2779d`): 59 commits (51 non-merge + 8 task-branch
merges), **104 code files — 53 Rust / 51 TS**,
plus 6 docs — **ADR 0063 amended, ADR 0080 amended, ADR 0086 new**, `docs/features/permissions-model.md`
amended, `docs/features/transcript-diff-channel.md` new, `docs/reviews/2026-10-30-codebase-improvement.md`
new (the 20-finding audit this branch implements) — and `CONTEXT.md`, `scripts/check-commands.sh` (new CI
guard), `.github/workflows/ci.yml`, `package.json` + `pnpm-lock.yaml` (the dead `plugin-opener` npm dep).
115 files in total. The "zero TS" line that appeared in earlier drafts described
task12b's diff ALONE and was never true of the branch — F20-ts (task14b) and F14-copy/F18/F19 (tasks
05/07/07b/09) are frontend work.

---

## Gate 2 — the final gate at `29d9563` (post-merge: `origin/main` = `c1873c4`, 0.9.2, two-stage titling #136)

The merge `29d9563` took `origin/main` (`c1873c4`, "chore(release): bump version to 0.9.2") into the
branch tip — the one docs commit after Gate 1's code/gate commit, both PR #137. One conflicted file, `storage/db.rs`, five regions, all the same collision:
main's #136 appended a 10th `sessions` column (`title_stage`) to the four inline SELECT copies that
task12 had collapsed into `SESSION_COLUMNS` + `session_row_from`; the resolution keeps the branch's
shape and carries `title_stage` through it. Main's new migration gate is expressed as a `gate()` call
— the 9th call site in `db.rs` (task12 shipped 8). Every number below was measured at `29d9563`.

| layer | result |
|---|---|
| rust (src-tauri) | **1,783 passed / 0 failed / 4 ignored** — Gate 1's 1,761 + 22 from main (16 in `session/naming.rs`, 2 in `provider/transport.rs`, 4 in `storage/db.rs`); all 22 test names verified present at HEAD, main's 4 db tests landing inside task12's `storage/db/tests/` (that dir went 54 → 58 test attrs). The 4 ignores are the same manual/live-network pins — main added no `#[ignore]` |
| rust clippy | **0 warnings** (`--all-targets`) |
| rust fmt | clean |
| mingw check | `cargo check --target x86_64-pc-windows-gnu --all-targets` — clean (compile-shape only, no wine, no Windows behaviour claimed) |
| frontend (repo root) | `pnpm test` — **157 files / 3,318 passed + 1 skipped** — Gate 1's 3,301 total + 18, all from main and all inside existing files (`MessageList.scroll.test.tsx` +19/−1, `AskQuestionCard.test.tsx` +2/−2; main added no test FILE, so the file count holds at 157); `pnpm build` — clean |
| versions | `bash scripts/check-versions.sh` — **versions match: 0.9.2** |
| commands | `bash scripts/check-commands.sh` — 46 registered, 45 consumed names, both directions agree, 1 allowlist exemption cited |

**Branch scale at Gate 2**, measured **at `29d9563`, not at `HEAD`** — these figures are pinned to
that SHA on purpose, because `HEAD` moves and they do not. At `29d9563`:
`git rev-list --count 29d9563 --not origin/main` → **61 commits — `--no-merges` 52 + `--merges` 9**
(the 8 task-branch merges plus the `origin/main` merge itself), and
`git diff --name-only origin/main...29d9563 | wc -l` → **116 files — 53 Rust / 51 TS** (the code split is
UNCHANGED: main's other changed files — `transport.rs`, `MessageList.tsx`, `AskQuestionCard*`,
`test/setup.tsx` — are absent from the branch-vs-main three-dot diff because the branch never touched
them, and the two files both sides changed, `storage/db.rs` and `session/naming.rs`, were already
counted branch files), plus **7 docs** — Gate 1's 6 plus this close-out record (added at the branch's final docs commit, PR #137) — and the same
`CONTEXT.md`, `scripts/check-commands.sh`, `.github/workflows/ci.yml`, `package.json` +
`pnpm-lock.yaml`. Gate 1's 59/115 stays true as Gate 1's measurement of the pre-merge branch.

> **Re-derived at the current `HEAD`:** the commit counts are **62 — 53 non-merge + 9 merges**, i.e.
> Gate 2's figures plus the one docs commit that re-derived them (PR #137, the last docs commit on the branch); the file counts are
> **unchanged at 116 / 53 Rust / 51 TS / 7 docs**. Anyone re-running these commands at a later `HEAD`
> should expect the commit total to have grown again while the file split holds — that is why the
> commands above name `29d9563` rather than `HEAD`.

---

## What ships (22 task rows; 59 commits at Gate 1, 61 at Gate 2)

The plan's dependency graph schedules all 16 original tasks across **Waves 1–11**. The orchestrator's
wave numbers in the status file are **execution order, not plan order**, and diverge from it in two ways:
six extra task rows were split out mid-run (`task07b`, `task08b`, `task10b`, `task12b`, `task14b`,
`task14c` — 16 planned rows became 22), and
`task11` + `task12` — planned at Waves 6–7 — were actually executed LAST, because an orchestrator audit at
Wave 11 found they had been planned and vetted but never implemented. Do not read the status file's wave
numbers as the plan's schedule.

The SHAs below are **branch-local and become unreachable the moment this branch is squash-merged** — that
is this repo's convention, not an oversight (AGENTS.md: "the squash-merge convention silently orphans the
commit hashes the docs cite"). They are here to make the PR reviewable NOW. After merge, the durable
record is **this doc + the PR diff**, so cite the **PR number**, not these hashes. **That instruction has
now been carried out below:** every per-commit SHA this table used to carry has been replaced by the PR it
landed in — **PR #137**, whose squash `47432a38` is this branch's only `main`-reachable form — and the
per-task label in the *area* column is what keeps the rows distinguishable, because the whole table folded
into one PR. The single rev kept below is task09's merge coordinate, explained at *Re-run coordinates*
directly above.

| area | landed in | scope |
|---|---|---|
| **F1-F5, F8-F11, F14-copy, F15/F16, F18, F19** (tasks 01–07b + 09) | PR #137 (tasks 01–07b + 09; task09's merge coordinate `93b6901` — see *Re-run coordinates*) | provider in-stream error arm, `StalledInfo` removal + dead npm dep, ADR 0086 glossary conformance, last-active one-rule, reduced-motion hook swap, child-completion latch + latched-pid group kills, `CompactionReason` TS union, details-registry pin + dead TS fields, muted-caption census guard + the 5 glossary copy fixes |
| **F4-rust + F5-rust** (task08) | PR #137 (task08) | `CompactionReason` (wire-byte-identical), `details` fixtures, `tool_result_response_value` pin, stale comment fix |
| **F6** (task08b) | PR #137 (task08b) | `PermissionContext` + `TurnControl` + `PolicedTool` — the permission cluster and the turn latch become types |
| **F13** (task10) | PR #137 (task10) | SessionState registry merge + registrar alias deletion (architectural boundary only) |
| **F7a** (task10b) | PR #137 (task10b) | two pump tests (first out, last in — flake-proof) |
| **F8-rust** (task13) | PR #137 (task13) | dead IPC cleanup + command-consumer guard |
| **F10** (task16) | PR #137 (task16) | shared root-discovery extraction |
| **F20-rust** (task14) | PR #137 (task14) | hand-built envelope (no serde derive — ADR 0063): HistoryError → six history commands → Attention/Clipboard enums → external_open → update commands → ADR 0063 amend |
| **F20-rust cont.** (task14c) | PR #137 (task14c) | the phantom/`String` retypes split out at the file ceiling |
| **F20-ts** (task14b) | PR #137 (task14b) | TS wrappers + `types.ts` migrated to envelope, needs-auth red parked |
| **F14-wire** (task15) | PR #137 (task15) | glossary wire renames — family A `list_agent_config`→`list_agent_definition_reports`, `AgentConfigDto`→`AgentDefinitionReportDto`, `listAgentConfig`→`listAgentDefinitionReports`; family B `list_space_files`→`list_space_listing`, `FileListDto`→`ListingDto` (the names an earlier draft of this row cited — `list_agent_sessions`, `AgentSessionDto`, `mcp_server_spec`, `mcp_server_instance` — do not exist in the tree; see *Corrections*) |
| **F7b** (task11) | PR #137 (task11) | `mcp/http.rs` 4 contract tests (cancel arms, `response_to_result` branches, Bearer on wire, **exact request bytes** — the 4th written by orchestrator after child cut off) |
| **F12** (task12, HALF 1) | PR #137 (task12, HALF 1) | `gate()` transaction factory (8 gates), 3 `const` SELECT + 3 mappers + 7 call sites, drift guards (arity tie + typed gets + independent golden list), migration cluster consolidated with `preexisting_db` |
| **F17** (task12b, HALF 2) | PR #137 (task12b, HALF 2) | `launch.rs` + `sandbox.rs` inline tests → sibling `tests/` dirs (child-module shape, `super::*` still reaches privates), coverage gate machinery moved intact |

---

## False findings that survived an audit (recorded verbatim so they are not re-filed)

### Finding 18 — "QueueRow lacks reduced-motion branch" (2026-10-30)
**Premise FALSE at HEAD.** `QueueRow.tsx` ALREADY has:
- the reduced-motion static branch (`if (reducedMotion) return <div data-testid="queue-row">`)
- the same-tick `forget` effect
- TWO tests pinning both (`QueueRow.test.tsx:396` "reduced motion sends the trash straight to forget", `:407` "reduced motion renders a plain div")

(The audit read those pins at `:324`/`:335`, which was true at its own baseline — the commit that added
`docs/reviews/2026-10-30-codebase-improvement.md`, the 20-finding audit report this branch implements;
task05 (the reduced-motion hook swap, PR #137) inserted the subscribing stub and a third test above them,
shifting both — their bodies are byte-identical to that audit-baseline text, verified by diff at `29d9563`.)

The behaviour shipped in `1654a3f` with QueueRow itself. What the tree DOES show, and what task05 became about:
- (a) QueueRow's local 10-line `prefersReducedMotion()` does NOT subscribe to changes, so a mid-session OS toggle needs a remount — the hook does subscribe.
- (b) that local copy makes the hook's own doc FALSE — it reads "Moved verbatim out of `QueuedSummaryContent.tsx`, which was its **only other copy**", and QueueRow is a second copy.

Task05 = delete the copy, import the hook, gain the subscription, and the doc becomes true with zero doc edits. The plan keeps `QueueRow.test.tsx:396`/`:407` (the audit's `:324`/`:335`) UNMODIFIED as the guard.

### Finding 7b — "`src/mcp/http.rs` has 0 tests and is the largest genuinely-untested production file" (2026-10-30)
**FALSE.** The file carried **5 passing** `#[tokio::test(flavor = "multi_thread", worker_threads = 4)]` tests against a local `127.0.0.1:0` listener at the audit's own baseline `01dafc8`, byte-for-byte (verified). The claim survived because `grep -c 'test]'` returns 0 on this file — the attribute shape is `#[tokio::test(...)]`, so the correct count is `grep -c 'tokio::test'` (5). Task11 added the 4 genuinely-open tests (cancel arms, `response_to_result` branches, Bearer on wire, request bytes); it did NOT re-test the round-trips, the 401 branch, the session-id resend, the slow-SSE bound, or manager-level token re-attach, all of which were already covered. (Re-counted at `29d9563`: `grep -c 'tokio::test'` = 9 = the 5 pre-existing + task11's 4; the merge did not touch `http.rs`.)

### Third false finding — task13 row destroyed by string surgery (2026-10-31)
A **table-row insert ended without a trailing newline**, fusing the task12b insert with the following task13 row into one 1,114-char line. My first audit only looked for missing names, so the fusion hid as one bloated row (15 cells instead of 7). The row audit must check **CELL COUNT per row**, not just that every name appears. Split back into two 7-cell rows and re-verified all 22 rows = 7 cells. (Re-checked at `29d9563`: all 22 task rows still 7 cells; the task12b row sits at status-file line 158 and the task13 row at 159.)

---

## The open `needs-auth` work (the ONLY unfixed defect from this run)

**Which string is which.** Two different markers live in this tree and the earlier drafts of this
section conflated them:

- `needs-auth` (HYPHEN) — the raw Rust wire marker `http.rs` produces and `McpSection` matches.
  `grep -c 'needs-auth'` on the three envelope files gives **0 / 1 / 1**: absent from
  `src-tauri/src/agent/errors.rs`, one doc-comment hit in `src-tauri/src/commands/settings.rs:135`,
  one doc-comment hit in `src/lib/errors.ts:157`.
- `needs_auth` (UNDERSCORE) — the *proposed* TS union member that was never landed.
  `grep -c 'needs_auth'` on the same three files gives **0 / 0 / 1**: absent from BOTH Rust files, one
  hit in `src/lib/errors.ts:159` (the blocked-candidate comment).

So the accurate headline is: **`needs_auth` (underscore) is absent from the Rust envelope — 0 hits in
`src-tauri/src/agent/errors.rs` and 0 in `src-tauri/src/commands/settings.rs` — and exists only as the
1 doc-comment mention at `src/lib/errors.ts:159`.** The `0 / 0 / 1` triple in *Who verified what* is
that UNDERSCORE grep; the file it counts as `1` is `errors.ts`, which is exactly the file the next
bullet cites. There is no contradiction, but the earlier wording read like one.

What is open:

- **Blocked candidate**: `src/lib/errors.ts:159` — *"and the blocked candidate (`"needs_auth"`) joins this union ONLY when the Rust envelope grows it"* — the union it names is `McpTestErrorKind` (`:164`)
- **Parked test**: `src/components/settings/McpSection.test.tsx:153` — `it.skip("a reworded needs-auth sentence still shows the badge (the envelope-contract red-first)")`
- **Component still text-matches**: `src/components/settings/McpSection.tsx:114` — `result.error.includes("needs-auth")`
- **SettingsError::McpTestFailed** is the live path: `manager.rs:504` `test_server` returns `"needs-auth"` verbatim, which bubbles through `SettingsError::McpTestFailed` → `mcp_test_failed` → `result.error.includes("needs-auth")` (all re-verified at `29d9563`)

### Unblock recipe (what must change — measured in a throwaway worktree)

Re-verified against the tree at `29d9563`, and then re-run end-to-end at this branch's `HEAD`
(the re-derivation docs commit, PR #137) in the probe worktree. The first draft of this recipe named machinery that does
not exist: there is **no `AgentError` type and no `ErrorCode` impl** in `agent/errors.rs` (the file is
one enum per family — `SessionError`, `SettingsError`, … — each with a hand-written `pub fn kind()`),
and `src/lib/errors.ts` has **no `ErrorCode` union** (it exports per-family `*ErrorKind` unions). It
also "discovered" a variant that was already there: **`SettingsError::McpAuthFailed` exists**
(`agent/errors.rs:534`, kind `mcp_auth_failed` at `:558`), is already used by `auth_mcp_server`
(`commands/settings.rs:157`), and is already mirrored in TS (`SettingsErrorKind`, `errors.ts:144`).

#### The two false claims, stated plainly

The superseded draft's step 4 said: *"Remove the `it.skip` at `McpSection.test.tsx:153` —
the test is the acceptance check (its mock and expectation are written for the kind-branching design,
so it is the unblock's arbiter as written)"*, and its step 3 said to branch on `kind` **instead of** the
sentence match at `:114`. That combination does not work, and neither does its file list. To find out
for certain rather than by reading, the whole unblock was **implemented end-to-end in a throwaway
worktree** (`git worktree add /tmp/needs-auth-probe -b probe/needs-auth HEAD`, torn down afterwards;
nothing from it is on this branch). Measured outcomes:

| configuration | `vitest run src/components/settings/McpSection.test.tsx` |
|---|---|
| baseline (skip in place, nothing changed) | **3 passed / 1 skipped / 0 failed** |
| recipe AS WRITTEN: Rust kind + branch on `kind` *instead of* the sentence, skip still in place | **2 passed / 1 failed / 1 skipped** — `:118` "the CURRENT needs-auth contract" goes RED |
| recipe AS WRITTEN + the `it.skip` removed, mock untouched | **2 passed / 2 failed** — `:118` still red AND `:153` still red |
| corrected: branch on `kind` **keeping** the sentence fallback, skip removed, mock `kind` still `mcp_test_failed` | **3 passed / 1 failed** — `:153` still red |
| corrected + the parked mock's `kind` edited to `mcp_auth_failed` | **4 passed / 0 failed** ✅ |

The two claims, stated plainly:

1. **The parked test does NOT pass as written.** Its mock rejects with `{kind: "mcp_test_failed", …}`.
   Once the Rust side emits `mcp_auth_failed` for the auth case, `mcp_test_failed` is the *negative*
   case — the envelope that must NOT show the badge (that is exactly what `:101` "a generic envelope
   failure shows the error badge and no Sign-in button" pins). So the parked mock **must be edited** to
   `kind: "mcp_auth_failed"`. The un-skip is therefore an **un-skip-with-edit**, not an un-skip-as-written,
   and the test is NOT the unblock's independent arbiter: its mock has to be co-authored with the
   change it is supposed to adjudicate. That is a real weakening of the red-first framing and this doc
   should have said so at the time.
2. **Branching on `kind` INSTEAD of the sentence match reddens a currently-green test.** `:118` pins
   today's contract — `{kind: "mcp_test_failed", message: "MCP server test failed: needs-auth"}` must
   show the badge — and it is the test that **forces the sentence fallback to stay**. Measured: drop the
   fallback and `:118` fails with `Unable to find an element with the text: needs auth` while `:153`
   passes. **Keep the fallback.** The badge is `kind === "mcp_auth_failed" || error.includes("needs-auth")`:
   the `kind` carries the new wire, the sentence serves the legacy envelope `:118` pins. Removing the
   fallback is a *separate*, later change that must delete or re-mock `:118` in the same commit — it is
   not part of the unblock.

**Also understated by the draft: `McpSection.tsx` never sees `kind` at all.** Both catch blocks store
`setResult({ error: describeIpcError(e) })` (`:92`, `:107`) and `describeIpcError` flattens the whole
envelope to its `message` string. A `kind` switch therefore requires a **result-state shape change** —
`{ count } | { error, errorKind } | null` — plus a way to read `kind` off the rejection. The probe added
a ~10-line `ipcErrorKind(err): string | null` (total, never throws, mirroring `describeIpcError`'s
contract) and set `{ error: describeIpcError(e), errorKind: ipcErrorKind(e) }` at both call sites. The
probe kept that helper local to `McpSection.tsx` rather than putting it in `src/lib/ipcError.ts`, because
`ipcError.ts` is documented as the ONE renderer with a pinned 5-step resolution order and its own test
file — a second export there would need its own pins. Putting it in `ipcError.ts` is the better long-term
home if another component ever needs the `kind`; either way it is a new file-level decision the draft
never mentioned. Without this step there is nothing to branch on and the rest of the recipe is inert.

#### The real file list (7 files, not 4)

| # | file | change |
|---|---|---|
| 1 | `src-tauri/src/commands/settings.rs` | in `test_mcp_server`, match `test_server`'s raw `"needs-auth"` marker BEFORE the blanket `.map_err(SettingsError::McpTestFailed)` wrap and map it to the EXISTING `SettingsError::McpAuthFailed`. No new variant; the wire kind already exists both sides. Add the two command-level pins (below). |
| 2 | `src-tauri/src/agent/errors.rs` | **the missing drift pin** — `settings_error_kind_spellings_are_frozen` (see below). **CLOSED ELSEWHERE (2026-11-20): that per-family test never landed and is superseded — the gate at `src-tauri/tests/error_wire_gate.rs` (`settings_error_kinds_are_frozen_and_complete`) is the closure that shipped. See "Why the fourth pin did not land, and what did instead" below.** |
| 3 | `src/lib/errors.ts` | add `"mcp_auth_failed"` to `McpTestErrorKind` (`:164`) and retire the blocked-candidate comment at `:159`. |
| 4 | `src/components/settings/McpSection.tsx` | the result-state shape change + `kind` branch **with the sentence fallback kept**. |
| 5 | `src/components/settings/McpSection.test.tsx` | un-skip `:153` **and edit its mock `kind`** to `mcp_auth_failed`; rewrite the `:136–152` comment block, which currently prescribes the wrong recipe. |
| 6 | `src/lib/tauri/commands/settings.ts:59` | **not optional** — the wrapper doc states in prose that "`kind` is `mcp_test_failed` for EVERY test failure — the auth case carries no machine discriminator of its own today". The unblock makes that sentence FALSE. |
| 7 | `docs/decisions/0063-ipc-errors-carry-a-kind-and-a-message.md` | **not optional** — the section **"One free-text match the envelope does not yet cover"** asserts "The `kind` is **always** `mcp_test_failed`, so there is no machine discriminator on the auth case". ADR prose the unblock falsifies; mark it resolved (keep the section as history). |

Plus one **comment-only** edit that the draft's "nothing outside the four files changes" missed:
`src/lib/ipcError.test.ts:65–77` — the pin's comment reads *"why the sentence, not the kind, is doing
the discriminating there — the seam `McpSection.test.tsx` parks red"*. The assertion still passes
untouched (`describeIpcError` is unchanged by this work), but the comment goes stale and should say
that the sentence is now the *fallback*, not the discriminator.

**No new `SettingsError` variant** — that part of the draft was right. And the marker census still
holds: `"needs-auth"` (hyphen) occurs 31 times across 9 files — PRODUCED at `src/mcp/http.rs:181`
(the 401 arm), CONSUMED at `src/mcp/manager.rs:187` (the manager's own needs-auth *state*, a
different concept with its own tests), pinned as prose at `ipcError.test.ts:65–77`. `needs_auth`
(underscore) occurs 8 times across 4 files: the two blocked-candidate comments plus five Rust test
NAMES about the manager's auth state, none of which is the IPC kind. What the draft should have
claimed, instead of "nothing outside the four files changes": **the manager's auth-state machine and
the sentence-pins are unaffected** — the `ensure_connected` rewrite at `manager.rs:187` never runs on
the Settings path, so it needs no edit. The command, the envelope, the TS mirror, the component, the
wrapper doc, and ADR 0063 all do.

#### The missing drift pin (a gap this run shipped, measured)

`kind_spellings_are_frozen` exists for **history** (`errors.rs:965`), **attention** (`:1083`) and
**clipboard** (`:1161`) — and **not for `SettingsError`**. The only `SettingsError` envelope test is
`settings_error_serializes_to_adr_0063_envelope` (`:859`), which exercises `SaveFailed` alone. So
nothing forces the TS mirror to move with the Rust side. Measured: rewriting the Rust arm to
`SettingsError::McpAuthFailed(_) => "mcp_auth_faild"` — a real typo, silently diverging from the TS
union the badge branches on — passes the **entire** Rust suite: **1,651 passed / 0 failed / 1 ignored**
(`--lib`), and `tsc --noEmit` stays clean because `errors.ts` is a type-only module nothing imports the
spelling from. The badge would break on the user's screen with every gate green.

**CLOSED (2026-11-20), but NOT by the fourth pin.** The closure that shipped is
`src-tauri/tests/error_wire_gate.rs` — `settings_error_kinds_are_frozen_and_complete` gates all **twelve**
`SettingsError` variants (re-counted at HEAD: 12, not nine — the OIDC trio and `Other` came later) from one
macro entry each supplying pattern, spelling **and** construction, asserted against an independent literal
that does not read `kind()`. The measured typo above — `"mcp_auth_faild"` — fails that gate today. The
reason the per-family test inside `errors.rs` did not land is mechanical, not a change of mind: the file is
baselined at **1135** code lines in `scripts/file-size-baseline.txt`, `scripts/check-file-size.sh` fails on
`measured > baseline`, and an inline `#[cfg(test)]` region counts toward that number — so a pin written
inside `errors.rs` reddens the ratchet. The gate is outside the instrument by the rule that already retires
`src-tauri/tests/**`, and it covers nine variant-bearing families rather than one.

**Two other steps of this recipe also never landed, and the reader should not assume they did:** the two
command-level pins this section goes on to specify (`test_mcp_server_a_401_on_an_oauth_server_is_the_auth_kind`
and `test_mcp_server_a_non_auth_failure_keeps_the_test_failed_kind`) exist nowhere in `src-tauri/` at HEAD, so
`mcp_auth_failed` and `mcp_test_failed` are still asserted only by `kind()`'s own arm plus the new gate.

**Correction (2026-11-20, same day — the sentence that followed this one was FALSE).** What was written there
was: *"Step 1 *did* land — `commands/settings.rs:217` maps the 401 onto `SettingsError::McpAuthFailed` — so the
behaviour is right and the command-level *proof* is what is missing."* **Step 1 did not land.** Three
instruments, all re-run against this tree:

1. **The function's own body.** `:217` is the `.map_err(SettingsError::McpAuthFailed)` on the
   `authenticate_server` call inside **`auth_mcp_server`** (declared `commands/settings.rs:198`). It is not in
   `test_mcp_server` at all, and Step 1 of this recipe is explicitly about `test_mcp_server`. That function
   (`:185–194`) still reads `classify_server` → a 10 s `Duration` → `test_server(...)` → `.await` →
   `.map(|n| n as u32)` → **`.map_err(SettingsError::McpTestFailed)`** (`:193`) — the blanket wrap, with no arm
   for `test_server`'s raw `"needs-auth"` marker before it. That absence *is* Step 1.
2. **`git log -L`.** `git log -1 -L 217,217:src-tauri/src/commands/settings.rs` attributes `:217` to `eb8ac18b`
   (2026-11-05, "Move the engine into fulcrum-core: harness, tools, mcp, providers, worker (Fulcrum T1–T8)") —
   the `mcp` move, which carried the pre-existing `auth_mcp_server` wrap along with the code it moved. It predates
   this card by months, so it cannot be this recipe landing. The misread was a line-number match with no check of
   which function owned the line.
3. **The wrapper's prose.** `src/lib/tauri/commands/settings.ts:67` still says `kind` is `mcp_test_failed` **for
   EVERY test failure** and that "the auth case carries no machine discriminator of its own today". Row 6 of the
   file list above names that very sentence as the one the unblock turns FALSE. It is still TRUE — as is ADR 0063
   `:170` ("The `kind` is always `mcp_test_failed`, so there is **no machine discriminator** on the auth case"),
   row 7's other half. Steps 4 and 5 are likewise unshipped: `McpSection.tsx:113–114` still branches on the
   **sentence** (`result.error.includes("needs-auth")`) with no `kind` in sight, both catch blocks still store
   `setResult({ error: describeIpcError(e) })` (`:92`, `:107`) so the component never sees a `kind` to branch on,
   and `McpSection.test.tsx:155` is still `it.skip` with a mock `kind: "mcp_test_failed"`.

So the behaviour is the one this doc recorded before the recipe was ever run: a 401-on-OAuth from
`test_mcp_server` reaches the renderer as `mcp_test_failed` with `needs-auth` inside the sentence, and the badge
decides on that sentence. `mcp_auth_failed` is frozen as a **spelling** by the new gate; the **routing** that
would put a real 401 on it was never written, and remains unshipped and unproven. That is what the last sentence
of this paragraph has always argued and it stands unchanged: the gate covers the spelling, not the routing — only
a 401-listener test would catch the auth arm being dropped from the wrap, and there is no such test. The wrap at
`:193` is already the blanket `McpTestFailed` one, so there is nothing to revert TO: what is missing is the arm.

The shape this section prescribed, kept as the history of what was asked for (and wrong in its count):

```rust
#[test]
fn settings_error_kind_spellings_are_frozen() { /* all nine variants → their nine spellings */ }
```

`settings_error_kind_spellings_are_frozen` does not exist anywhere in `src-tauri/` at HEAD; the only
occurrence of the name is a comment in the gate file explaining that it never landed.

Verified in the probe: with the pin in place, the same `mcp_auth_faild` typo fails
`settings_error_kind_spellings_are_frozen` (`left: [… "mcp_auth_faild" …]` vs
`right: [… "mcp_auth_failed" …]`). Note the pin freezes spellings, not the TS union — a Rust-side
*added* variant still needs the `errors.ts` edit caught by review; the pin's doc comment must name both
TS mirrors (`SettingsErrorKind` and `McpTestErrorKind`) so the reader knows which two files to check.
That caveat is now narrower than it was: `src/lib/errors.ts` **is deleted** and no TS union exists at HEAD,
so there is no mirror left to move — but the *added-variant* half survives in a stronger form, since the
gate's exhaustive `match` makes an ungated new variant a compile error rather than a review catch.

#### The two Rust pins the command needs (the recipe previously had none)

The TS test is a mock — it proves the component honours a `kind` someone asserts, not that the command
emits it. The probe added, in `commands/settings.rs`'s `mod tests`, a one-shot local listener that
answers every request with a fixed status:

- `test_mcp_server_a_401_on_an_oauth_server_is_the_auth_kind` — an `{url, auth:"oauth"}` entry against a
  401 listener asserts `err.kind() == "mcp_auth_failed"`. **Genuinely red-first**: with the `settings.rs`
  wrap reverted to `.map_err(SettingsError::McpTestFailed)` and the test kept, it fails
  `left: "mcp_test_failed" / right: "mcp_auth_failed"`. This is the real acceptance check for step 1 —
  the parked TS test is not.
- `test_mcp_server_a_non_auth_failure_keeps_the_test_failed_kind` — a 500 on a non-OAuth entry asserts
  `mcp_test_failed`, so the `kind` switch cannot read a network error as an auth wall.

#### Full gate at the end of the probe (all measured, all green)

| layer | result |
|---|---|
| `vitest run src/components/settings/McpSection.test.tsx` | **4 passed / 0 failed** (the skip is gone) |
| `vitest run` (full frontend) | **157 files / 3,319 passed / 0 failed / 0 skipped** — Gate 2's 3,318 + 1, exactly the un-parked test, so the skip count goes to zero |
| `tsc --noEmit` | clean |
| `cargo test` (full, all targets) | **1,786 passed / 0 failed / 4 ignored** — Gate 2's 1,783 + 3 (the two command pins + the drift pin) |
| `cargo test --lib commands::settings` | **11 passed / 0 failed** (was 9) |
| `cargo clippy --all-targets` | **0 warnings** |
| `cargo fmt --all -- --check` | clean |
| `scripts/check-versions.sh` / `check-commands.sh` | `versions match: 0.9.2` / 46 registered, 45 consumed, both directions agree |

**Corrected order of work** (each step lands green): (1) the two command pins, RED against the
unwrapped command; (2) the `settings.rs` marker match → GREEN; (3) the `SettingsError` drift pin;
(4) `errors.ts` union + comment; (5) `McpSection.tsx` result shape + `kind` branch **keeping** the
fallback; (6) un-skip `:153` **and edit its mock `kind`**; (7) the `settings.ts:59` doc, the ADR 0063
resolution note, and the `ipcError.test.ts` comment.


---

## Other notable non-deliveries from the original plan (accepted, tracked)

| item | status | evidence at HEAD |
|---|---|---|
| `AgentLoop::new()` arg count — finding 6's "collapses the 22-arg constructor materially" did NOT happen (22 args stand; task08b moved FIELDS, not parameters: `AgentLoop` went 44 fields → 35) | accepted — task08b scope was the permission cluster / turn latch types, not the constructor | `loop.rs:1` allow (its comment says "22 args — kept"), `loop/tests/support.rs:2` allows, `new()` (`loop.rs:550`) has 22 parameters. (The earlier "`TurnContext::new()`, 24 params" wording was a grep artifact — see *Corrections*.) |
| `discover_in_roots` still duplicated (`agents.rs` + `skills.rs`) | accepted — task16 extracted shared roots but DID NOT unify the callers | `grep -c 'fn discover_in_roots'` = 2 (both verbatim), `agents.rs:121` + `skills.rs:115` |
| `prompt.rs` keeps its own `.git` walk (3 `join(".git")`) | accepted — task16's `roots.rs` is for future unification; prompt not retouched | `src/roots.rs` has 4 `join(".git")`, `src/agent/harness/prompt.rs` has 3 |

---

## What dies with the branch (intentionally)

- All **56** `docs/roadmap/improvement-correctness-seams-*.md` files — 16 grounding reports, 17 plan-vet
  reports (16 per-task + the vet-record), 22 task plans, 1 status file. Re-counted at `29d9563`: 56.
  The directory is gitignored (`.gitignore`), so these are
  unrecoverable once deleted: no `git checkout`, no stash, no dangling blob. That is why this doc exists,
  and why deletion must use explicit `${FEATURE_NAME}`-prefixed pathspecs with the match list printed
  first (AGENTS.md: never `rm -rf docs/roadmap/` — unrelated files there ARE tracked; **three** now, not
  the two AGENTS.md still says: `litellm-connection-suite.md` arrived from main at `820c4ce`).
- The 51 non-merge commits' individual SHAs (squash-merge orphans them — see the note atop *What ships*).

---

## Who verified what (so the next reader doesn't re-do it)

| claim | verified by | how |
|---|---|---|
| `needs_auth` (underscore) absent from Rust, present only as a TS comment | orchestrator | `grep -rc 'needs_auth' src-tauri/src/agent/errors.rs src-tauri/src/commands/settings.rs src/lib/errors.ts` → **0, 0, 1** — the `1` is the blocked-candidate comment at `errors.ts:159`; re-run at `29d9563`, same. Do NOT read this as "`needs-auth` is absent": the hyphen marker greps **0, 1, 1** on the same three files (see the "Which string is which" note) |
| parked skip intact | orchestrator | `grep -n 'it.skip.*needs-auth' src/components/settings/McpSection.test.tsx` → line 153 — re-run at `29d9563`, same |
| component text-match | orchestrator | `grep -n 'needs-auth' src/components/settings/McpSection.tsx` → line 114 — re-run at `29d9563`, same |
| envelope `code: "needs_auth"` comment | orchestrator | `grep -n 'blocked candidate.*needs_auth' src/lib/errors.ts` → line 159 — re-run at `29d9563`, same |
| F18 premise false | orchestrator | read `QueueRow.tsx` + `QueueRow.test.tsx:324,335` (at the audit baseline — the commit that added `docs/reviews/2026-10-30-codebase-improvement.md`; `:396,407` since task05, PR #137) + `1654a3f` (`feat: queue prompts sent while a turn is in flight (#76)`, reachable from `main`) |
| F7b premise false | orchestrator | `grep -c 'tokio::test' src-tauri/src/agent/mcp/http.rs` = 5; ran all 5 (9 at HEAD, +4 from task11) |
| task13 row destroyed | orchestrator | one 1,114-char line held 2 rows; split by inserting newline. All 22 rows = 7 cells, re-checked at `29d9563` |
| sandbox coverage gate vacuous | orchestrator | `cargo test` captures stdout → `grep -c SKIP-SANDBOX` always 0; `--nocapture` on this host shows `PARTIAL — 1 skipped` (tty context); CI must assert on `SANDBOX-COVERAGE: ENFORCED` with `--nocapture`, never on skip-count — REPRODUCED at `29d9563` (captured run: 0 markers; `--nocapture`: `SANDBOX-COVERAGE: PARTIAL — 1 … SKIPPED`, Landlock ABI 10) |

---

## Corrections on re-derivation at `29d9563` (2026-10-31)

A reviewer caught the version number. Re-deriving EVERY number split the findings into two piles.

**SUPERSEDED by the merge into `29d9563` (true at Gate 1's code/gate commit, kept as Gate 1 history):**

| figure | Gate 1 (last pre-merge code/gate commit, PR #137) | Gate 2 (`29d9563`) |
|---|---|---|
| versions | 0.9.1 | **0.9.2** |
| rust tests | 1,761 / 0 / 4 | **1,783 / 0 / 4** (+22 from main: naming 16, transport 2, db 4) |
| frontend tests | 157 files / 3,300 + 1 skipped | 157 files / **3,318** + 1 skipped (+18, all `MessageList.scroll.test.tsx`) |
| branch scale | 59 commits (51+8), 115 files, 6 docs | **61 commits (52+9), 116 files, 7 docs** (code split 53 Rust / 51 TS unchanged) |
| gate heading + `verified-by` rev | "Final gate at Gate 1's code/gate commit" | now a PRE-merge record; Gate 2 at `29d9563` added |
| tracked `docs/roadmap/` files | 2 | **3** (`litellm-connection-suite.md` arrived from main at `820c4ce`) |
| "`main` untouched" | true | main moved `3a2779d` → `c1873c4`; the branch merged it |

**WRONG at every commit (grep artifacts / names that do not exist — corrected in place above, not
superseded):**

1. **`TurnContext::new()` "24 `:`-separated params"** — no `TurnContext` type exists (the types are
   `TurnControl`, which has no `new()`, and `PermissionContext`). The constructor is
   **`AgentLoop::new()` (`loop.rs:550`) with 22 parameters** — the finding itself, the code comment,
   and the status file all say 22. The 24 was a `grep ':'` that also counted the two doc-comment
   lines INSIDE the signature that contain a colon.
2. **`QueueRow.test.tsx:324`/`:335`** — cited as HEAD lines, but the task05 reduced-motion hook swap (a branch commit, i.e.
   BEFORE this doc's own HEAD) shifted them to **`:396`/`:407`**; 324/335 was only true at the audit
   baseline of the 2026-10-30 audit report (`docs/reviews/2026-10-30-codebase-improvement.md`, the audit commit that predates the branch's own task commits). Bodies byte-identical across the shift (verified by diff).
3. **task15's rename list** — `list_agent_sessions`, `AgentSessionDto`, `mcp_server_spec`,
   `mcp_server_instance` do not exist anywhere in the tree. The landed renames are
   `list_agent_definition_reports`, `AgentDefinitionReportDto`, `listAgentDefinitionReports`,
   `list_space_listing`, `ListingDto` (quoted from task15's two wire-rename commits, family A and family B, both PR #137).
4. **`StepRegistry`** in the tasks-01–09 scope cell — no such symbol exists in the tree or in any
   roadmap file; the same cell also listed "SessionState registrar" (task10) and "error envelope"
   (task14), which belong to OTHER rows. The cell now lists what those eight task commits actually did.
5. **The tasks-01–09 row claimed F19/F14-copy but listed none of task09's commits** — task09 is 9
   commits merged at `93b6901` (a re-run coordinate, see *Re-run coordinates*), now named in the row.
6. **The task08 row was labelled "F6 (task08b)"** — task08 is F4-rust/F5-rust;
   task08b is F6. The row is split in two.
7. **"nothing else in the tree references `needs-auth`"** — false: the hyphen marker is 31 hits across
   9 files, and the recipe's own file list is 7 files, not 4 (see the needs-auth section).
8. **The unblock recipe's `AgentError` + `ErrorCode` impl + TS `ErrorCode` union** — none of those
   exist; and "no new `SettingsError` variant" was right for the wrong reason: `McpAuthFailed` already
   exists and is already wired.
9. **Impossible dates**: this doc's `last-verified` claimed **2026-11-01** and the task13-row incident
   claimed 2026-11-01 — both AFTER every commit in the tree (the last commit predates them; the status
   file's mtime is 2026-10-31). Corrected to 2026-10-31. Finding 7b was dated 2026-10-29 — the audit
   that contains it is dated 2026-10-30.
10. **The F7b map row's "`db/tests` shape"** — task11 owns `mcp/http.rs` only; the `db/tests` shape is
    task12's.
11. **"the last branch commit before `origin/main` was merged in" named the last CODE / gate commit** — the
    branch tip at the merge was **this close-out record** (a docs commit); `29d9563`'s first parent is that
    docs commit, and exactly one commit separates it from the last code/gate commit. The code/gate commit is
    the last CODE / gate commit before the merge, which is why Gate 1 belongs to it — but it was not the tip.
    Both landed in PR #137, which is the only `main`-reachable form of either.
12. **The Gate 2 branch-scale figures were quoted from `git rev-list --count HEAD --not origin/main`**
    — a command whose answer moves with `HEAD`. At `29d9563` it yields 61 / 52 / 9, which is what the
    table printed; at the branch's last docs commit it yields **62 / 53 / 9**. The figures are now pinned to
    `29d9563` in the command itself, with the current-`HEAD` re-derivation stated beside them.
13. **The `needs-auth` headline said "0 hits in … `src/lib/errors.ts`"** while the very next bullet cited
    `errors.ts:159` as containing `"needs_auth"` — a self-contradiction on one line. It was a
    hyphen-vs-underscore grep artifact: `needs-auth` is 0/1/1 on the three files and `needs_auth` is
    0/0/1. Both greps are now named with their string.

**UNCHANGED AND STILL TRUE (re-measured, not copied):** clippy 0 warnings, fmt clean, mingw check
clean, `check-commands.sh` 46/45 both directions agree; 56 roadmap files (16+17+22+1); all 22 status
rows 7 cells; `discover_in_roots` = 2 verbatim; `roots.rs` 4 / `prompt.rs` 3 `join(".git")`; the allow
counts 1 (`loop.rs`) + 2 (`loop/tests/support.rs`); the `needs_auth` (underscore) greps 0/0/1 — and the
`needs-auth` (hyphen) greps 0/1/1, which is NOT the same claim; the skip at `:153`;
the text-match at `:114`; the blocked-candidate comment at `:159`; `manager.rs:504` `test_server`;
`grep -c 'test]'` = 0 on `http.rs`; every SHA cited in this doc resolves and is an ancestor of
`29d9563`.

---

## Third pass: the `needs-auth` recipe was FALSE, plus three residual defects (2026-10-31)

Gate 2 re-derived the NUMBERS. A later pass re-derived the PROSE and the recipe, and found the doc's
one forward-looking claim — the unblock recipe's "acceptance test passes as written" — did not survive
being run. Items 11–13 above are the wording defects; the recipe's own section carries the measured
probe table (5 configurations, every number from a real run) and the corrected 7-file list. Summary of
what changed here:

| claim | was | is |
|---|---|---|
| recipe file list | "4 files, and ONLY that" | **7 files** + 1 comment-only edit (`ipcError.test.ts`) — `settings.ts:59`, ADR 0063's **"One free-text match the envelope does not yet cover"** section, and the `McpSection.tsx` result-state shape were all load-bearing |
| parked test `:153` | "un-skips green **as written**, the unblock's arbiter" | **un-skip-with-edit**: its mock `kind` must change `mcp_test_failed` → `mcp_auth_failed`, so it is NOT an independent arbiter |
| the sentence match at `:114` | branch on `kind` **instead of** it | branch on `kind` **and keep** it — `:118` pins the legacy envelope and reddens otherwise |
| acceptance check | the parked TS test | **two new Rust command pins** (a 401 listener asserting `mcp_auth_failed`, a 500 listener asserting `mcp_test_failed`); the first is genuinely red-first |
| drift coverage | assumed adequate | **no `SettingsError` kind pin existed** — a misspelled `mcp_auth_failed` passes 1,651 Rust tests + `tsc`; `settings_error_kind_spellings_are_frozen` is now named as a required step **(CLOSED 2026-11-20 by a different device: that named test never landed and cannot, because `errors.rs` is ratcheted at 1135 code lines and an inline `#[cfg(test)]` region counts. The closure is the gate at `src-tauri/tests/error_wire_gate.rs`, which gates nine variant-bearing families by exhaustive match plus an independent frozen literal, and scans for all twelve `From` impls.)** |
| Gate 2 commit counts | quoted from `HEAD` | pinned to `29d9563` (61/52/9), with the `HEAD` re-derivation (62/53/9) stated |
| Gate 1's place in history | "the last branch commit before the merge" | the close-out docs commit was the tip; Gate 1's commit is the last code/gate commit (both PR #137) |
| the `needs-auth` headline | "0 hits in … `src/lib/errors.ts`" next to a bullet citing `errors.ts:159` | hyphen 0/1/1, underscore 0/0/1 — the strings are named |

---

## Next reader: what to do before concluding something is "done"

1. **Read this doc** — the roadmap family is deleted and its hashes are orphans.
2. **Read the `needs-auth` recipe before implementing it** — its first version was false in three ways
   (file list, "un-skip as written", "branch on `kind` instead of the sentence"), and the three
   conditions it used to hinge on (`:153` skipped, `:114` text-matching, `errors.ts:159` blocked) are
   symptoms, not the gate. The gate is the corrected 7-file list + the two Rust command pins + the
   `SettingsError` drift pin, all measured in the recipe's tables.
3. **Don't trust a grep of `test]`** — count `tokio::test` for this module.
4. **Don't trust `grep -c SKIP-SANDBOX` on captured output** — it's vacuous.
5. **Cite squash SHAs, not per-issue hashes** — the merge commits are the implementable boundary
   (8 task-branch merges at Gate 1, 9 including the `origin/main` merge at Gate 2); the per-issue
   hashes the plans cite are unreachable from `main`.

---

## Task → finding map (what to read if a specific area misbehaves)

Cite the **PR number** for any of this after merge; the per-commit SHAs above are orphaned by the squash.

| finding | task | area | landed in |
|---|---|---|---|
| F1 provider in-stream errors | task01 | `provider/types.rs`, completions + Responses wires | task01, PR #137; preceded by the audit report commit (`docs/reviews/2026-10-30-codebase-improvement.md`) |
| F2 dead `StalledInfo`, stale ordering prose | task02 | TS interface + barrel + lockfile | task02 |
| F3 glossary conformance policy | task03 | **ADR 0086**, `CONTEXT.md` | task03 |
| F8-F11 muted-caption pair, copy | task04, 07, 07b, 09 | `MutedCaption.tsx` + census guard, Settings rows | tasks 04/07/07b/09 |
| F18 reduced motion | task05 | `QueueRow.tsx` → `usePrefersReducedMotion` | task05 |
| F6 permission cluster + turn latch | task08b | `PermissionContext`, `TurnControl`, `PolicedTool` | task08b |
| F13 per-session registries | task10 | `SessionState` owns them; registrar alias deleted | task10 |
| F7a pump coverage | task10b | worker pump tests (first-out, last-in) | task10b |
| F7b MCP HTTP contract | task11 | `src/mcp/http.rs` — **4 new tests, 5 pre-existing** | task11 |
| F8-rust dead IPC + guard | task13 | 4 dead things deleted, `scripts/check-commands.sh` + CI steps | task13 |
| F10 root discovery | task16 | `src/roots.rs` | task16 |
| F20 error envelope | task14, 14c, 14b | `agent/errors.rs` (hand-built, no derive) → TS mirror | tasks 14/14c/14b |
| F14-wire glossary renames | task15 | `list_agent_definition_reports`, `AgentDefinitionReportDto`, `list_space_listing`/`ListingDto` | task15 |
| F12 storage shape | task12 | `storage/db.rs` + `storage/db/tests/` | task12 |
| F17 test-tree moves | task12b | `harness/launch/tests/`, `tools/sandbox/tests/` | task12b |

---

## Durable decisions the status file carried that this doc did not yet hold (moved 2026-10-31, before deletion)

The roadmap family's `Decisions log` was the only copy of the items below. Everything else in that log
is either recorded above (the gates, the false findings, the F5 TS/Rust registry split, the wave
schedule, what each task shipped) or is a property AGENTS.md already carries as a repo fact — the one
compilation unit, `cargo test --lib` not rebuilding `fake_worker`, the mingw check as the only local
Windows proof, the two known frontend flakes, "plans carry stale baselines", and the `docs/roadmap/`
deletion rules. Those are not repeated here.

### `get_stalled_info` was KEPT on purpose — it is not an orphan the guard missed

The audit called it dead IPC. It was **kept by decision** (status Decisions log, 2026-10-30): it is the
**pull half of ADR 0025**, whose amendment is the alternative reading — `docs/decisions/0025-sessions-in-worker-processes.md` *(the "Decision: the name carries the pid." paragraph)*,
"the pushed event and the pulled `stalled_info` can no longer name different files for one crash". The
report's rule is never a silent delete, so task13 exempted it in the CI guard with that citation rather
than removing it: the sole entry of `scripts/check-commands.sh:71–73`'s allowlist, whose reason names both
the ADR and the live consumer `src-tauri/tests/ipc.rs:518–528`. The guard additionally asserts
`get_stalled_info` appears in the extracted handler block **independently of the allowlist's contents**
(`check-commands.sh:446–457`) — so a future reader cannot conclude from "registered but no TS consumer"
that deleting it is safe; deleting it requires amending ADR 0025 first. The paired decision —
`list_agent_definitions` was **dropped**, not retained — landed in the same task (the command, its
`generate_handler!` entry, its docs, its standalone test and the part-2 assertion of
`an_unmentionable_name_is_hidden_from_the_picker_but_kept_elsewhere`; parts 1 and 2 of that test stay).

### task05 knowingly traded a synchronous first render for the subscription

Finding 18's fix swaps QueueRow's local `prefersReducedMotion()` for `usePrefersReducedMotion`, and that
hook **seeds `false` and learns in an effect** — so a reduced-motion user's first render of QueueRow is
animate-ready, where the deleted local copy answered synchronously. **Accepted deliberately**, with this
evidence: QueueRow's sibling in the same queue stack, `QueuedSummaryContent.tsx`, already used the hook,
and the hook's own doc explicitly blesses the false seed "for the summary roll"; the one component the
doc says needs a synchronous answer is `src/components/ui/braille-loader.tsx`, which keeps its own
synchronous `useState(getPrefersReducedMotion)` initialiser — the hook doc names that duplication as
deliberate, "do not 'unify' it" (both still true at `main`). The guard was that
`QueueRow.test.tsx:396`/`:407` stay byte-for-byte UNMODIFIED — they are no-`await` by design, because a
`forget` that is not same-tick strands the entry — and the instruction to the implementer was to STOP AND
REPORT rather than weaken either test if the swap broke one. Both pins shipped untouched. Anyone tempted
to "fix" the first frame by seeding synchronously should read the hook doc first: the two details there
(the `matchMedia` guard, the `addListener` fallback) are load-bearing for tests and WebKitGTK.

### Open, unowned: `SessionListRow.tsx`'s `time` prop doc went stale and nobody fixed it

Wave 1 assigned owners for the two stale comments its file sets left outside them. One landed: the
`map_anthropic_error` mention in `loop/tests/compaction_overflow.rs` was folded into task08 and is gone
(`grep -rn map_anthropic_error src-tauri/src` now returns one hit, a moved-test comment in
`provider/types.rs:551`). **The other did not**: `src/components/SessionListRow.tsx:99` still reads
"The relative time of last activity, or `null` for no loaded transcript", but since task04 the value comes
from `relativeTimeFor` → `recencyOf`, which returns `null` only when there is **no evidence at all** — no
loaded transcript AND no boot-recency entry for that id (`src/lib/sessionRecency.ts:42–50`). A session with
no transcript but a recency stamp now prints a time. No task owned that file, no follow-up file survived,
and the squash does not touch it, so this line is its only remaining record. One-line reword; needs an owner.

### Two measurement facts this run learned the hard way

- **The Rust gate emits one `test result:` line per test binary — sum them, never read one line.** A gate
  figure in this run was mis-measured exactly that way and reported `0 ignored` where the summed truth was
  **4 ignored** (`src/boundary.rs`, `agent/tools/exec/tests/search.rs`, `lib.rs`,
  `tests/attention_alert_survives.rs` — all pre-existing, none touched by this feature). The four are named
  by the paths they held AT THE GATE this lesson was learned at: the first two have since moved into the
  `fulcrum-harness` crate (`src-tauri/Cargo.toml` names the pin) and neither carries an ignored test there
  today, so that list is the gate's record and not a re-runnable census — re-run the sum for a current
  figure. The 4 holds at
  every gate in this doc, and main added none.
- **Never give a Rust implementation child its own worktree on this machine.** `src-tauri/target` is
  **173 GB** on a volume at **89 %** (re-measured at close-out; 152 GB when the decision was taken), so a
  second cargo target dir does not fit and a cold rebuild costs more (~10+ min per width-1 wave) than the
  pipelined planning it would unlock (~5 min) returns — which is why the Rust chain ran serialized in the
  primary tree with planning pipelining OFF for waves 4–10. Frontend worktrees cost ~0 real disk (hardlinks
  from the pnpm store; `df` unchanged), so the asymmetry is Rust-specific, not a general ban.

### Dispatch lesson: consumed-`specify` plans carry no `Commit:` field

Telling a planning child to "commit with the plan's suggested message" promises a field that does not
exist in the consumed-mode plan shape. Two of four Wave-1 children hit it and composed house-style
messages instead — the right outcome, but the instruction was false to the child. Either say "write a
conventional-commit message in the repo's style" or add the field to the plan at vet time.

## Amendment (2026-12-03) — the two `needs-auth` line numbers above are the DESKTOP file's, and the files have since moved into the crate

Quoted verbatim from *The open `needs-auth` work* above: **"PRODUCED at `src/mcp/http.rs:181` (the 401
arm), CONSUMED at `src/mcp/manager.rs:187` (the manager's own needs-auth *state*, a different concept with
its own tests)"**. The census it carries — **31** occurrences across **9** files, and the `needs_auth`
**8** across **4** — is untouched, and so is the finding's point: producer and consumer are different
concepts and the manager's auth-state machine needs no edit.

**The one thing that moved is where those two files live.** Both were desktop paths when this record was
written; both now live in the `fulcrum-harness` crate (`src-tauri/Cargo.toml` names the pinned version),
which is why the tokens above now read `src/…` — a pure path-token swap, per ADR 0125's 2026-12-03
carve-out, and nothing else in that sentence changed. **The `:181` / `:187` suffixes are the desktop
file's positions on the day they were written and they do NOT transfer to the crate**: the crate is a
separate repository whose line numbers move with no record in this tree's history, so a reader who opens
those numbers in the crate finds unrelated code. **Locate the two sites by content, which is stable and is
what the sentence already describes** — in the crate's `src/mcp/http.rs` the producer is the arm that
tests the response status for `401` on an OAuth server and returns the literal `"needs-auth"` string; in
the crate's `src/mcp/manager.rs` the consumer is the match arm on that same literal that sets the server's
state to `NeedsAuth`. Both are single greps for `"needs-auth"` in the respective file. **No crate-internal
line number is given here on purpose** — ADR 0125's 2026-12-03 amendment forbids one in new prose for
exactly the reason this pair just demonstrated.
