---
status: current
last-verified: 2026-12-27
verified-by: local code and design research — 3 researcher angles, repository commit 4ea390d2437cf27d82ef1b763c86021aa136f172
task: tsk_5d6b7eab-3391-45bd-9f6b-db0c8b0b899e
---

# Explicit Lever pull/replace behavior for cross-PC corpus recovery

## Settled research question

Can Archimedes add an explicit **Pull now** action that lets a second PC recover synced board data without first uploading its local corpus, and does that action also provide a destructive **Replace** recovery operation?

## Executive Summary

**Pull now is feasible and should be the first deliverable.** It can reuse the existing page-pull and apply pipeline while skipping the dirty-push phase. It is an incremental operation that preserves local-only records; it can still apply remote updates and tombstones, and it does not make the local database identical to the server.

**A true Replace operation is a separate destructive recovery feature, not a small addition to PR #357.** It needs an approved scope, explicit conflict policy, backup/recovery, and rules for local-only records, dirty markers, parked records, tombstones, and the pull cursor. Implementing it as “clear local tables, reset the cursor, and pull everything” would risk unsynced edits and would violate existing recovery invariants.

The recommended product sequence is:

1. Add **Pull now** with `pushed = 0`, preserving local-only data and existing sync safeguards.
2. Be explicit in the UI that Pull is incremental and may retain local-only records and conflicts.
3. If the user still requires an exact overwrite, specify **Replace** separately before implementation.

This is separate from PR #357, which concerns restoration of the vault key from the OS keyring rather than corpus synchronization. GitHub places PR #357’s merge commit on `bugfix/lever-sync-runtime-panic`, which has diverged from `main`; it is not currently an ancestor of `main`.

## Findings

### 1. The current UI has no pull-only or replace action

**Verified.** Settings → Sync exposes **Seed this device** and **Run a cycle**. Seed pushes the entire local corpus; Cycle drains parked records, pushes local dirty entries, and then pulls. The TypeScript mode union also contains only `seed | cycle`.

Sources:

- `src/components/settings/SyncSection.tsx:772-845` — the two buttons, mode union, caption, and result rendering.
- `src/lib/tauri/commands/lever.ts:285-365` — `LeverSyncOutcome.mode: "seed" | "cycle"` and the `leverSyncNow` wrapper.
- `src-tauri/src/commands/lever/sync.rs:55-105` — the Rust mode enum and exact lowercase parser.
- `src-tauri/src/lever/sync/engine.rs:262-290` — Seed pushes and deliberately leaves the pull cursor untouched.
- `src-tauri/src/lever/sync/engine.rs:306-470` — Cycle performs park drain, dirty push, then pull.

**Implication:** Pull now needs a new mode and a new engine entry point or a carefully separated pull-only composition. It cannot be implemented by relabeling Cycle.

### 2. The existing pull/apply path is reusable

**Verified.** `SyncEngine::pull_pages` reads from the stored cursor, requests every page, invokes the callback before advancing the cursor, and persists the cursor with a compare-and-set that refuses backward movement. `apply_pulled_version_checked` opens sealed records, applies supported records in dependency order, handles tombstones, parks missing-parent records, and acknowledges only version-matched dirty entries.

Sources:

- `src-tauri/src/lever/sync/engine.rs:529-590` — page loop and cursor ordering.
- `src-tauri/src/storage/db/lever_sync.rs:129-210` — cursor reads, plain upsert, and forward-only compare-and-set.
- `src-tauri/src/lever/sync/apply.rs:162-245` — version-checked application and dirty-snapshot acknowledgement.
- `src-tauri/src/lever/sync/apply.rs:539-554` — parent-before-child kind order for all seven supported kinds.
- `src-tauri/src/storage/db/lever_dirty.rs:303-368` — dirty snapshot and revision-checked acknowledgement.

**Inference:** a Pull-only engine method can compose `take_dirty_snapshot`, `pull_pages`, and `apply_pulled_version_checked` without calling `sync_once` or the dirty-push block. The implementation should avoid duplicating the apply logic and should preserve the existing event and cursor behavior.

### 3. Pull now is incremental, not an exact server snapshot

**Verified.** The normal pull starts at the stored cursor, or zero only when no cursor exists. It applies returned records and tombstones; it does not enumerate the server corpus and delete local rows absent from a response. `LeverClient::manifest()` exists but has no production caller in the inspected tree and returns metadata without payloads.

Sources:

