---
status: accepted
date: 2026-12-16
superseded-by:
---

# The lever client fixes TWO conventions it inherits from a server that fixes neither — the `record_id` delimiter and the payload's `v` byte — and both are irreversible, because lever has no delete verb and no GC

## Current amendment — the synced corpus and tombstone rollout

The authority table below historically described six `RecordKind` variants. The current sync
corpus and deletion rollout are:

- **Seven kinds are synced:** `stage`, `task`, `task_artifact`, `workflow_action`,
  `workflow_edge`, `space_config`, and `remote_task_session`. The other three variants
  (`session`, `message`, `native_message`) are legacy spellings retained for historical blob
  compatibility and are skipped by the sync apply path.
- **`lever_dirty.deleted` is a real migrated column.** `storage/db/lever_dirty.rs::init_schema`
  adds `deleted INTEGER NOT NULL DEFAULT 0` to existing databases when absent; fresh databases
  create it in `SCHEMA`.
- **Production tombstone sites now exist** for Stage and Workflows v2 deletes, including
  Workflows v2 cascade deletions. Task and TaskArtifact local deletes do not currently enqueue
  tombstones, and coding-session kinds do not propagate deletes.
- **Dirty tombstones are validated before sealing.** The engine checks the stored kind, key
  shape, canonical record id, and `RECORD_ID_MAX_BYTES`; invalid tombstone markers remain dirty
  and are counted as `failed`, while valid rows behind them still push. This avoids both a wrong
  wire record and silently clearing a valid deletion marker.
- **Vault-key delivery uses the existing unlock route.** This tree’s unlock flow calls
  `GET /v1/sync/vault/key`, which must provide an authenticated, owner-scoped wrapped key.
  There is no WK lock path by design/process-memory ADR 0149.

## Status

Accepted. Written BEFORE the first record is pushed, which is not ceremony: the two conventions this
file settles are the two that cannot be changed later without leaving rows nothing can read.

**Amended once, in §2:** `task_artifact`'s subject was `space_path`, a column `task_artifacts` does
not have; it is now *(empty)*, with both composite-PK columns in `components`. The correction is
still free for the same reason the file was written when it was — nothing has been pushed — and
§2's amendment note records what it would cost after a first push.

