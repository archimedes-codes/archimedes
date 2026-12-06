---
status: current
last-verified: 2026-11-27
verified-by: 6 parallel researchers (schema+migration / task→session ownership / board UI surface /
  verb surface & host tools / web prior art ×9 products / decision-corpus audit) at HEAD `ec5f4f3` on
  2026-11-27, + main-agent re-verification of the four load-bearing claims (the `gate` table ban at
  `db/tests/open.rs:1250-1258`, the 19-fixture loop at `open.rs:1117-1141` and the absence of any
  `CREATE TABLE tasks` in `db/tests/support.rs`, the `delete_stage` card count at `db/stages.rs:408-423`,
  and the code-line headrooms of `db/mod.rs` / `db/tests/open.rs` / `src/store/tasks.ts` measured with
  `check-file-size.sh`'s own predicate). **No test was executed** — every "this test reddens" below is a
  reading of the assertion, not a run. Sources: this checkout; `CONTEXT.md`; 114 ADRs in
  `docs/decisions/`; `docs/features/`; `docs/research/`; official docs of Linear, GitHub, Trello, Atlassian,
  Notion, Asana (API only — help centre cookie-walled), Todoist, Shortcut, Plane.
---

# Task archive, and the cascade to the Sessions a Task owns

The request was: *"I want a new kind of type of card/col whatever on the workflow — I want to be able
to archive tasks, so when a task gets archived all the sessions it owns also get archived."*

## Executive summary

Four findings change the shape of the request, in descending order of how much they move it.

**1. There is no archive AND no delete for a Task.** `tasks` has no `archived` column
(`src-tauri/src/storage/db/mod.rs:1442-1453` — ten columns, none a flag), and `DELETE FROM tasks`
occurs exactly once in the whole tree, inside a test that exists to pin numbering. Four separate
comments state it as an invariant: *"A Task has no delete verb at all"*
(`db/mod.rs:1509`, `db/mod.rs:1598`, `db/rows.rs:468`, `db/tests/artifacts.rs:28`). So this is the
**first Task lifecycle verb**, not a widening of one. `CONTEXT.md:399` currently bans the vocabulary:
`_Avoid_: … archived task (nothing archived anything)`.

**2. "A card/col whatever on the workflow" is the one shape that already works today, and it is the
wrong one.** Stages are user-editable per-Space rows, so typing "Archived" into the shipped
*Add column* field (`src/components/workflows/AddStageField.tsx:70`) creates an Archived column right
now and nothing refuses. But a Stage is a **workflow node**, and five mechanisms treat every Stage
uniformly with no way to say "this is a bin, not a step" — see F2. **0 of 9 surveyed products render
an Archived column on the default board.**

**3. The cascade has no industry precedent for this edge type, and the repo's own glossary forbids it.**
`CONTEXT.md:113-115` defines an **Archived session** as one hidden *"by an explicit user action"* whose
flag *"changes only via explicit archive/unarchive"*; the census in F3 finds **four** callers of the
whole archive machinery and every one terminates in a hover-button click. Prior art is unanimous on
the discriminator that matters — **containment edges cascade, reference edges never do** — and
`task_sessions` is a reference edge. **The owner has ruled in favour of the cascade anyway** (see the
ruling below and "What the ruling buys you"); the evidence is recorded here so the ADR argues against
it explicitly rather than discovering it later.

**4. Archive-as-a-visibility-filter leaves a latent money bug.** The auto-advance chain is
**state-blind**: `Db::card_of_session` (`db/session_card.rs:130`) and `decide` (`db/advise.rs:210`)
apply no hide predicate and have no arm for "this card is not in a runnable state". An archived card
whose Session settles is moved to the next column **and re-launched** (`src/store/workflowChain.ts:414`
→ `src/store/taskLaunch.ts:475` → `moveTask` + a fresh Session). If archive is a renderer filter, the
card is written and moved while nobody can see it, and the spend continues. **Any implementation of
this feature must include a chain guard.**

## Owner ruling (2026-11-27)

Asked directly, with the counter-evidence in front of them, the owner chose:

> **Yes — cascade archive to the Task's Sessions.**

This is the same posture as `database-size-unbounded-transcript-growth.md`, where correction 5 argued
the archive trigger was unnecessary on a *bytes* measurement and the owner reinstated it anyway because
the real value was that *"retention becomes user-caused and immediate rather than a timer"*. That
document's lesson applies here: **the counter-evidence is not retracted by the ruling, it is the design
constraint list.** "What the ruling buys you" below is the honest bill, and each item is a decision the
ADR must make rather than a problem to solve in code.

---

## Findings

### F1 — "The sessions a Task owns" is not one question, and the two main answers disagree for ~30% of cards

`task_sessions(task_id, session_id, stage_slug)` (`db/mod.rs:1454-1459`) is a many-to-many join with
**no `UNIQUE(session_id)`**, **no foreign key on `task_id`** (deliberate, ADR 0090 — a board that
cascaded away with a tab close would *"lose a person's whole workflow to a click that deletes nothing
else"*), an `ON DELETE CASCADE` FK on `session_id`, **one** production writer, and **zero** deleters:
`DELETE FROM task_sessions` does not exist anywhere in the repository, in production or in tests. A
link is permanent until the Session row itself is deleted and the FK takes the link with it.

Measured reality (`docs/research/mark-done-as-the-node-completion-signal.md:358-370`): **101 links
across 104 cards; 31 cards hold more than one link.**

Two tie-breaks already coexist and disagree with each other:

| Rule | Used by | Prefers |
|---|---|---|
| newest link (`MAX(rowid)`) | the `T12` badge (`db/board.rs:454`), the auto-advance chain (`db/advise.rs:236-238`), and the Session's effective Space (`db/session_card.rs:33-38`) | the most recently inserted link |
| stage-matching, newest only as fallback | `pick_compact_target` (`src-tauri/src/commands/tasks.rs:437-449`) | the link whose frozen lane matches the stage being left |

Defensible readings of "owns", and whether each is writable today:

| # | Definition | SQL today |
|---|---|---|
| A | every Session ever linked (`SELECT session_id FROM task_sessions WHERE task_id = ?1`) | ✅ exists verbatim as `Db::task_sessions` (`db/board.rs:379`) |
| B | only those the board currently displays | ⚠️ `get_board`'s statement (`db/board.rs:106-111`) — INNER JOINs `sessions`, Space-scoped |
| C | the single badge/chain owner | ⚠️ writable, but every existing read goes session→task, not task→sessions-newest |
| D | sessions whose **newest** link is this Task (`NOT EXISTS` a newer link) | ⚠️ writable, implemented nowhere; respects the 31-of-104 reality |
| E | main sessions only (exclude subagents) | ✅ trivially, and currently a no-op filter (`db/board.rs:96-99`) |
| F | only non-archived ones (idempotent cascade) | ✅ trivially, implemented nowhere |
| G | a Task's sessions **plus their subagent children** | ✅ two nested `IN` subqueries; no verb; and archiving a child is inert — `list_sessions` hides `is_subagent = 1` in both arms (`db/sessions.rs:241`, `:249`) |
| H | sessions in the Task's Space (`cwd` proxy) | ❌ rejected by the codebase itself (`db/board.rs:78-85`; `database-size-unbounded-transcript-growth.md` calls the `cwd` proxy *"unusable in the design's own analysis"*) |

**A and D name different sets for roughly a third of cards.** The cascade must name which it means.

Two further facts about the link: `INSERT OR IGNORE` means the **first** link's frozen stage is
immortal (`db/board.rs:340-349`, pinned by `link_session_records_the_task_and_stage_and_keeps_the_first`),
and `start_task_session` is **not atomic** — the Session is started (`commands/tasks.rs:1753`) and the
link written afterwards (`:1756`), so a live, unlinked Session is a reachable shipped state that no
task→sessions query can ever see.

### F2 — The board is a pure projection of `stages`, and an Archived column is free but wrong

Columns come from the `stages` rows with no client-side filtering, no synthetic column, no section:
`src/components/TasksBoard.tsx:148` → `:336` → `:626`, backed by `db/board.rs:43-56`. The load-bearing
invariant is `db/board.rs:139-152`: **a card whose `stage_slug` matches no Stage row is DROPPED from
the payload, not greyed.**

Stages are fully user-managed — add (`store/tasks.ts:980`), rename (`:1009`, slug frozen), delete
(`:1257`), reorder (`:1242`) — and since ADR 0120 the **workflow settings panel is the sole owner** of
the per-column fields (`CONTEXT.md:379`). What breaks if the user's new "Archived" column is an
ordinary Stage:

1. `src/lib/workflowGraph.ts:83-92` — when `next_slugs` is `NULL` (which is every seeded board,
   `db/stages.rs:584-586`) the next step is literally **the column at `sort_order + 1`**. Put the bin in
   the middle and every unconfigured column before it paints a launch pill that **starts a Session**.
2. `setStageAuto` can be switched on it (`workflows/NodeSettingsBody.tsx:486`) and `db/advise.rs:434`
   checks only "is the launched column auto" — so a chain can advance **out of the bin**.
3. `mark_done`'s edge selection (`db/advise.rs:655-697`) reads `next_slugs[0]` / `next_outcomes` — plain
   arrays with no reserved value.
4. Dragging into it runs `move_task`, which reads the destination's `on_enter` (`commands/tasks.rs:696`)
   — the archive act is indistinguishable from a workflow advance.
5. `db/stages.rs:431-449` refuses to delete a column another column points at, so a bin you wired up
   becomes undeletable. `docs/features/task-board-known-gaps.md` §8 records that **a configured
   `next_slugs` can never be un-configured**.

Vocabulary: `CONTEXT.md:358` bans *column* for the row and offers no archival sense of Stage;
`CONTEXT.md:369` states the anatomy argument against a third card control (*"a second action pill is
where that anatomy fails"*); `CONTEXT.md:399` bans *archived task*.

### F3 — The cascade: no batch primitive, no precedent, and it is the first machine-caused archive

**The archive machinery, end to end** (all four callers, verified):

| Layer | Site |
|---|---|
| column | `db/mod.rs:1350` `archived INTEGER NOT NULL DEFAULT 0`, gated at `:806-815` |
| `Db` verb | `db/sessions.rs:327-334` — `UPDATE sessions SET archived = ?2 WHERE id = ?1`; id-only, autocommit, `Ok(false)` on no match |
| command | `commands/history.rs:178` → `set_session_archived_core:247` |
| store | `src/store/sessions.ts:1981` `archiveSession` / `:2060` `unarchiveSession` |
| UI | `src/components/spaces/SessionRow.tsx:151` (hover Archive) and `spaces/ArchivedSessionRow.tsx:88` (hover Unarchive) |

**Nothing else calls it.** No boot sweep, no `delete_space`, no retention tick, no `move_task`, no
`mark_done`, no auto-advance path. A task cascade is the first non-user-initiated writer of
`sessions.archived`, against a glossary definition that says the flag *"changes only via explicit
archive/unarchive"*.

Why a batch is not free:

- **No transaction wrapper is possible for the full operation.** `commands/history.rs:242-245`: *"The
  flush also may NOT happen inside a transaction: it writes through the same `Db` whose connection this
  function's other steps hold, so flushing while a transaction were open would deadlock. Hence three
  separate autocommit calls."*
- Each live Session in a batch gets its own `closeSessionCommand` → its own Worker reap with its own
  grace window → its own async `session-closed`. Each close is `.catch(err => console.error(…))`
  (`sessions.ts:2054-2056`). A 20-session cascade can fail 20 times with **zero user-visible signal**
  (21 such `console.error`-only sites are already catalogued in `docs/reviews/2026-10-22-codebase-improvement.md`).
- The only N-at-once precedent is `settings/SessionsSection.tsx:202-213`: `Promise.allSettled(ids.map(…))`.
- Archiving a **live** Session skips the retention prune unconditionally (`history.rs:255`, `!is_live`),
  so a cascade over live sessions reclaims *less* than archiving one stored session does.
- A stalled Session's close no-ops silently (`sessions.ts:2049-2052`): the flag lands, the row stays
  visible in its Space group until next boot. In a batch, some rows move and some don't, indistinguishably.

What the cascade **cannot** do, per ADR 0016 and ADR 0118: it may hide Sessions; it may **not** delete
or prune them on a timer (`archived = 1` rows are never swept), it may not clear the sticky flag
implicitly, and a mid-cascade Delete hands the user a door that silently severs `task_sessions` links
via the FK cascade — after which the Task reports 0 sessions and its summed cost drops.

### F4 — The migration is blocked by a deliberate, recently-touched pin, and the fixture cost is 19 tests

Verified at `db/tests/open.rs:1250-1258`:

```rust
for table in ["tasks", "task_sessions", "task_artifacts", "workflow_runs"] {
    let gated = format!("gate(&mut conn, \"{table}\"");
    assert_eq!(source.matches(&gated).count(), 0,
        "`{table}` is a NEW TABLE, not a new column — it must not appear in a `gate(` call")
```

Its stated premise (`:1221-1224`) is *"a gate on any of them would be a lie… a pre-existing database
held a `tasks` table of some other shape, **which it never did**."* **That premise has rotted** —
`tasks` shipped, real databases hold its 10-column shape, and SQLite has no other way to add a column.
The honest path is to amend the pin's premise (naming only `task_sessions` / `task_artifacts` /
`workflow_runs`), not route around it. ADRs 0119 and 0120 both **re-assert** this ban while re-stamping
the gate count, so expect it to be argued in review rather than waved through.

The fixture cost, verified: `each_cluster_schema_omits_exactly_one_gated_column` (`open.rs:1028`) probes
`pragma_table_info` per fixture and asserts **exactly one** gated column is missing (`:1135-1140`), and
`db/tests/support.rs` contains **no `CREATE TABLE tasks` in any legacy macro** (verified: its `CREATE
TABLE` sites are `spaces`, `sessions`, `stages`, `messages`, `native_messages` only). `SCHEMA`'s
`CREATE TABLE IF NOT EXISTS tasks` therefore hands every fixture an empty 10-column table **missing
`archived`**, so all **19** iterations report 2 missing columns and all 19 fail. Fixing it needs a
`legacy_tasks_*` macro arm, a 20th fixture, `fixtures: [(&str,&str); 19]`→20, and
`GATED: [(&str,&str); 22]`→23.

The migration pattern itself, for reference: add to `SCHEMA` **appended last**, add one `gate` call in
`Db::open` after `execute_batch(SCHEMA)` (`:748`), no registration anywhere else (the probe *is* the
registration), a legacy-database test (`archived_column_migration_on_a_preexisting_db`,
`open.rs:171-247` is the model), a fixture in `support.rs`, and for a `NOT NULL DEFAULT 0` flag an
arrives-zero assertion (`tests/migrations.rs:731` is the model). `sessions.archived` (`:806-815`) and
`spaces.trusted` (`:792-804`) are both direct precedents. **`archived` belongs to the DEFAULT family**
(`stages.auto`: *"OFF is not a convenience default, it is the statement that this release adds a
capability and does not use it"*), not the DEFAULT-less `cost_usd`/`parent_session_id` family.

`migrations.rs` holds only the four gate **data steps** and calls no gate; there is no `PRAGMA
user_version`-style migration registry.

### F5 — File-size headroom: the cliff is in the test tree

Measured with `check-file-size.sh`'s own predicate (`grep -vcE '^[[:space:]]*(//|\*|/\*|$)'`),
cross-checked against three ledgered entries:

| File | code lines | class / gate | headroom |
|---|---|---|---|
| `db/tests/open.rs` | **984** | test, 1,000 hard, **un-ledgered** | **16** — the mandatory edits exceed this |
| `db/tests/migrations.rs` | 931 | test, 1,000 | 69 |
| `db/tests/board.rs` | 965 | test, 1,000 | 35 |
| `db/mod.rs` | **692** | prod, 700 seed / 800 hard, un-ledgered | **8** to the seed threshold |
| `db/tests/tasks.rs` | 826 | test, 1,000 | 174 |
| `src/store/tasks.ts` | 649 | prod, **ledgered at 710** | the ratchet refuses +1 over the ledger |
| `commands/tasks.rs` | 663 | prod, 800 | ~137 |

`db/tests/open.rs` needs either a `--update` ledger entry (legitimate — the test ledger already carries
`db/tests/sessions.rs` at 1,152) or a subject split under ADR 0113's mirror naming. `db/mod.rs` crossing
700 does not redden CI by itself; it means the next change to it needs a ledger entry, and a house-style
gate comment block runs 13–48 lines (`:792-804`, `:1018-1065`).

`src/store/tasks.ts` is at its ledger number for a documented reason — `moveTaskVerb` was extracted to
`src/store/taskMove.ts` precisely because *"the ratchet refuses a baselined file gaining even one"*.
**A new task verb goes in a new file with a mirror test sibling (ADR 0113), not in `tasks.ts`.**

### F6 — The verb itself is cheap: fully Client-side, zero crate files

ADR 0102's classification rule is **data ownership, not capability**: *"the board is the Client's
SQLite, so the board's verbs are the Client's."* `impl TaskStore for Db` was **deleted** —
`seams.rs`'s header records *"the crate no longer knows Tasks exist"* — so a `Db::set_task_archived`
needs **no trait entry**. ADR 0122 measures the friction this removed (*"13 crates.io pin bumps and 14
hand-run, irreversible `cargo publish`es in 18 days"*); ADR 0121 states the rule: *"one commit, one
repo, zero crate files."*

There are **eight** host tools today, not seven (ADR 0102's "7" predates `mark_done` in #224):
`list_board`, `get_task`, `create_task`, `edit_task`, `move_task`, `get_artifact`, `write_artifact`,
`mark_done` (`agent/host_tools/specs.rs:63-165`). **No `archive_session`, no `task_archive`.**

Count pins a new verb must edit, or it goes green on nothing:

| File | Pin |
|---|---|
| `agent/host_tools/tests/surface.rs:20` | `const HOST_TOOL_NAMES: [&str; 8]` — a deliberate literal, *"deriving the expected set from `host_tool_specs()` would make the assertion tautological"* |
| `…/surface.rs:73-131` | the sorted 27-name composed-set literal **and** `assert_eq!(names.len(), 27)` → 28 |
| `…/surface.rs:164` | `every_host_tool_spec_advertises_the_keys_its_executor_reads` `cases` table — looks up by name, so a new verb without a row is simply **unpinned** |
| `commands/settings.rs:907-921` | the explicit HOST loop, whose comment reads *"**Every new host verb goes here**"* — the only pin that notices a new verb reaching Settings |
| `src/lib/tauriBarrel.test.ts:1179, :1190` | `TAURI_PUBLIC_API` set comparison — add the TS wrapper to **both** lists (ADR 0074: all IPC travels through the barrel) |
| `scripts/check-commands.sh` | **blind-walk tripwire, not a count pin** — adding/removing commands never reddens it, but a registered command with no *literal* `invoke("…")` consumer in `src/` is a hard exit 1 |

Two spec-text constraints (`specs.rs:29-56`, enforced by `surface.rs:137`): no substring `read`, no
substring `subagent`, anywhere in name/description/parameters, even inside a word. **`archive` is clean.**

**Blocked only if** archive state must reach the frontend *through a session row*: `SessionRow` and
`SessionInfo` are `fulcrum_harness::store_rows` re-exports (`db/mod.rs:47`, `types.rs:21`), and
`advise.rs:9-12` records this is exactly why `ready` never entered `SESSION_COLUMNS`. That costs an
irreversible `cargo publish` + pin bump. `TaskRow`/`BoardRow`/`TaskDetail` are **desktop** types and are
not blocked.

Also blocked: per-agent narrowing. `narrow` tests membership against the crate's 19 engine names, so a
definition with `tools: [task_archive]` narrows to nothing and ADR 0067's *emptied-means-absent* hands
the child the **parent's** full set. Accepted upstream (`docs/features/permissions-model.md` §f.2).
**"Only agent X may archive" is not writable today.**

### F7 — The sharpest semantic interaction, and the numbering answer

`delete_stage`'s refusal reads the card count (`db/stages.rs:408-423`, verified):

```rust
"SELECT COUNT(*) FROM tasks WHERE space_path = ?1 AND stage_slug = ?2"
…
if cards > 0 && relocate_to.is_none() {
    return Err(BoardError::StageNotEmpty { slug, count, available: available_slugs(…)? });
}
```

**An archived card still in a column blocks deleting that column** unless this count gains
`AND archived = 0` — while the bulk relocation two statements later (`stages.rs:477`,
`UPDATE tasks SET stage_slug = ?3 WHERE … stage_slug = ?2`) must **not** filter, because archived cards
still exist and must relocate. Two adjacent statements, opposite rules, no shared const.

Numbering, `db/tasks.rs:150` under ADR 0090's load-bearing single lock:

```rust
"SELECT COALESCE((SELECT MAX(number) FROM tasks WHERE space_path = ?1), 0) + 1"
```

**Leave it unfiltered.** An archived row keeps its `T12` and keeps pushing future numbers up, which is
correct. Adding `WHERE archived = 0` creates a **brand-new reuse hazard**: archive `#4`, the next card
is `#4`, and every historical "move T4 to doing" re-points. ADR 0090's amendment already flags the
highest-delete reuse as unresolved, and `docs/features/task-board-known-gaps.md` §1 says *"Do not let a
delete command land against the current SQL."* **Archive is safe against that obligation; a delete is
not** — a genuine argument for archive-over-delete. Same answer for the `MAX(sort_order)` bottom-join at
`:155`.

### F8 — The surface the architecture is closest to

Ranked by cost, with the specific pins each trips:

| Shape | Cost | Verdict |
|---|---|---|
| **A. Ordinary user-added Stage** | zero files | Works today; see F2. **Argue against this, don't build it.** |
| **B. Synthetic non-Stage column** | `TasksBoard.tsx`, a new store file, `db/board.rs`, a new IPC command, `get_board`'s wire shape (pinned twice) | `useDragCard.ts:170-177` `targetUnder` **refuses any slug the board has not got**, by design (*"a locally refused drop shows no affordance rather than promising a column that will reject"*). All of C's cost, none of the drag. |
| **C. Real flag + a collapsed "Archived" section under the board** | flag + gate, `db/board.rs`, a command, a **new** store file (ADR 0113), a new component cloned from `spaces/ArchivedSection.tsx` | **The closest fit.** The Session sidebar already proves the exact shape. No structural violation. |
| **D. Board-level "Show archived" toggle** | `TasksBoard.tsx` header (pinned order at `TasksBoard.test.tsx:1198`), a filter | Cheapest honest option *if* archive means "hide, don't file". But it makes `reorderWithinStage`'s *"whole visible slice"* contract a lie — `reorderTasks` refuses an id outside its column. |
| **E. Detail-modal Properties row only** | `TaskDetailProperties.tsx` + wiring | Needs C or D behind it, or archiving is a one-way disappearance. |
| **F. Settings section** | `SettingsPage.tsx` + a new section | Wrong door for an **open** Space (ADR 0106: Settings is app-wide, the board is per-Space). **Right** door for **Detached task**, which `CONTEXT.md:399` says is *"Listed NOWHERE in v1"*. |
| **G. A fifth `AppView`** | a new door with `aria-pressed`, two exits | Most contrary to the grain — ADR 0095, and `CONTEXT.md:345` (*the board is *"the ONLY thing in the app entitled to the word 'board'"*). |

Affordance constraints, all verified:

- **No card action menu exists.** `TaskCard` is a `RowButton` (`:358`) plus exactly two footer buttons
  (`:537-584`). Pins: exactly one `[role="button"]` per card (`TaskCard.test.tsx:434,700,791,1169,1371`),
  `expect(buttons).toHaveLength(2)` (`:506,852,903,1380`), pill census of one (`TaskCardReady.test.tsx:298`).
  The Session-row precedent (`spaces/SessionRow.tsx:121-160`) **swaps** the timestamp for actions rather
  than adding a control — that is a design change, not an addition.
- **The detail modal has a slot.** `data-property="stage"` already exists
  (`tasks/TaskDetailProperties.tsx:75-105`); a `data-property="archive"` row is the natural sibling.
  **Do not** add an `aria-label`led footer button: `TaskDetailDialog.test.tsx:1274-1283` asserts
  `expect(labelled).toEqual(["Discuss", "Research"])` exactly (second census at `:396-402`).
  `docs/features/task-detail-modal.md:183-195` lists four *deliberately absent* things and archive is
  **not** one of them.
- **Collapse state is in-memory by design.** `spaces/ArchivedSection.tsx:112-114` uses
  `userChoice ?? holdsActiveRow`, and its header records that the previous lazy-initialiser form was
  *inert in the shipped app*. `store/settings.ts` is 34 lines with **zero** UI toggles; the only
  free-form bag is `AppSettings.paneLayout`, whose only production consumer is `SidePane`'s width.
  Persisting a board preference would be the first of its kind.

### F9 — Order: ADR 0075's exact trap, one table over

The Archived **Session** section is the hazard ADR 0075 names verbatim: it *"rendered
`archived.filter(…)` in input order and inherited recency for free. It now has to sort by `lastActiveAt`
itself, or it silently presents a manual order under a recency heading **while passing every
pre-existing test**."*

Tasks have **no `lastActiveAt`**. Writers of `tasks.updated_at` are `create_task` (both stamps from one
`now_ms()`), `edit_task` (unconditionally, *"an all-`Keep` patch writes no column and still moves the
clock"*), and `move_task` — and `reorder_tasks` deliberately does **not** touch it (*"a 'last edited'
clock that a reorder moves is a clock that lies"*). So the choice is:

1. stamp `updated_at` on archive and sort by it (coherent, but widens a column whose writers are all
   edits/moves, and un-archiving re-stamps); or
2. mirror `set_session_archived` exactly — touch **only** the flag — and accept that the archived list
   sorts by last-real-edit ("most recently worked on, now put away"); or
3. add `archived_at` — doubles the schema cost (2 gates, 2 `GATED` entries, 2 fixtures) and no precedent
   in the repo does this.

Whichever is chosen, **the list must sort explicitly** and the pin must make input order and recency
order give opposite answers — that is the mirror of the sessions pin
(`docs/features/manual-list-order.md`, §"The one exception"). Note also `CONTEXT.md:396`: "position" is
already a three-way collision and `tasks.sort_order` is sense (1), *place within a column*. If a third
draggable list ships, `useDragReorder`'s **axis rule** applies: pass `axis` explicitly, and the axis you
are not testing must carry a value that answers the opposite way.

### F10 — Prior art: 9 products

| Product | Term | Where it surfaces | Reversible from | Distinct from delete | Cascade on archive |
|---|---|---|---|---|---|
| **Linear** | archived (automatic; not a user verb on issues) | per-**Team** Archives page (`G` `X`) — not a column | the archives page, or `#` | yes — deleted items sit in the archive 30 days | **No** — and archive is *gated on* children |
| **GitHub Projects** | archived (project *item*); closed (project) | project menu → **Archived items** | select → Restore | yes, explicitly ("keeping them available to restore, or permanently delete") | **No** |
| **Trello** | archived (card/list); closed (board — different verb!) | board menu → Archived items | Restore | **delete is gated behind archive** | No downward from a card; archiving a **list** takes its cards |
| **Jira** (Data Center only) | archived | admin screen, `Browse Archive` permission; vanishes from search/JQL/dashboards/boards | direct link or the archive page | delete is DB-only | **YES, bidirectional** — *"archived with all its subtasks"*; *"Q: I want to restore subtasks but not an issue. A: No."* |
| **Notion** | archive (Beta, Business/Enterprise) **and** trash (the old archive) | a filter; `database Settings → View archived pages`; central screen is **Enterprise-only** | the page itself | three stages | **YES for child pages** — *"all sub pages are archived automatically"*; links keep working |
| **Asana** | **no task archive at all** (`completed` bool); project `archived` | a filter on the Projects browser | project menu | yes | **No**, and it is a standing user complaint |
| **Todoist** | archived (projects/sections only) | a toggle on the same list | Unarchive | delete gated behind archive | Implicit yes, stated on restore (*"tasks, comments, reminders, attachments, and assignments"*) |
| **Shortcut** | archived (Stories/Epics), distinct from Done | button at the bottom of the Stories sidebar | yes | *"a half step to deleting"* | **Anti-cascade, warned about** — archive *destroys* relationship info |
| **Plane** | archived | per-project Archives page (`G` `R`) + an "Archived projects" section at the page bottom | Restore (project admins only) | two-tier, work items → Trash 60 days | **YES, with a warning dialog and a provenance rule** |

**The patterns that matter here:**

- **P1 — nobody puts Archive in a board column (0/9).** The four shipped shapes are a sub-page of the
  container (Linear, Plane, GitHub, Shortcut), a filter toggle on the same list (Todoist, Asana, GitHub
  closed projects), an admin screen with its own permission (Jira), or a per-database setting (Notion).
  The two closest things to a visible archive — Plane's section *pinned at the bottom of the Projects
  page* and Trello's board-menu panel — are both **out of the primary view**.
- **P2 — "archive is read-only, not invisible" is the dominant contract.** Linear: *"issues and projects
  must be unarchived in order to make changes to them."* Plane: *"An archived work item is read-only.
  You can open it and read its description, properties, comments, and activity, but you can't edit it,
  comment on it, vote on it, or subscribe to it until you restore it."* Jira: read-only, direct-link
  only. Notion: a banner, still openable, links still resolve. **The app has no read-only concept for a
  card today** — this is a third state, not a boolean.
- **P3 — archive is the front step of delete, not its sibling.** Trello: *"To delete a card, you must
  first archive it."* This is exactly ADR 0016's archive-first guarantee, arrived at independently.
- **P5 — cascade follows the edge type, universally.** Containment (parent→child, issue→subtasks,
  page→sub-pages) cascades. **Reference (issue links, Epic↔Story, related records, linked PRs) never
  does.** Jira is the cleanest proof — it cascades subtasks and explicitly does not cascade Epics→stories.
  Shortcut is the only product that degrades reference edges on archive, and it pre-warns.
- **P6 — cascade-in is a real alternative to cascade-out.** Linear refuses to archive a parent until its
  children are eligible: *"This helps to prevent missing data when looking at a project's graph or other
  calculations."* **This is also the repo's own house pattern** — `delete_stage` refuses and names the
  count (ADR 0099:53, ADR 0107).
- **P7 — two doors is the standard, not a local hack.** The repo's Settings → Detached sessions is
  on-pattern.
- **P8 — archived rows still hold their namespace.** Plane: *"The name must be unique in the workspace,
  including archived projects."*

**Anti-patterns, with receipts:**

- **Linear admitted the exact failure in its own changelog** (2020-02-11): *"The term 'archive' has been
  a bit misleading, as there hasn't been an easy way to browse archived issues or restore them."* They
  shipped archive without a door and had to add one, accepting on-demand loading to keep it cheap.
- **GitHub Projects Beta: archive was indistinguishable from delete** — *"the 'archive' action, not
  practically deletes the task/issue and should in fact be renamed 'Delete'"*, and *"once I archive an
  issue, I cannot un-archive it, and I cannot re-add it (because 'Content already exists in this
  project')"*. GitHub's fix moved the door **into the project's own menu**, not a settings screen.
- **Jira is the cautionary case**: archived issues leave the search index, and JRASERVER-71555 (39 votes,
  unresolved since 2020) reads *"in some cases impossible to search… there is no known workaround."* Their
  own docs concede the cap: *"If your search matches more than 1000 issues, we will only be able to see
  the latest 1000 archived issues."* **Dropping archived rows out of the index is the specific decision
  that makes an archive unreachable.**
- **Notion has no central archive at all on non-Enterprise plans**, compounded by *"By default, Archived
  pages are hidden from Search."*
- **Shortcut pre-warns about metric corruption**: archive *"removes it from your Epic progress (making it
  appear that less has been done)"* — the exact thing Linear's eligibility rule exists to prevent, and a
  live risk for `get_board`'s summed cost and the sessions chip.

### F11 — Should the agent be able to archive?

The agent can destroy **nothing** today: 8 host verbs are 3 reads + 5 writes; there is no `delete_task`,
no `delete_stage`, no `delete_session` on the host surface (`delete_stage` is a Tauri command only).
**There is no policy comment anywhere forbidding agent destruction** — the constraint is structural, plus
two narrower rules:

- ADR 0016's archive-first philosophy, which an archive verb *serves* rather than violates.
- The `MoveAuthor` precedent (`db/tasks.rs:30-58`): *"WHY 'door' AND NOT 'trust'… the distinction is
  which verb a caller reached."* Its placement argument is the template — a gate in `exec/board.rs`
  *"reads the graph on a SECOND lock, breaking the refuse-before-write atomicity"*, so **the discriminator
  rides the `Db` call**.
- `mark_done`'s refusal design (`exec/session.rs:29-40`) is the house bar for a verb whose subject could
  be spoofed: **refuse loudly, name it, write nothing**, because *"a silent success here is precisely the
  defect this verb exists to remove."*

---

## What the ruling buys you (the cascade's bill)

Each of these is a decision the ADR must make, not a bug to fix.

1. **Which "owns"** — F1's A vs D differ for ~30% of cards. The cascade must name one.
2. **The glossary amendment is not cosmetic.** `CONTEXT.md:113-115` says the flag *"changes only via
   explicit archive/unarchive"*. Either that sentence is amended to admit a cascade, or the cascade
   writes a different field. ADR 0086 makes `_Avoid_` lists binding on new code, so shipping an "Archive"
   control while `:399` bans the term is a review-blocking conformance defect.
3. **No batch primitive exists, and none can be atomic** (F3). `Promise.allSettled` + per-failure logging
   is the ceiling unless new `Db` verbs are written for the flag-only subset.
4. **Live Sessions are the hard case.** ADR 0016's own answer for a live row is "flag, then close, and
   the close is best-effort". A cascade over N live rows is N reaps, N grace windows, N swallowed errors.
   ADR 0118's answer for a live row is "prune nothing". Both are defensible; they are not the same, and
   the ADR must pick.
5. **The chain guard is mandatory** or the cascade archives a card the chain then moves and re-launches.
   Adding a reason is a coordinated four-file change: a const + arm in `db/advise.rs`, an arm in
   `exec/session.rs:sentence_for`, and a const + `case` in `src/store/advanceAdvice.ts`. Both sentence
   tables were deliberately made **neutral on unknown reasons**, so a half-landing fails *safely but
   silently* — and the TS side records `"unknown"` and **closes the run**.
6. **`workflow_runs` has no deleter** (`docs/features/task-board-known-gaps.md` §9c) — an archived card
   with an open run keeps counting steps and spend against a chain nobody can see. ADR 0119's rule:
   **close the run, never reconfigure the column.**
7. **A Detached task's cascade is user-invisible.** `archivedInSpace` (`sessions.ts:562-574`) filters on
   `cwd === spacePath`, and `spacePath === null` matches nothing — so archiving a Task whose Space has no
   tab sends its Sessions to Settings → Detached with no visual difference. *"We archived 7 sessions"*
   would be unverifiable from the UI.
8. **`taskNumbers` is a boot snapshot** (`sessions.ts:769-785`), refreshed at boot and after a launch
   only. Nothing in an archive path refreshes it, so badges go stale.
9. **The badge entry enumerates surfaces** (`CONTEXT.md:351-352`) and a dangling link renders **nothing**
   by design. If an archived Task keeps or loses its Sessions' badges, that sentence is now the authority
   and must say so.

---

## Unresolved contradictions

**1. Whether the cascade should happen at all.** *Ruled — yes* (see Owner ruling). The counter-evidence
stands as recorded: zero industry precedent for a reference edge (F10/P5), a direct collision with
`CONTEXT.md:113-115`, no batch primitive, and the bill above.

**2. Filter in SQL, or return-all-and-split client-side?** The two shipped precedents disagree.
`list_sessions` takes `include_archived` with two SQL arms (`db/sessions.rs:239-258`) and the frontend
splits — that is ADR 0016's *view property*. But `get_board` groups cards into columns **in Rust**
(`db/board.rs:139-152`) and drops unmatched cards, so a client-side split means archived cards ride the
wire inside column payloads. The choice also determines whether the chain's money bug is a flicker
(SQL filter — the optimistic paint shows it, the next refresh drops it) or a silent spend (renderer
filter — it is written and moved while hidden).

**3. Is the gate ban's premise considered rottable by the maintainers?** A judgement call, not a fact
readable off the tree. ADRs 0119 and 0120 both re-assert the ban while re-stamping the gate count, so it
is live and recently touched. Expect review argument.

**4. Read-only vs hidden.** Prior art's dominant contract is "archived = readable but frozen" (P2). The
repo's own shipped archive is "hidden but fully editable" (an archived Session *"opens and resumes
exactly like a stored one"*). These are opposite answers and the Task must pick one.

---

## Gaps / what remains unknown

- **No test was executed.** Every "this test reddens" is a reading of the assertion. `cargo test`,
  `cargo clippy`, `pnpm test`, `check-file-size.sh` and `check-commands.sh` were not run. The code-line
  counts were taken with the guard's own predicate and validated against three ledgered files
  (`naming.rs` 2007=2007, `db/tests/sessions.rs` 1152=1152, `store/tasks.ts` 649 ≤ 710).
- **Whether `archived` belongs on the host-tool DTOs** (`BoardRow` `db/rows.rs:844-860`, `TaskDetail`
  `:870-886`) is undetermined. If the model must not see archived cards, the answer may be a
  `WHERE archived = 0` in `list_tasks` and **no DTO change at all**, which would leave `shape.rs` and
  `toolDetailsRegistry.test.ts` untouched. Nothing in the repo decides this.
- **How many TS tests construct `TaskRow` fixtures** and would need the field once `types.ts:562` gains
  a **required** `archived` — unmeasured. Grep `stageSlug:` across `src/**/*.test.ts*` to size it.
- **Whether an archived Task's Ready mark (`sessions.ready`) survives** is addressed by no entry anywhere.
- **`archiveTask` on Linear is unverified.** `issueArchive` / `projectArchive` / `cycleArchive` /
  `workflowStateArchive` and `includeArchived` (default `false`) are confirmed; a Task-level mutation was
  not found in their docs.
- **Asana's and Trello's own help centres were unreachable** (OneTrust cookie wall / unguessable article
  numbering). Their load-bearing claims come from the API and are `[P]`; the click-paths are third-party.
  **Unresolved: whether archiving a Trello list formally cascades to its cards** — inferred yes from the
  existence of the separate bulk action; no doc states it.
- **Notion's Archive is Beta and Business/Enterprise-gated**, so its cascade rule is current-but-pre-GA
  and plan-limited. Directional only.
- **No vendor publishes an information-architecture rationale** for hidden-archive-vs-visible-column. All
  found rationale is performance/search-quality framed. If an authority for "don't add an Archived column"
  is needed, there is none — only the uniformity of practice (0/9) plus Shortcut's and Linear's warnings.
- **Nothing found on the specific shape "archive a parent, keep the referenced children live."** Every
  product either has no link edge worth cascading, cascades containment only, gates on children, or warns
  that links break. **No product documents a policy for a reference edge pointing into an archived
  parent** — which is precisely the local situation.
- **`docs/roadmap/` holds only two follow-up files**, neither mentioning `archiv`. The coast is clear, and
  there is no plan document to inherit decisions from — **the ADR is the only place this can be settled**
  (and `docs/roadmap/` is deleted on ship and unrecoverable).

## Next free ADR number: `0123`

Verified three ways: the **directory** (114 `.md` files, 113 distinct numbers, highest `0122`, `0086` the
only duplicate); the **all-refs add-log** (`git log --all --diff-filter=A --name-only` → `0123`–`0129`
have zero matches; note `0073` is on disk but absent from the add-log because it entered via a rename, so
a history-only check would wrongly free it); and **untracked files** (`git status --porcelain docs/decisions`
→ clean). Take `0123`, not a gap-filler (`0058`/`0059` are technically free but predate current corpus
conventions — `AGENTS.md` warns that `max+1` avoids collisions and a gap-filler will not). After creating
the file, re-run `ls docs/decisions/ | grep -oE '^[0-9]{4}' | sort | uniq -d` and require that **`0123` is
not in its output**; `0086` will and must still appear.

## Sources

**Code** — all paths relative to the repo root. Schema & migration: `src-tauri/src/storage/db/mod.rs:541-581`
(`gate`), `:748` (`execute_batch`), `:792-815` (`trusted`, `archived`), `:1420-1479` (`stages`/`tasks`/
`task_sessions` DDL), `:1585-1600` (the no-FK argument). Pins: `db/tests/open.rs:171-247`, `:904-956`,
`:1028-1191`, `:1197-1258`; `db/tests/support.rs:134-504`, `:624-648`, `:1023-1033`; `db/tests/rows.rs:272-322`,
`:483-600`. Rows: `db/rows.rs:372-424` (`TaskRow`/`TASK_COLUMNS`/`task_row_from`), `:844-913` (the DTOs).
Reads: `db/board.rs:43-236`, `:246-256`, `:305-345`, `:350-389`, `:454-470`; `db/tasks.rs:113-197`,
`:286-299`, `:356-474`; `db/session_card.rs:130-165`; `db/stages.rs:408-483`; `db/sessions.rs:239-258`,
`:327-334`, `:485-494`; `db/retention.rs:179-183`, `:315-352`. Verbs: `agent/host_tools/specs.rs:29-165`,
`exec/mod.rs:122-135`, `exec/board.rs`, `exec/session.rs:29-170`, `tests/surface.rs:20-164`,
`tests/shape.rs:108-322`, `tests/verbs.rs:321-1136`; `commands/tasks.rs:646-799`, `:1709-1784`,
`commands/history.rs:178-322`; `commands/settings.rs:907-921`. Chain: `db/advise.rs:62-77`, `:210-238`,
`:434`, `:655-697`; `src/store/workflowChain.ts:33-42`, `:348-427`; `src/store/advanceAdvice.ts`.
Frontend: `src/store/taskMove.ts:60-196`; `src/store/tasks.ts:131`, `:708-825`, `:906-917`, `:980-1257`;
`src/store/sessions.ts:562-621`, `:1981-2099`, `:2834-2940`; `src/store/taskLaunch.ts:475-1041`;
`src/components/TasksBoard.tsx:148-648`; `src/components/tasks/TaskColumn.tsx`; `TaskCard.tsx:358-584`;
`tasks/TaskDetailProperties.tsx:75-333`; `workflows/NodeSettingsBody.tsx:364-598`;
`workflows/AddStageField.tsx:54-70`; `src/hooks/useDragCard.ts:100-177`;
`src/components/spaces/ArchivedSection.tsx:96-137`; `spaces/SessionRow.tsx:115-160`;
`settings/SessionsSection.tsx:122-213`; `src/lib/workflowGraph.ts:83-92`;
`src/lib/appView.ts:39`; `src/App.tsx:615-642`.

**Docs** — `CONTEXT.md:19-21`, `:113-131`, `:321-323`, `:342-353`, `:358-380`, `:396`, `:398-400`;
ADRs `0016` (+ both amendments), `0043:96`, `0066`, `0075:14-24`, `:40-46`, `:67`, `:96`, `0076`, `0086`,
`0088`, `0090:12`, `:55`, `:63-98`, `0093`, `0094:55`, `:61`, `0095:9`, `:13`, `0097`, `0098`, `0099:53`,
`:58`, `0100:55`, `0102` (+ amendment 2026-11-25), `0106:58-66`, `0107`, `0112:22`, `0113:18`, `0115`,
`0117`, `0118`, `0119`, `0120`, `0121:10-12`, `0122:14-24`;
`docs/features/task-board-known-gaps.md` §1 `:44-66`, §8 `:665`, §9c `:855-901`;
`docs/features/manual-list-order.md`; `docs/features/task-detail-modal.md:183-195`;
`docs/features/permissions-model.md` §f.2; `docs/features/subagent-sessions.md`;
`docs/research/database-size-unbounded-transcript-growth.md:146-156`, `:417-421`, `:537`, `:598-636`,
`:672`; `docs/research/mark-done-as-the-node-completion-signal.md:358-370`; `scripts/check-file-size.sh`;
`scripts/check-commands.sh`; `scripts/file-size-baseline.txt`.

**Web** — Linear `linear.app/docs/delete-archive-issues` + changelog 2020-02-11 + Team Workflow settings;
GitHub `docs.github.com` projects/archiving-items-from-your-project, sub-issues, archived-repositories;
Trello `help.trello.com/article/795`; Atlassian Data Center issue-archiving docs + KB +
`confluence.atlassian.com/enterprise/archive-old-issues` + JRASERVER-71555 / -70919; Notion
`notion.com/help/archive-pages` + API changelog (`archived`→`in_trash`); Asana API reference (help centre
cookie-walled); Todoist help; Shortcut `shortcut.com/blog/archiving-in-clubhouse-explained-267eb556f57a`;
Plane `docs.plane.so/core-concepts/projects/overview`.