- `src-tauri/src/lever/sync/engine.rs:542-590` — stored-cursor start and forward-only advancement.
- `src-tauri/src/lever/sync/apply.rs:162-536` — apply/tombstone/park behavior rather than whole-corpus reconciliation.
- `src-tauri/src/lever/client/http.rs:441-460` — manifest client method.
- `src-tauri/src/lever/client/types.rs:166-193` — manifest records contain `record_id`, `version`, `size`, and `updated_at`, but no payload.

**Consequence for the requested recovery:** if the receiving PC has already advanced its cursor, Pull now will not replay older records that the user wants to overwrite. A full replay or manifest-based reconciliation would be a distinct recovery design. A manifest can support planning or diffing, but it does not remove the need to fetch and open payloads.

### 4. The synced corpus is seven board-oriented kinds; coding sessions remain local

**Verified.** The synced kinds are Space config, stages, workflow actions, workflow edges, tasks, task artifacts, and remote task-session links. Coding sessions, messages, and native messages are machine-local and are skipped rather than written on pull.

Sources:

- `src-tauri/src/lever/sync/walk.rs:1-17` and `:247` — corpus scope and seven-table walk.
- `src-tauri/src/lever/sync/apply.rs:55-70` — `is_synced_kind` includes exactly the seven supported kinds.
- `src-tauri/src/lever/sync/apply.rs:539-554` — apply order includes RemoteTaskSession last.
- `src-tauri/src/lever/sync/apply.rs:210-230` — legacy coding-session records and tombstones are skipped.
- `docs/decisions/0147-lever-client-record-identity-and-payload-schema.md:9-23` — current synced-kind and tombstone amendment.

**Recommendation:** retain this boundary for Pull and Replace. Pull must not touch coding sessions, chat sessions/memories, general Settings, provider credentials, `spaces.trusted`, or local UI ordering. Cards #125 and #126 have committed plans for chat sessions/memories and full Settings sync, but those features are not implemented in this tree; they remain outside Pull's current corpus and must not be silently included.

### 5. Portable Space identity affects what can actually land

**Verified.** Cross-PC Space mapping exists through `space_sync_links`. Incoming portable records are remapped through `local_space_path_for_sync_key`; unresolved portable Spaces can remain parked until the user opens or links the Space. `spaces.trusted` and `spaces.sort_order` are explicitly local in the related committed design.

Sources:

- `src-tauri/src/storage/db/space_sync.rs:20-112` — portable row conversion and local/wire identity handling.
- `src-tauri/src/storage/db/space_sync.rs:656-709` — `space_sync_links` schema and lookup methods.
- `src-tauri/src/lever/sync/apply.rs:587-630` — incoming Space remapping and unresolved-link behavior.
- `src-tauri/src/lever/sync/engine.rs:645-655` — parked records for unlinked portable Spaces wait for a local link.
- Card #121 `plan` artifact, “Cross-PC Space Identity and Path Remapping for Lever Sync,” Spec and Decisions 4–6.

**Consequence:** recovery first requires the correct Space to be present or explicitly linked on the receiving PC. Pull should report parked/unresolved records rather than claiming that every remote record was restored.

### 6. Existing conflict handling is not “remote wins”

**Verified.** Tasks and task artifacts compare local and pulled `updated_at`; when the local row is newer, the local row is kept and marked dirty for a later push. Stage and workflow writers do not all have the same conflict clock. Pull also deliberately preserves local layout/derived columns such as task `number` and task/stage `sort_order`.

Sources:

- `src-tauri/src/storage/db/lever_apply.rs:307-390` — task conflict comparison and never-write columns.
- `src-tauri/src/storage/db/lever_apply.rs:428-475` — task-artifact conflict handling.
- `src-tauri/src/lever/sync/apply.rs:760-809` — local conflict re-marking and timestamp parse behavior.
- `src-tauri/src/storage/db/lever_apply.rs:9-25` — rationale for preserving local layout and derived values.

**Consequence:** Pull now cannot promise to overwrite every local edit. A user who explicitly wants the remote version to win needs a separate conflict policy, likely scoped to Replace or a clearly named recovery action. Silently changing the normal conflict rule would alter ordinary synchronization behavior.

### 7. Dirty, parked, and cursor state are recovery safeguards, not disposable caches

**Verified.** Dirty entries are acknowledged by `(record_id, revision)` so a newer local edit survives an older acknowledgement. Parked blobs are retained so records whose parents have not arrived can later apply; retiring at the attempt cap does not itself delete the row. The pull cursor is protected against rewind.

Sources:

- `src-tauri/src/storage/db/lever_dirty.rs:342-368` — revision-checked dirty acknowledgement.
- `src-tauri/src/lever/sync/engine.rs:599-625` — park drain invariants and cap behavior.
- `src-tauri/src/lever/sync/engine.rs:645-655` — unlinked portable Space park behavior.
- `src-tauri/src/storage/db/lever_sync.rs:155-210` — plain cursor upsert versus guarded advancement.

**Recommendation:** Pull now must not clear `lever_dirty`, clear `lever_parked`, or reset `lever_sync_state`. It should use a dirty snapshot for acknowledgement and advance the cursor only through the existing guarded path.

### 8. Deletion propagation is incomplete for tasks and artifacts

**Verified.** Production tombstone call sites exist for stages and workflows, and remote task-session deletion has its own path. The current ADR amendments state that Task and TaskArtifact local deletes do not currently enqueue tombstones. The database also documents that Task has no normal delete verb; direct `DELETE FROM tasks` appears in tests.

Sources:

- `docs/decisions/0147-lever-client-record-identity-and-payload-schema.md:18-27`.
- `docs/decisions/0150-the-tombstone-id-grammar.md:9-35`.
- `src-tauri/src/storage/db/mod.rs:1442-1452` — Task deletion and foreign-key rationale.
- `src-tauri/src/storage/db/remote_task_sessions.rs:282-314` — a deletion path that does mark a tombstone.

**Consequence:** an exact Replace operation cannot rely on existing deletion propagation to converge every kind across PCs. This is a prerequisite design issue for Replace, not a reason to block the non-destructive Pull action.

### 9. Replace has no safe existing whole-corpus primitive

**Verified.** The apply path performs per-record upserts and tombstones, not a corpus-wide replacement. The closest destructive pattern is workflow-graph replacement, which captures prior identities, deletes/inserts, and creates corresponding dirty/tombstone markers in one transaction. No general Lever corpus backup/restore facility was found.

Sources:

- `src-tauri/src/storage/db/workflow_v2.rs:855-980` — transactional graph replacement and marker handling.
- `src-tauri/src/storage/db/stages.rs:586-648` — transactional stage deletion and tombstone behavior.
- `src/components/workflows/WorkflowConfirmApplyDialog.tsx:19-166` — destructive-action confirmation precedent.
- Repository-wide read-only search found no Lever backup/restore command or whole-corpus replacement method.

**Inference:** Replace should be designed around an explicit scope and atomic recovery transaction, with a backup or export/restore mechanism. It should not be exposed as a second ordinary Settings button without a confirmation and recovery story.

### 10. PR #357 is related infrastructure, not the corpus feature

**Verified.** GitHub reports PR #357, “feat(lever): restore vault keys from OS keyring,” merged on 2026-12-26 with base `bugfix/lever-sync-runtime-panic` and merge commit `8188fb2c606357c67d614650834e7a71dcf41d4d`. GitHub's comparison of `main...8188fb2c…` returned `status: diverged`, `ahead_by: 2`, `behind_by: 3`; the bugfix branch points at that merge commit. Thus the merge commit is not an ancestor of the researched `main`. No tracked `vault_keyring` or `keyring` file was present at the researched HEAD.

Source:

- GitHub PR #357 API: <https://github.com/archimedes-codes/archimedes/pull/357> (base and merge metadata retrieved 2026-12-27).
- GitHub compare API: <https://github.com/archimedes-codes/archimedes/compare/main...8188fb2c606357c67d614650834e7a71dcf41d4d> (diverged; 2 ahead, 3 behind).
- Researched tree: commit `4ea390d2437cf27d82ef1b763c86021aa136f172`.

**Recommendation:** keep PR #357 and this feature separate. The keyring branch is not on `main`; before planning integration, verify the receiving PC’s actual unlock state and whether the keyring flow is needed there. Do not claim that PR #357 is shipped on `main` solely because GitHub marks it merged.

## Options and Recommendation

| Option | What it does | Benefits | Costs / risks | Recommendation |
|---|---|---|---|---|
| **Pull now** | Pull pages after the stored cursor; do not push dirty entries; apply through the existing path | Small, reusable extension; preserves local-only data and sync safeguards; directly useful for ordinary cross-PC recovery | Does not replay the full server corpus or guarantee remote-wins; local-only records and newer local edits may remain | **Implement first** |
| **Cycle with push suppressed** | Reuse Cycle but skip its dirty-push phase | Minimal conceptual change | Requires refactoring a large method with park, push, and pull responsibilities; easy to accidentally change normal Cycle behavior | Prefer a dedicated pull-only method over a fragile flag inside Cycle |
| **Full replay from cursor zero** | Re-pull the entire record history through the normal cursor | Can revisit older records | Rewinds a deliberately forward-only cursor; can reapply old conflicts/tombstones; does not itself remove local-only rows | Do not use for ordinary Pull; require a dedicated recovery design |
| **Destructive Replace** | Replace a defined local corpus scope with the remote corpus | Can provide an exact recovery when incremental Pull is insufficient | Highest risk: data loss, conflict policy, incomplete deletion propagation, cursor/dirty/park interactions, and no existing backup facility | **Separate specification and approval required** |

