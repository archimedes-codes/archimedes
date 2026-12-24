---
status: accepted
date: 2026-12-18
superseded-by:
---

# A delete travels under the DELETED ROW'S OWN `record_id` — and the grammar for all six kinds was settled by EXECUTING `ids::record_id`'s join, because a tombstone built from `(kind, session_id)` deletes one kind of six and writes a phantom row for the other five

## Current amendment — synced kinds and production delete sites

The historical text above describes the grammar when the ADR was written. The current tree is
more precise and is recorded here without changing the ADR's name or number:

- The production corpus has **five synced kinds**: `stage`, `task`, `task_artifact`,
  `workflow_action`, and `workflow_edge`. `session`, `message`, and `native_message` remain
  deserializable for historical Lever blobs but are skipped on pull and legacy dirty rows are
  drained without being pushed.
- `lever_dirty` now has a `deleted INTEGER NOT NULL DEFAULT 0` column. The migration lives in
  `storage/db/lever_dirty.rs::init_schema`, probes `pragma_table_info`, and adds the column with
  `ALTER TABLE` only when it is absent. A fresh schema creates it directly.
- Production tombstone call sites exist for Stage deletion (`delete_stage`) and Workflows v2
  deletion/replacement (`delete_workflow_edge`, `delete_workflow_action`, and
  `replace_workflow_graph`, including cascade edges). The dirty-push arm rebuilds a tombstone
  from the deleted row's own record id.
- Task and TaskArtifact deletion does **not** currently have a production local-delete call site
  that enqueues a tombstone. Coding-session kinds remain non-propagating by design: their local
  rows are not synced, and historical tombstones are skipped rather than applied.
- The dirty-push arm validates that a queued tombstone's kind, key shape, canonical id, and
  256-byte bound agree before sealing. An invalid tombstone marker stays dirty and is counted
  as `failed`; valid tombstones behind it are still sent and cleared normally. This prevents a
  wrong/unaddressable tombstone from being sent without silently clearing a valid deletion row.
  The one-page dirty loop continues to the pull even when a retained marker is at the head.
- The existing unlock flow calls `GET /v1/sync/vault/key`, which must provide an
  authenticated, owner-scoped wrapped key. There is no WK lock path by design/process-memory
  ADR 0149; this flow must not be redesigned here.

## Status

Accepted. **It amends ADR 0147 in two places and reverses one of its Consequences clauses.**

ADR 0147 §4 said a Board delete pushes NOTHING, and its Consequences carried the same clause:
`schema::tombstone` took `(kind, session_id)`, so a delete of a `task` / `task_artifact` / `stage`
row "is local-only and pushes nothing". That clause is **resolved, not accepted**, by this file: a
delete that pushes nothing is not a resolution, because lever learns a row is gone only by
**receiving a record that says so** — ADR 0007 Decision 7's own reason for having no delete verb.
ADR 0147 §4 now carries the measured per-kind table below, and its §2 carries the `message`
NULL-key tiebreak that `walk.rs` ships and that table omits.

**The correction is free for the same reason ADR 0147's was:** nothing has been pushed. `push_tombstone`
has had **zero callers** since it was written, so no tombstone under a phantom id exists on any
server. That is a fact about *when* and not about the shape — after a first push the phantom rows
would be permanent, because lever has no delete verb and no GC (ADR 0147 §1).

## The measurement, and why it is a measurement

Two grounding passes disagreed about what `&["", session_id]` builds for each kind, so the grammar
was settled by **compiling and running `ids::record_id`'s join** rather than by reading it. The
table below is the run's output. Every `␁` is U+0001, the delimiter ADR 0147 §2 fixes, and a doubled
`␁␁` is the EMPTY SUBJECT that §2's `session`, `task_artifact` and `stage` rows name.

| kind | live id | tombstone id (`&["", session_id]`) | equal? |
|---|---|---|---|
| `session` | `session␁␁<id>` | `session␁␁<id>` | **YES** |
| `message` | `message␁<session>␁<kind>␁<key>` | `message␁␁<session>` | no |
| `native_message` | `native_message␁<session>␁<seq>` | `native_message␁␁<session>` | no |
| `task` | `task␁<space_path>␁<id>` | `task␁␁<session>` | no |
| `task_artifact` | `task_artifact␁␁<task_id>␁<key>` | `task_artifact␁␁<session>` | no |
| `stage` | `stage␁␁<space_path>␁<slug>` | `stage␁␁<session>` | no |

**One kind of six deletes anything; five write a phantom row that reports success.** A phantom row is
the whole defect and it is worth naming precisely, because it is quiet: a delete is a RECORD (ADR 0007
Decision 7), so the server stores the blob under a `record_id` no row ever had, answers 200, and the
row the delete was meant to remove stays on both devices forever. Nothing errors. Nothing is
logged. The user's delete appears to work.