**Amended a second time, in §3:** `PayloadEnvelope.session_id` was being filled with the install's
lever USER id (`owner_hint`, the AAD's user half) instead of the row's own session id, so the field
carried a user id under a session's name — and `schema::tombstone` fills the same field with a real
session id through the same struct. It is now the row's session id where the row's table has one and
the EMPTY STRING where it does not, never the user id. The payload is not AAD-bound, so unlike §2's
amendment this one strands no blob; it is free now and expensive later for the same reason —
nothing has been pushed, and a reader that learns the field means one thing cannot be told which of
the two it was written as.

**Amended a third time, by ADR 0150, in §2, §4 and the Consequences.** §2's `message` row omitted a
FOURTH component: `messages.message_key` is NULLABLE, both production writers that store a user
prompt pass `None`, and `walk.rs` appends the row's own `id` when it is NULL — so a NULL-keyed
message id has four parts with an EMPTY third and the authority table named two. §4 and the
Consequences said a Board delete pushes NOTHING; that clause is REVOKED, because a delete that pushes
nothing does not delete and lever learns a row is gone only by receiving a record that says so. The
measured per-kind table is in ADR 0150 and reproduced in §4. Both corrections are free for the reason
this file was written when it was — nothing has been pushed, and `push_tombstone` has had zero
callers — and expensive after a first push for the same reason ADR 0149 names.

## Scope

This ADR covers the lever client's record **identity** (what string goes in lever's `record_id`
column) and record **payload** (what goes inside the sealed blob). It covers neither the crypto (the
vault key, the AAD layout and the seal are lever's `internal/sync` and out of scope here) nor the
sync loop.

The code that encodes the two decisions is
`src-tauri/src/lever/ids.rs` (identity) and `src-tauri/src/lever/schema.rs` (payload), reachable only
through the one line this feature added to the crate root: `pub mod lever;` in `src-tauri/src/lib.rs`.

## Why these two, and not the others

Two decisions in this integration are irreversible, so both had to be settled before the first
record was pushed. Everything else about the client — page size, retry policy, where the vault key
lives — can be changed later at the cost of a release.

1. **The `record_id` encoding.** lever binds the record id into the *authenticated* AAD, so the
   string is not a label the server stores and ignores: it is part of the ciphertext's authentication.
2. **The payload schema.** lever has no `kind` column by decision and specifies no discriminator, no
   version field and no field list, so the client invents the whole envelope. Nothing server-side
   constrains it, which also means nothing server-side *rescues* it: a format change with no version
   byte orphans the corpus by convention instead of by version.

The irreversibility is the same in both cases and comes from the same place, so it is stated once:

> **This is irreversible.** The `record_id` is bound into the AAD, the AAD is authenticated, and
> **lever has no delete verb and no GC**. A row whose id convention changes later is not "stale": it
> is a row that still occupies its `(user_id, record_id)` slot, still counts against the pull's byte
> bound, and can no longer be decrypted by the client that wrote it — and it can never be removed
> through the API, because there is no verb to remove it with. The same is true of a payload whose
> `v` byte moves: old rows stay in the corpus, keep being delivered to every device, and are
> undecryptable-as-data the moment the reader stops recognising them. So the two conventions below
> are fixed for the life of the corpus, not for the life of the client.

## 1. The `record_id` is authenticated data, proven before any hash is cited

The claim this section rests on is a behaviour, not a description, and it is pinned by a lever test
whose source is quoted verbatim. `internal/sync/wire_vector_test.go` flips one bit of the AAD and
demands the open be refused:

```go
	wrongAAD := append([]byte{}, buildRecordAAD(wireVectorUserID, wireVectorRecordID)...)
	wrongAAD[len(wrongAAD)-1] ^= 0x01
	if _, err := Open(key, wireVectorNonce, wrongAAD, blob); !errors.Is(err, ErrUnopenable) {
		t.Errorf("Open() under a one-byte-changed AAD returned %v, want ErrUnopenable: the AAD is "+
			"authenticated, so this is the failure a framing disagreement produces on both sides", err)
	}
```

One byte of the AAD, flipped, and the stored blob is **permanently undecryptable** by that client.
The test's own comment names the consequence for exactly our situation: *"the failure a framing
disagreement produces on both sides"*. A change to the record-id convention is a framing
disagreement, arriving on every device at once.

The AAD's layout is what makes the `record_id` — and only the `record_id` — the client's problem.
`buildRecordAAD` at `internal/sync/vault.go:511-519` appends:

```go
	aad = append(aad, formatVersion)
	aad = binary.BigEndian.AppendUint32(aad, uint32(len(userID)))
	aad = append(aad, userID...)
	aad = binary.BigEndian.AppendUint32(aad, uint32(len(recordID)))
	return append(aad, recordID...)
```

`formatVersion(1) ‖ uint32-be(len(userID)) ‖ userID ‖ uint32-be(len(recordID)) ‖ recordID`. The
two length prefixes are mandatory on lever's side, and the reason it gives is the same reason a
delimiter is needed on ours: *"without the prefixes ("ab", "c") and ("a", "bc") concatenate to the
same bytes and two different records authenticate under one AAD."* lever solves that ambiguity for
its own two strings with length prefixes; it defines **no** delimiter, escaping or character set
*inside* `recordID`, because that string is the client's natural key and lever refuses to choose one.
That choice is therefore ours to make, and this ADR makes it.

The hash citation for the same property (AES-GCM's authentication tag covering the AAD) is
deliberately SECOND and deliberately not load-bearing: a hash function's guarantee is a fact about
cryptography, whereas the quoted test is a fact about *this* server's behaviour under *this*
framing disagreement, and only the second one can tell us what happens to our rows.

### What lever actually enforces about the string

`docs/api-v1.md:489-492` says the id is *"the client's own natural key"* and *"must be 1 to 256
characters (`maxSyncRecordIDLen`); empty and over-length are both 400"*.

⚠ **The word "characters" is wrong, and the discrepancy is recorded rather than harmonised.** The
bound is on BYTES: `internal/server/handlers_sync.go:131` declares `maxSyncRecordIDLen = 256` and
`:532` tests it with `len(item.RecordID)`, which in Go is the length of a `string` — its byte
length. Its own comment (`:126-130`) compounds the error by saying *"in characters"*. A client that
counted `chars()` would accept a 256-character id carrying multi-byte UTF-8 and get a 400 for it.
`ids.rs` therefore enforces `s.len()` on the assembled UTF-8 string, i.e. its UTF-8 byte length,
and the inline tests build a multi-byte fixture so the distinction is exercised rather than
asserted.

Per-user uniqueness is also lever's, not ours: `record_id` is the second half of the
`(user_id, record_id)` primary key, so *"re-pushing an id REPLACES that record"*. That is what makes
the convention irreversible in a second way — an id that collides silently overwrites, and there is
no verb to undo it.

## 2. The convention: `<kind> SOH <subject> SOH <component>[ SOH <component2>]`

```
<kind> U+0001 <subject> U+0001 <component>[ U+0001 <component2>]
```

`U+0001` (SOH, start of heading) is the delimiter. `parts[0]` is the **subject** and
`parts[1..]` are the key **components**, so the form is variadic: three parts minimum, four when a
table's own unique key has three columns.

`record_id(kind, parts)` lives in `src-tauri/src/lever/ids.rs`, with
`split_record_id(id) -> Result<RecordIdParts, RecordIdError>` as its inverse and
`RecordIdParts { kind, subject, components }` as its answer.

### The subject is per-kind, and the table is the contract

There is no `session_id` in half the schema, so the convention takes a **subject** and not a session
id. The subject is the row's **scoping key**: the thing that makes the components unique for a user.
Its meaning is per-kind, and because it is AAD-bound and irreversible it is tabulated here rather
than left to be inferred from a caller:

| kind | table | `subject` | `component`(s) | why |
|---|---|---|---|---|
| `session` | `sessions` | *(empty)* | `id` | the id IS the subject; an empty first part keeps the arity at three-or-four |
| `message` | `messages` | `session_id` | `kind`, `message_key` | the table's own `UNIQUE(session_id, kind, message_key)` |
| `native_message` | `native_messages` | `session_id` | `seq` | `UNIQUE(session_id, seq)` |
| `task` | `tasks` | `space_path` | `id` (`tsk_<uuid>`) | the table has **no** `session_id`; `space_path` is what scopes a card, and `id` alone is not reconstructible by a second device without it |
| `task_artifact` | `task_artifacts` | *(empty)* | `task_id`, `key` | **composite PK `(task_id, key)`**, and the table has **no separate scoping column** — `task_artifacts` is `(task_id, key, markdown, created_at, updated_at)`, so there is NO `space_path` for a subject to carry. Both key columns go in `component` and the `subject` is empty, which is the SAME reading `stage`'s row already takes |
| `stage` | `stages` | *(empty)* | `space_path`, `slug` | **composite PK `(space_path, slug)`** — put both in `component` and leave `subject` empty |
| `remote_task_session` | `remote_task_sessions` | *(empty)* | `task_id`, `device_id`, `session_id` | **composite PK `(task_id, device_id, session_id)`**. The link has no local `sessions` or `spaces` FK; its parent Task supplies the portable Space identity through `space_sync_key` in the payload. |

The tables are read from `src-tauri/src/storage/db/mod.rs`'s `SCHEMA` batch (`sessions` :933,
`messages` :976, `native_messages` :986, `stages` :1010, `tasks` :1032, `task_artifacts` :1080),
not from a plan.

⚠ **THIS TABLE IS AUTHORITY, AND THE TRANSCRIPTION IN THE TEST IS DERIVATIVE OF IT.** The
`task_artifact` amendment below exists because a row here was wrong about the schema, not because a
test was wrong about this table, and the two are not peers: when a hand-transcribed fixture and this
table disagree about a row, the fixture is the defect. `every_column_the_adrs_table_names_is_a_real_column`
in `src-tauri/src/lever/sync/seal.rs` says so at its own `ADR_TABLE` — including on the `session`
row, whose transcription once read `id` as the SUBJECT with no components while this table has
subject *(empty)* and `id` as a `component`. Both spellings assemble the SAME wire id
(`session ␁ ␁ <id>` — the code builds this table's), so no record id ever changed and the
disagreement was documentation only; it is still corrected rather than argued, because a fixture
that is wrong about the table it claims to transcribe is a fixture whose other five rows can no
longer be trusted either.

The `session` row's `id` is also what §3's payload reads for the `session_id` field: a `session`
row's own id IS its session id, whether or not §2's table happens to put it in the subject slot.

#### ⚠ Amendment — the `message` row's FOURTH component, which `walk.rs` ships and this table omits

**What was missing.** This table gives `message` two components — `kind`, `message_key` — and that is
the KEYED spelling only. `messages.message_key` is **NULLABLE**, and both production writers that
store a user prompt pass `None`: `agent/acp/manager.rs:442` and `agent/session/external/mod.rs:415`.
So the majority of a real corpus's `message` rows have no key at all, and for those the row's id has
a FOURTH component this table does not name.

**What the code does.** `walk.rs` appends the row's own `id` when the column is NULL:

```
keyed    → parts = [session_id, kind, message_key]   →  message ␁ <session> ␁ <kind> ␁ <key>
NULL key → parts = [session_id, kind, "", row_id]    →  message ␁ <session> ␁ <kind> ␁ ␁ <id>
```

The third component is the EMPTY STRING, not an absent one: `text_of` maps a missing or non-text cell
to `""`, and `ids::record_id` refuses no empty component — it refuses `parts.is_empty()` and nothing
else (`ids.rs`). So the NULL-keyed id has FOUR parts and the keyed one has THREE, and both are legal.

**Why the row's own `id` is the right tiebreak, and why it is appended only where the key is
absent.** `id` is already this table's primary key, so a message is identified by
`(session, kind, message_key)` WHEN a key exists and by its row id when it does not. Appending it
unconditionally would change every keyed message's id too, and keyed ids are the majority — so it is
appended ONLY where the key is absent, which is the case that was broken.

**Why this is recorded rather than left in the code.** It is a live doc/code divergence in an
AAD-bound path: the record id is bound into the AAD (`§1`), lever has no delete verb and no GC, and
this table is the row a caller reads to know what a `message` id looks like. A caller that trusted
the table alone would build a three-component id for a NULL-keyed row — a record no row has — and
would not find out until the delete missed. ADR 0150 §3 records the same tiebreak from the delete
side, where it decides which row a tombstone lands on.

**The row is preserved as it was, not quietly rewritten.** It read, verbatim:

```
| `message` | `messages` | `session_id` | `kind`, `message_key` | the table's own `UNIQUE(session_id, kind, message_key)` |
```

#### The rule the six rows reduce to, and the one row that had to be fixed to make it one rule

Read the six rows as a procedure and they are not six cases. A kind's subject is the table's
**scoping** key and its components are the rest of the table's unique key — and the special case is
narrow enough to be one sentence:

> A table whose unique key is **composite** and which has **no separate scoping column** puts
> **every** key column in `components` and leaves the **subject empty**.

That sentence covers `stage` — `(space_path, slug)`, both in `components` — and it covers
`task_artifact` under this ADR's correction: `(task_id, key)`, both in `components`, subject empty.
So the two composite-PK kinds now read the same way, and the convention is one rule rather than two.

The alternative that was written here first — subject `space_path`, components `task_id`, `key` — is
not merely wrong about the schema, it is wrong about the shape. It names a column
`task_artifacts` does not have (the DDL is `(task_id, key, markdown, created_at, updated_at)`; the
other two Board-shaped kinds `tasks` and `stages` DO have `space_path`, which is why the error was
easy to miss — it is one row out of six, and the two rows next to it are right). Implemented
literally it asks for a cell that is never there, so every artifact in the corpus is refused; the
divergence it actually produced was worse in a quieter way, filling the subject slot by repeating a
column the table does have (`task_artifact ␁ task_id ␁ task_id ␁ key`) — one component reading two
times, which is a duplicated column, not a scoping key. Neither variant is the rule above, and a
convention whose rows cannot all be derived from one sentence is a convention with a hole in it.

#### ⚠ Amendment — `task_artifact`'s subject was `space_path`, and that row named a column the table does not have

**What was wrong.** This table's `task_artifact` row read `subject = space_path`. `task_artifacts`
has no such column.

**How it was measured.** Against the DDL, not against prose: `CREATE TABLE IF NOT EXISTS
task_artifacts` at `src-tauri/src/storage/db/mod.rs:1080` is `(task_id TEXT, key TEXT,
markdown TEXT, created_at INTEGER, updated_at INTEGER, PRIMARY KEY (task_id, key))` — five columns
and no `space_path`. The other two Board-shaped rows were checked in the same pass and are correct:
`tasks` (`:1032`) and `stages` (`:1010`) each DO have `space_path`. The defect is therefore exactly
one row of six, and the measurement that caught it is the same one `every_column_the_adrs_table_names_is_a_real_column`
in `src-tauri/src/lever/sync/seal.rs` now automates — every subject and component name in this
table, checked against that table's real columns read out of a live database by
`pragma_table_info`, with the empty subject marked as no column at all. That test is the durable
half of this amendment: a subject naming a column its table lacks reddens at build time instead of
on the wire.

**Why correcting it is free RIGHT NOW, and what would make it expensive.** This is a change to an
AAD-bound wire value — §1 and the block quoted in *Why these two* are exactly about that — and
nothing about the correction makes it inherently safe. What makes it free is a fact about *when*:
**no record has ever been pushed. This code has never run against a lever server.** There is no
corpus to orphan, so the id changes cost nothing.

AFTER a first push the same correction would be expensive, and the cost is named rather than
implied: those sealed rows stay in lever's `(user_id, record_id)` slot under the OLD ids, each one
authenticated under an AAD carrying the OLD id, so the client that wrote them can no longer decrypt
them and can never remove them — lever has no delete verb and no GC. Every device would then hold a
framing disagreement it cannot repair, and the old rows would keep counting against every pull's
byte bound forever. The only honest remedy would be a second, wider convention carrying a version —
which is the payload's `v` byte problem arriving on the identity side, and it exists precisely
because it cannot be undone once rows exist.

**The original row is preserved, not quietly rewritten.** It read, verbatim:

```
| `task_artifact` | `task_artifacts` | `space_path` | `task_id`, `key` | **composite PK `(task_id, key)`** — needs TWO components |
```

A corrected irreversible convention has to show that it was corrected and why; a row that silently
changed shape leaves a future reader unable to tell a
considered decision from a typo that was fixed in place.

### The arity rule, and why it is not a fixed 3

`messages` carries three columns in its unique key, so its id has four parts. `task_artifacts` and
`stages` carry composite primary keys, so they also need four. A three-argument
`record_id(kind, session_id, component)` therefore **cannot encode four of the six kinds** —
`tasks`, `stages` and `task_artifacts` have no `session_id` at all, and two of those three have
composite keys. Whatever an agent invented to fill that hole would become a permanent AAD-bound wire
value, which is the failure this ADR exists to prevent.

The variadic form is what makes the two empty-subject kinds (`session`, `stage`) and the two
two-component kinds (`message`, `task_artifact`) expressible with ONE rule instead of two: a part is
empty when the table has no separate scoping key for that kind, and there is one or two components
when the table's unique key has one or two columns besides it. `split_record_id` enforces the arity
that survives the join (`Malformed` below three parts), and `split_record_id ∘ record_id` round-trips
for all kinds — pinned inline, one case per row of the table above and of the addendum below, because
a three-part-only implementation passes a `session` test and fails several of the rows.

#### ⚠ §2 addendum — the Workflows v2 kinds: `workflow_action` and `workflow_edge`

Workflows v2 (`workflow_actions` and `workflow_edges`, `src-tauri/src/storage/db/workflow_v2.rs`'s
`WORKFLOW_V2_SCHEMA`) joins the sync corpus. Both tables have a **globally unique UUID primary key**
— `act_<uuid>` and `edg_<uuid>` — and neither needs a `space_path` in its record id. The rows are:

| kind | table | `subject` | `component`(s) | why |
|---|---|---|---|---|
| `workflow_action` | `workflow_actions` | *(empty)* | `id` (`act_<uuid>`) | the id is GLOBALLY unique, so an empty subject keeps every record id ~51–53 bytes (never near the 256-byte bound even on a deep `space_path`) and avoids binding a machine-local `space_path` into the AAD |
| `workflow_edge` | `workflow_edges` | *(empty)* | `id` (`edg_<uuid>`) | same rule as `workflow_action` |

```
workflow_action ␁ ␁ act_<uuid>
workflow_edge   ␁ ␁ edg_<uuid>
```

**Why an empty subject and not `space_path`.** `space_path` still travels inside `row` (the payload),
and a pulled row whose `space_path` disagrees with the local row of the same `id` is REFUSED
(cross-Space collision — the same rule `apply_task` applies). That guard, not the record id, is what
protects a Space's graph from another Space's rows. Binding `space_path` into the AAD would also make
the same graph unwritable from a second checkout path of one repo (a worktree), which the Cross-PC
Space identity backlog card owns separately.

**Why this addendum is free.** Like the `task_artifact` correction above, no `workflow_action` or
`workflow_edge` record has ever been pushed: the kinds did not exist in the enum before this
addendum, so there is no stored blob to orphan. The addendum is recorded here because the table is
authority and the transcription in `every_column_the_adrs_table_names_is_a_real_column`
(`src-tauri/src/lever/sync/tests/seal.rs`) is derivative of it.

### The delimiter: U+0001, and why `:`, `|` and `/` were rejected

**No Archimedes key alphabet contains a control character**, and that is not luck — it is the
property that has to hold for every part the delimiter can meet:

- Session ids are minted as `format!("arch_{}", uuid::Uuid::new_v4())`
  (`crates/archimedes-codes-harness-core/src/ids.rs:19`) or as `uuid::Uuid::new_v4().simple()`
  (`crates/archimedes-codes-harness-core/src/types.rs:23`): hex, hyphens and underscores.
- Task ids are `format!("tsk_{}", uuid::Uuid::new_v4())` (`src-tauri/src/storage/db/tasks.rs:194`).
- Stage slugs, artifact keys, `sessions.id`, `native_messages.seq` and `messages.kind` are all
  constrained words or numbers.

But two parts are **not** constrained to that alphabet, and both reach the wire:

- **`message_key` is engine-supplied with no schema constraint.** `messages.message_key` is a
  `TEXT` column with no check, no grammar and no length bound (`db/mod.rs:976-985`).
- **`space_path` is an arbitrary user path.** It is `spaces.path`, a `TEXT PRIMARY KEY` holding an
  absolute filesystem path, so it can contain **any byte a filesystem allows** — including `#`,
  spaces, and on the parts that are user-chosen directory names, punctuation of every kind.

A **control character** is the only delimiter that cannot appear in either. `U+0001` is chosen
because it is the first such character and because it renders as nothing in a log line rather than
as a replacement glyph. The three obvious candidates are rejected on the evidence, not on taste:

- **`:`** appears in a Windows absolute path (`C:\Users\…`), which on the parts that are user-chosen
  directory names is exactly the input `space_path` carries.
- **`|`** is legal in a POSIX filename, and Archimedes paths are user-chosen.
- **`/`** is the path separator itself: `space_path` contains it many times over.

Rejection is not a style preference here. A delimiter that can appear inside a part produces two
ids for one row, or one id for two rows — and the second is the collision lever's own length-prefix
comment describes ("two different records authenticate under one AAD"), arriving through our choice
instead of ours being safe. The inline
tests carry the counter-example rather than the claim: a `message_key` containing `:`, `|`, `/`,
`-`, `_` and a space, and a `space_path` containing a `#` and a space, both round-trip.

### The 256-byte bound is the one most likely to bite

`space_path` is an absolute filesystem path, so of the six kinds this is the one where the bound is
reachable by ordinary data rather than by a bug: a path over ~200 bytes plus a `tsk_<uuid>` task id
(40 bytes) plus two delimiters plus the kind exceeds 256. The bound is enforced in BYTES, as §1
records, and `record_id` returns `RecordIdError::TooLong(usize)` rather than panicking: an
over-long id is a 400 from lever, and a caller that can recover beats a caller that crashes a sync
loop. Both sides of the boundary are pinned inline, on a multi-byte fixture.

## 3. The payload: one JSON object per record, `v` first

```json
{"v":1,"kind":"message","session_id":"…","row":{ …the row's own fields… }}
```

`src-tauri/src/lever/schema.rs` fixes this as `PayloadEnvelope { v, kind, session_id, row }`, with
`PAYLOAD_SCHEMA_VERSION: u8 = 1` and `RecordKind` as exactly six snake_case strings:
`"session"`, `"message"`, `"native_message"`, `"task"`, `"task_artifact"`, `"stage"` — the same six
kinds, in the same order, as §2's table.

**`v` is the schema version, and the reader MUST branch on it and refuse a version it does not know
rather than guessing.** Guessing is what turns a format change into silent data loss: a field whose
meaning moved would be read as the old meaning and written back to the local database. Refusing is
loud, bounded, and costs one row until a reader catches up.

The same argument is why the field below is named for what it holds: a refusal can only be issued
against a version, and against a field whose meaning is unstated there is nothing to refuse — the
reader is left to guess, which is the thing this section forbids.

`v` is the **client's own insurance and nothing server-side provides or requires it.** lever stores
`payload` as opaque bytes (`docs/api-v1.md:493-498`: *"lever does not open it — it has no key, no
password and nothing to derive one with"*), and its `sync_record_versions` table has a `version`
column that means something else entirely: the sync *counter* a pull pages on, not a schema version.
Two version fields with different meanings in one row is exactly why the schema version travels
INSIDE the ciphertext and is named `v` and not `version`.

`v` is **FIRST in the serialised order**, and that is asserted on the raw JSON string's first two
characters rather than on a parsed map: `serde_json` preserves declaration order for structs, and a
map's iteration order proves nothing about the wire. First is not decoration. It is the one byte
position a reader can check before it commits to parsing the rest, and it is the position a
future tool that has to classify unknown blobs by hand will look at.

### `session_id` is the ROW's session id, and EMPTY where the table has none

The example above carries `"session_id":"…"`, and a field named `session_id` has to say what it
holds. It holds **the row's own session id**:

| kind | `session_id` in the envelope | from |
|---|---|---|
| `session` | the row's real id | `sessions.id` — the id IS the session id, and it is a `component` in §2's table rather than the subject |
| `message` | the row's real id | `messages.session_id` |
| `native_message` | the row's real id | `native_messages.session_id` |
| `task` | `""` | `tasks` holds no session id in ANY column |
| `task_artifact` | `""` | `task_artifacts` holds no session id in ANY column |
| `stage` | `""` | `stages` holds no session id in ANY column |

**It is never the user id.** The user id is already bound into the AAD every blob is authenticated
under (§1), and repeating it in the payload would put one value in two places under two names — the
same ambiguity lever solves for its own two AAD strings with length prefixes ("two different records
authenticate under one AAD"), arriving here between a payload field and an AAD half instead of
between two record ids.

⚠ **Amendment — the field was filled with the user id, and the correction is free for the same
reason §2's was.** `CorpusRow::envelope` built the envelope with `session_id: user_id.to_string()`,
where `user_id` is the device's `owner_hint` and "the `user_id` every record of this install seals
under" (`sync/engine.rs:40`). Three facts made it wrong rather than merely untidy:

1. `PayloadEnvelope` declared the field with no claim that it meant the user, so the name was the
   only thing a reader had;
2. the worked example above puts a *session* under a field named for one;
3. **`schema::tombstone(kind, session_id)` takes a real Archimedes session id and serialises through
   THIS SAME STRUCT**, so a tombstone carried `session_id: "arch_cafe"` while every other record
   carried `session_id: "user-…"` — one field, two meanings, in one sealed corpus.

Nothing reads the field back today and no test asserted its value, so this is a **write-only**
correction: it is cheap now and expensive later for exactly the reason §2's amendment is. The
payload is NOT AAD-bound — unlike the record id, a changed payload does not strand a blob — but
`v`'s whole justification (§3 above) is that a reader MUST NOT have to guess a field's meaning, and
a field named `session_id` holding a user id is the guess this file forbids. `v` would not have
discriminated it either: the fix does not move the schema version, because a reader that opened an
old blob still reads `row` the same way and simply stops finding a user id under a session's name.

**The empty string for the three Board kinds is a rule, not a hole.** No value is invented for
them and the user id is NOT the fallback: `tasks`, `task_artifacts` and `stages` have no session id
in any column (the Board's link to a Session lives in `task_sessions`, a JOIN TABLE that is not one
of the six corpus tables and is not walked), so `""` is the honest "no such thing for this row". A
synthetic id, the row's primary key, or the user id would all be values a reader could not detect
as invented — and the reader is the one being told not to guess.

The rule is implemented in `src-tauri/src/lever/sync/seal.rs` as `CorpusRow::session_id` — a
property OF THE KIND, read off the row's cells, like §2's subject, so no call site can pass a user
id into it — and pinned for all six kinds by
`every_sealed_envelope_carries_its_own_session_id_and_never_the_user`. `envelope()` takes NO
`user_id` parameter any more: a caller cannot put a value in a field it cannot reach.

**And the tombstone writer now derives the SAME field the SAME way**, which is why §4's signature
widened to `(kind, parts)` instead of growing a session-id parameter: `tasks`, `task_artifacts` and
`stages` have no session id to pass, so a writer that took one as an argument could only be filled
by a caller inventing a value. `schema::tombstone(kind, parts)` reads the field off the parts list —
the subject for `message` / `native_message`, the sole component for `session`, `""` for the three
Board kinds — so the two writers of one struct cannot disagree about what the field means. Pinned by
`a_tombstone_envelope_derives_its_session_id_from_the_parts_for_every_kind` in `schema.rs` and by
`a_board_tombstone_envelope_carries_the_empty_session_id_and_the_row_kind` in
`sync/tests/tombstone.rs`, the latter reading the value off an OPENED blob rather than off the
struct.

## 4. Deletion is a tombstone, and the JSON spelling below is NOT authority

lever has no delete verb — ADR 0007 Decision 7 (`docs/decisions/0007-total-sync-e2ee.md:119-124`)
says so and gives the reason: *"lever has no delete verb, because a delete lever could see would be
a delete lever could run."* A delete therefore travels as a RECORD whose payload says it is deleted,
and `schema::tombstone(kind, parts)` builds it: `row` is the single-key object
`{"deleted": true}`.

**A tombstone's `session_id` is the deleted row's real session id, which is the third of the three
reasons §3's amendment was needed.** It serialises through the SAME `PayloadEnvelope` a corpus row
does — so before the amendment one struct was being filled with a session id by this writer and a
user id by the other. The tombstone needed no change to be consistent; the corpus row did.

#### ⚠ Amendment — the signature is `(kind, parts)`, and the "a Board delete pushes nothing" clause is REVOKED

**What this section used to say.** That `schema::tombstone` "takes `(kind, session_id)` and so
reaches only the three kinds whose subject IS a session id", and that a Board delete is therefore
local-only. The Consequences carried the same clause.

**What was measured.** The grammar was settled by compiling and running `ids::record_id`'s join,
because two grounding passes disagreed about what `&["", session_id]` builds. The run's output is
the table below, reproduced in full in ADR 0150:

| kind | live id | tombstone id (`&["", session_id]`) | equal? |
|---|---|---|---|
| `session` | `session␁␁<id>` | `session␁␁<id>` | **YES** |
| `message` | `message␁<session>␁<kind>␁<key>` | `message␁␁<session>` | no |
| `native_message` | `native_message␁<session>␁<seq>` | `native_message␁␁<session>` | no |
| `task` | `task␁<space_path>␁<id>` | `task␁␁<session>` | no |
| `task_artifact` | `task_artifact␁␁<task_id>␁<key>` | `task_artifact␁␁<session>` | no |
| `stage` | `stage␁␁<space_path>␁<slug>` | `stage␁␁<session>` | no |

(`␁` is U+0001; a doubled `␁␁` is the EMPTY SUBJECT §2's `session`, `task_artifact` and `stage` rows
name.) **One kind of six deletes anything; five write a phantom row that reports success** — lever
stores a blob under a `record_id` no row ever had, answers 200, and the row stays on both devices.
Nothing errors and nothing is logged.

**Why "pushes nothing" was not an acceptable resolution.** The clause treated the missing parameter
as a limit to be recorded. But lever learns a row is gone only by RECEIVING a record that says so —
that is ADR 0007 Decision 7's own reason for having no delete verb — so a delete that pushes nothing
does not delete, it declines to. The clause was a gap with a sentence over it.

**What replaced it.** `schema::tombstone(kind, parts)` takes the row's own parts — the same list
`ids::record_id` joins for the live id — and `SyncEngine::push_tombstone_for_parts(kind, parts)` is
the call that pushes it. `session_id` is derived from those parts rather than passed in: the subject
for `message` / `native_message`, the sole component for `session`, and `""` for the three Board
kinds, which is §3's rule applied to a delete. `SyncEngine::push_tombstone(kind, session_id)` is kept
as the session-shaped caller and its doc says what it builds.

**The equality holds because the CALL SITE passes the row's own parts, and neither function
normalises anything.** A caller that hand-writes a two-component `message` list — or a one-component
`session` list, `["", id]` missing its empty subject — builds a legal id for a row that does not
exist. `ids::record_id`'s only refusal is an empty parts list. ADR 0150 records that limit, and
`lever/sync/tests/tombstone.rs` pins the equality for all six kinds with `message` under both of its
spellings.

⚠ **That spelling is a client-side convention and NOT authority.** It comes from
`lever:docs/research/total-sync-design.md` (~line 186): *"`_createTombstone(id)` sets
`tombstone.deleted = true` and it travels *inside* the encrypted payload, which is what lets other
clients learn about a delete on their next poll."* That is a **research document**, and it is a
document lever's own ADR 0007 corrects three other claims against. ADR 0007 Decision 7 itself says
only *"Deletion is a tombstone INSIDE the encrypted payload"* and does **not** fix the JSON
spelling; the `tombstone.deleted` shape above is Firefox Sync's, quoted second-hand.

The research doc's own hedge is the load-bearing sentence, and it is what makes the choice safe
rather than merely plausible: *"Deletion-as-record is a client-side convention on a payload-agnostic
server, not a protocol feature."* lever is payload-agnostic — it cannot open the blob to check its
shape — so ANY spelling works between our own readers and writers, and the spelling is ours to
change while `v` still discriminates. What is NOT ours to change is the requirement that a delete
travels as a record at all: the server never learns a row is gone except by receiving a record that
says so.

## Portable cross-PC Space identity — Task 121 addendum

Task 121 adds `space_config` to the synced corpus (six synced kinds; the enum also retains
legacy coding-session variants) and a portable Space identity layer without changing the
local board schema's canonical paths. The existing authority
table above remains the rule for legacy raw-path records; this addendum records the new
wire shape and its migration/parking behavior.

- `space_sync_links` stores `(space_path, sync_key, git_remote, is_worktree, updated_at)`.
  It deliberately has no foreign key to `spaces`: a link can be created or inspected
  independently of a local board row, and opening an old database does not introduce a
  board-table relationship. `spaces.path` remains the canonical local path.
- A linked Space's wire records use `space_sync_key` in the payload and the portable key
  in the record-id scope. Seed and dirty-push sealing share `Db::portable_corpus_row`, so
  they cannot disagree about the id or payload. Legacy unlinked raw paths retain their
  previous raw-path behavior.
- On pull, an explicit payload `space_sync_key` is authoritative. If it resolves to a local
  link, the cells are remapped to that local path and `space_sync_key` is removed before the
  local write. A custom key with no link parks the record rather than guessing a path. A
  legacy absolute-path scope remains usable without a link. Record-id-only portable rows
  also remap when their scope resolves; payload-only workflow/artifact records are handled
  through the same path without decrypting or re-sealing them during a link reset.
- `space_config` uses an empty subject and one component containing the Space identity,
  matching the stage/config scope shape. Its payload carries `space_sync_key` when linked
  and `space_path` for legacy unlinked Spaces. It participates in pull, park, and tombstone
  handling like the other synced kinds.
- Dirty tombstones use the same portable conversion as live rows. The local parent path is
  retained as queue metadata because workflow and artifact record ids do not carry it;
  the tombstone's payload receives the portable key without needing the deleted local row.
- `lever_parked.space_sync_key` is nullable metadata added by the existing lazy migration
  path. An explicitly parked portable-Space record with no current local link waits before
  the retry cap and does not consume attempts. Missing-parent and transient-write retries
  retain the existing cap of five and retire rather than delete the row. Establishing or
  changing a link resets attempts only for exact matching records, including payload-only
  records; it does not decrypt blobs or reset unrelated records.
- A parked tombstone now goes through the normal checked apply path rather than being
  discarded. A successful delete is counted in `SyncCycle.deleted` (not `applied` or
  `parked_drained`) and contributes to the UI refresh event. The public sync IPC outcome
  remains unchanged.

## Task 121 consequences

- Canonical local paths and portable wire identities are intentionally separate. Moving or
  recreating a checkout requires updating its explicit link; a custom key is never treated
  as a filesystem path by inference.
- Existing raw-path records remain readable, but linked records and legacy records can
  coexist in the same corpus. The conversion is at the sync boundary, not a migration of
  local board rows.
- Portable tombstones preserve the same authenticated `record_id` convention as live rows:
  the id and payload are built from the same portable parts. A link change does not rewrite
  an already sealed parked blob.

## Consequences

- **The `record_id` never travels in the payload envelope.** `PayloadEnvelope` carries `kind`,
  `session_id` and `row`, and the record id is NOT among them — lever already has it as the row's
  primary-key column, so a second copy inside the ciphertext would be a second source of truth for
  the one value that is irreversible. A reader reconstructs the id from the row through §2's table.
- **The `user_id` never travels in the payload envelope either, and for the same reason in reverse.**
  It is bound into the AAD of every blob and appears in no field: §3's amendment is the record of
  what happened when it did, in a field named `session_id`. One value, one place, one name — the
  payload's `session_id` is the ROW's session id or `""`, and nothing else is allowed in it.
- **The kind strings are spelled twice, deliberately, and a test pins the two together.**
  `schema::RecordKind`'s serde form and `ids::kind_as_str`'s match are the same strings, and
  `the_kind_spellings_cannot_drift_from_serdes` asserts they agree for every variant. The duplication buys
  keeping the record id out of the JSON layer — no serializer, no allocation and no `Result` on the
  one function every record pays for — and the test is what makes it safe. The drift it would catch
  is AAD-bound.
- **`split_record_id` enforces ARITY, not the per-kind emptiness rules.** `RecordIdParts` carries
  only `kind` / `subject` / `components`, so it cannot tell a `session` (empty subject legal) from a
  `message` (empty subject illegal) without a field naming the row's table; a caller that knows its
  kind asserts the table's rule. Adding that field later changes what a decoded id answers with, so
  it is recorded as a limit here rather than discovered by a caller that trusted the round trip.

- **`ids.rs` imports `schema.rs`, and `schema.rs` never imports `ids.rs`.** `RecordKind` is part of
  the payload envelope, so it is declared in `schema.rs`, while `record_id`'s signature needs it —
  so the edge points from `ids` to `schema`. The reverse edge is a module cycle, which is a compile
  error with no obvious fix. Stated because the natural instinct is the other way round.
- **There is no `adr.rs` mirroring this file.** A constants file restating these numbers would be a
  second home for the same decisions, and the two would drift. The ADR is the prose; `ids.rs` and
  `schema.rs` are the code; nothing is a copy of both.
- **`src-tauri/src/lever/mod.rs` declares EXACTLY four modules** — `crypto`, `ids`, `schema`,
  `store` — alphabetically, and the comment above the list states the rule that a `pub mod` is
  written by the task that CREATES its file. Writing all six up front is unsound: a module declared
  before the wave that creates it does not build at fan-in. `client`, `sync`, `settings` and
  `sync_loop` are declared by later tasks in later waves.
- **`loop.rs` cannot exist.** `loop` is a Rust keyword (`rustc` rejects `pub mod loop;` with
  "expected identifier, found keyword"), so the sync-loop module is `sync_loop.rs`. Recorded here
  because a plan naming it `loop.rs` will be written back to disk by an agent that does not check.
- **The tests are inline, and there is deliberately no `lever/tests/` tree.** ADR 0113 gives a
  *split* production unit a mirror `tests/` tree; nothing here is split, and a shared
  `tests/mod.rs` would be the one file every wave-1 sibling has to edit — which breaks the wave.
  Inline `#[cfg(test)] mod tests` is also the house pattern for this layer. It counts toward the
  file's code lines (`scripts/check-file-size.sh`), so each module stays well under the 800-line
  production gate with its tests included; split by subject rather than adding a baseline entry if
  one grows.
- **The byte/character discrepancy is accepted, not harmonised.** lever's docs say "characters" and
  its code says bytes. The client counts bytes, and the ADR records the gap so a future reader
  reconciling the two docs knows which side this code follows and why.
- **⚠ A tombstone's `record_id` IS a deleted row's `record_id` — and the old clause below is
  REVOKED.** It read, verbatim: *"A tombstone never reaches lever's `record_id` namespace.
  `schema::tombstone` takes `(kind, session_id)` and carries NO task, artifact or stage kind, so a
  delete of a Board row is local-only and pushes nothing."* The premise was right — `(kind,
  session_id)` cannot express a Board row's scoping key — and the conclusion was a gap with a
  sentence over it, because lever learns a row is gone only by RECEIVING a record that says so.
  ADR 0150 measures the shape (`&["", session_id]` is the deleted row's own id for `session` and a
  phantom for the other five — one kind of six deletes anything), widens the signature to
  `(kind, parts)`, and pins the equality for all six kinds with `message` under both spellings.
  `SyncEngine::push_tombstone_for_parts` is the call; `push_tombstone` remains as the session-shaped
  caller and builds `&["", session_id]`, which is §2's `session` row.
- **`CorpusRow::subject()` and `CorpusRow::components()` are `pub`, for that same reason.** A delete
  call site that holds a row has to be able to pass that row's OWN parts, and a hand-written parts
  list is a phantom row: neither function normalises anything, and `record_id`'s only refusal is an
  empty parts list.