### Recommended Pull-now contract

- Send **no records** to Lever: `pushed = 0` and no dirty-push calls.
- Apply only the seven existing synced kinds; skip legacy coding-session records as today.
- Preserve coding sessions, messages, chat data, provider/settings secrets, trusted state, and local layout columns.
- Do not delete local rows merely because they have no remote counterpart.
- Preserve the existing task/artifact conflict behavior unless a separate remote-wins recovery mode is explicitly approved.
- Preserve the dirty queue and existing parked blobs; do not clear either wholesale. Use a dirty snapshot for acknowledgement and advance the cursor only through the existing guarded path.
- If parked records are drained as part of Pull, use the existing drain path and report the result separately; otherwise leave them for the next Cycle. Do not describe either choice as a full restore.
- Surface applied, deleted, skipped/parked, refused, and conflict counts accurately; do not report a full replacement.
- Reuse the existing enrolment, pairing, unlock, event, and error surfaces.

### Replace decisions still requiring approval

Before Replace is designed or implemented, the user must choose:

1. **Scope:** one Space, all synced records for one Lever user, or a broader corpus.
2. **Conflict rule:** remote wins, local wins, or user-resolved conflicts.
3. **Local-only records:** preserve, remove, or archive; coding sessions should remain excluded unless separately requested.
4. **Unsynced edits:** preserve, discard with explicit confirmation, or include in backup/export.
5. **Recovery:** create a backup/export and define restore behavior before promising undo or recoverability.
6. **Cursor:** use a separate full-snapshot read path rather than silently rewinding normal sync state.
7. **Deletion convergence:** close the Task/TaskArtifact tombstone gap or explicitly define a non-propagating replacement scope.

## Evidence

Primary evidence is the checked-out source at commit `4ea390d2437cf27d82ef1b763c86021aa136f172`, supplemented by ADR 0147, ADR 0150, card #121's committed plan, and GitHub PR #357 metadata. These are primary repository sources and therefore higher credibility than secondary summaries. No external API behavior was assumed beyond the checked-in Lever client types and ADRs.

Research method: three parallel read-only researcher angles covering (1) current sync implementation, (2) related cards/designs, and (3) destructive recovery safeguards. Findings were cross-checked against the cited source files.

## Unresolved Contradictions

- **Cursor semantics versus full recovery:** the existing cursor is intentionally forward-only, while a full cross-PC recovery may require replaying older records. These are different operations; Pull now should not silently redefine the cursor.
- **“Overwrite” versus existing conflict semantics:** Tasks and artifacts can keep newer local rows, while some other kinds lack equivalent conflict clocks. A universal remote-wins claim is not supported by current code.
- **Related card population:** ADR 0147's current amendment names seven synced kinds, while ADR 0150's current amendment names five production tombstone kinds. These are not necessarily contradictory—the latter concerns production tombstone call sites—but deletion behavior must be assessed per kind rather than inferred from the corpus list.
- **PR #357 integration:** GitHub marks PR #357 merged into `bugfix/lever-sync-runtime-panic`; remote comparison shows its merge commit diverged from `main` (2 ahead, 3 behind). Branch placement is therefore established, but its runtime effect on the receiving PC remains unknown.

## Gaps

- **User intent:** the original request does not establish whether the desired result is incremental Pull or an exact destructive Replace. The recommendation is Pull now first; Replace requires explicit product approval.
- **PR #357 integration:** the branch placement is now verified as diverged from `main`; verify the actual unlock state of the receiving PC before planning around the keyring flow.
- **Full-snapshot protocol:** determine whether Lever's manifest and record APIs are sufficient for a safe full recovery or whether a new server/client snapshot endpoint is needed.
- **Backup format and location:** no existing Lever corpus backup/restore facility was found; Replace planning must define one.
- **Deletion convergence:** Task and TaskArtifact tombstone production paths need resolution before Replace can promise cross-PC deletion convergence.
- **Next step:** plan the non-destructive **Pull now** mode from this report; do not start Replace planning until its scope and safety decisions are approved.