## The decision

**A tombstone's `record_id` is the DELETED ROW'S OWN id, and the parts list is the row's own.**

```rust
pub async fn push_tombstone_for_parts(&self, kind: RecordKind, parts: &[&str]) -> Result<(), SyncError>
```

`parts` is `[subject] ++ components` — the same list `ids::record_id` joins for the live id — and
`SyncEngine::push_tombstone(kind, session_id)` survives as a thin caller that passes
`&["", session_id]`, which is ADR 0147 §2's `session` row. The two calls are not the same question:
"the session is gone" has one id and no row to read parts from, while "this row is gone" has to name
the row.

### ⚠ The equality holds because the CALL SITE passes the row's own parts, and this method normalises NOTHING

That is the load-bearing sentence of this ADR, and it is stated here rather than left in a doc
comment because the failure it guards against is invisible. `push_tombstone_for_parts` builds the id
with the same join the live id used, over the list it was handed. It does not pad a short list, it
does not reject one, and it does not reconstruct the subject from the kind — because `ids::record_id`
refuses only an EMPTY parts list, and every one of these shorter lists is a legal id for a row that
does not exist:

| a caller writes | what it builds | what it should have built |
|---|---|---|
| `message`, `[session, kind, key]` | `message␁<session>␁<kind>␁<key>` ✓ | the same — the keyed spelling |
| `message`, `[session, kind]` | `message␁<session>␁<kind>` — **a phantom** | `message␁<session>␁<kind>␁<key>` |
| `message` NULL-key, `[session, kind, ""]` | `message␁<session>␁<kind>␁` — **a phantom** | `message␁<session>␁<kind>␁␁<row_id>` |
| `session`, `[id]` | `session␁<id>` — **a phantom** | `session␁␁<id>` |

The last row is not hypothetical: it is the mistake the first version of this file's own test
fixture made, and the test reddened on it. A `session` row's subject is EMPTY and its id travels as
the sole component, so the list is `["", id]` and NOT `[id]`.

### ⚠ `message` has TWO live spellings, and the second is the majority

ADR 0147 §2's table gives `message` three columns — `session_id`, `kind`, `message_key` — and that
is the keyed spelling only. `messages.message_key` is **NULLABLE**, and both production writers that
store a user prompt pass `None`: `agent/acp/manager.rs:442` and `agent/session/external/mod.rs:415`.
`walk.rs` therefore appends the row's own `id` as a tiebreak when the column is NULL, which makes
such a row **FOUR** components with the third EMPTY:

```
keyed    → parts = [session_id, kind, message_key]        → message ␁ <session> ␁ <kind> ␁ <key>
NULL key → parts = [session_id, kind, "", row_id]         → message ␁ <session> ␁ <kind> ␁ ␁ <id>
```

`record_id` refuses no empty component — it refuses `parts.is_empty()` and nothing else
(`ids.rs`), so the four-part spelling is legal and it is what a real corpus is mostly made of. A
test that builds only the keyed spelling passes and hides the NULL-key half of the corpus entirely.
ADR 0147 §2 now records the tiebreak; this file records that its absence from the authority table
was a live doc/code divergence in an AAD-bound path.

### `schema::tombstone` widens with it, and derives `session_id` from the parts

```rust
pub fn tombstone(kind: RecordKind, parts: &[&str]) -> PayloadEnvelope
```

A Board kind has no session id in ANY column — `tasks` and `stages` are keyed on
`space_path` / `(space_path, slug)`, `task_artifacts` on `(task_id, key)`, and none holds a session
id — so its envelope's `session_id` field is the **EMPTY STRING**, which is the rule
`CorpusRow::session_id()` already states for those three kinds and the rule
`PayloadEnvelope::session_id` documents. The field is derived from the SAME parts list the record id
is built from, so the two cannot disagree about what the row is:

| kind | parts | envelope `session_id` |
|---|---|---|
| `session` | `["", id]` | the sole component, `id` |
| `message` / `native_message` | `[session_id, …]` | the subject |
| `task` / `task_artifact` / `stage` | `["", …]` or `[space_path, …]` | `""` |

Never the user id. That value is already the AAD's first half, and ADR 0147 §3's amendment is the
record of what happened when a second copy rode in a field named `session_id`.

## What was REJECTED

- **Narrowing the signature to three kinds.** The plan's earlier draft offered it, and it is wrong
  twice over: it leaves ADR 0147 §4's "a Board delete pushes nothing" *unimplemented rather than
  resolved*, and it makes the acceptance criterion — "a tombstone id equals its live row's id for
  every kind the signature accepts" — unsatisfiable, because only `session` satisfies that equality
  today. Building from real components makes it hold for all six.
- **Normalising inside `push_tombstone_for_parts`.** It cannot: the function is handed a list of
  strings and no row, so it cannot know whether a `message` list is keyed, NULL-keyed, or missing a
  component. A normaliser here would be a guess, and a guess on an AAD-bound id is the failure
  ADR 0147 §3 forbids a reader from having to make.
- **Re-opening the storage reclaim strategy.** Out of scope, measured (10.619×) and runbooked
  elsewhere. A tombstone that lands on the right id does not change how much lever stores.

## What each test proves

| Test | It proves |
| --- | --- |
| `a_tombstone_id_equals_the_deleted_row_id_for_every_kind_and_both_message_spellings` (`lever/sync/tests/tombstone.rs`) | For all six kinds, and for BOTH `message` spellings, the tombstone id EQUALS the live row's id — and every id that reaches the wire is one of those ids, each blob opening under its OWN AAD. The parts lists are read off `CorpusWalk`, the iterator `seed` drives, so the "live" column is the wire id and not a transcription of §2's table. |
| `a_board_tombstone_envelope_carries_the_empty_session_id_and_the_row_kind` (same file) | EVERY Board kind pushes a record ALONE, its envelope naming its OWN kind, carrying `session_id: ""`, and `row: {"deleted": true}` — read off the OPENED blob, so a field set in one place and dropped on serialisation reddens too. This is the row that reverses ADR 0147 §4's old consequence. |
| `a_hand_written_message_parts_list_is_a_different_record_and_the_equality_does_not_hold` (same file) | The two `message` spellings are different records, and a hand-written short list is a THIRD one that builds cleanly and matches neither — the pin on "normalises NOTHING", stated in the same file that says the equality holds. |
| `a_tombstone_envelope_derives_its_session_id_from_the_parts_for_every_kind` (`lever/schema.rs`) | The derivation table above, per kind, including the NULL-keyed `message` whose third component is EMPTY and whose subject is still the session id — and an empty parts list builds an envelope rather than panicking. |

**Mutation-checked in both directions**, which is the difference between a test and a tautology:
reverting `push_tombstone_for_parts` to the phantom `&["", parts[0]]` reddens the first test, and
making the Board arm of `tombstone_session_id` return the subject instead of `""` reddens the last
two.

⚠ **The fixture asserts per-kind ROW COUNTS and not a total, and that is a measurement too.**
`create_task` seeds the default stage set, so `stages` answers with several rows and the fixture
walks them all; a total-count assertion had to encode the default set's size and reddened twice on
figures nobody chose (first a guessed slug, `archive`, then `approved`, then a total of 8 against a
measured 12). What the fixture claims is therefore: one row per kind for five of the six kinds, two
`message` rows because its spellings ARE the fixture, and at least one `stage`. Which stage the
walk yields first is an implementation detail of `create_task` and no test here claims it.

## Consequences

- **ADR 0147 §4's "a Board delete pushes nothing" is REVOKED — AS A FORMAT AND A PULL RULE, not as
  shipped behaviour.** The wire format and the pull side now support a Board delete pushing a record
  under the row's own id, for all six kinds: `push_tombstone_for_parts` seals one, and a tombstone
  that ARRIVES deletes the local row (ADR 0147 §4's old consequence is gone in that direction).
  ⚠ **BUT NO LOCAL-DELETE CALL SITE INVOKES IT YET.** `push_tombstone_for_parts`'s only callers
  today are `push_tombstone`'s thin session delegation and this branch's tests: `delete_stage`
  deletes the stage and marks only the relocated TASKS, and the engine documents why the dirty
  queue cannot carry a deletion — `lever_dirty` has no column that says "this row is GONE", and
  giving it one (or a side table) is a DDL decision on a database an installed user already has,
  plus a product call about WHICH deletes propagate. Wiring the delete sites is deliberately not
  in this branch, so a Board delete on this build still pushes nothing and the far side keeps its
  row. The interim is honest rather than aspirational: the panel says deletes do not propagate.
  `storage/db/tests/lever_apply.rs` carries a comment citing the old clause for a delete cascade
  that marks nothing; the clause it cites no longer holds, and the row's own assertion (that the
  DELETE adds no marker) is unaffected — the cascade's marking is a local-write rule, not a
  tombstone rule.
- **`push_tombstone` is kept, and it is the session door.** It builds `&["", session_id]`, which is
  correct for `session` and a phantom for everything else, so its doc says so at the call rather
  than leaving a reader to infer it from a signature.
- **`CorpusRow::subject()` and `CorpusRow::components()` are `pub`.** A delete call site that holds a
  row has to be able to pass that row's OWN parts, and a hand-written list is a phantom row. Both
  answer borrows or copies of the row's own data, so neither can mutate it.
- **The grammar is now six rows and every one of them is exercised.** A kind added later needs a row
  here and a case in the table above, because "it round-trips" is not the claim — "the delete lands
  on the row" is.