//! The APPLY: the six per-kind writers a PULLED record lands in, plus the park the
//! engine uses for a record whose parent has not arrived yet.
//!
//! WHY THIS IS A `storage/db` SIBLING AND NOT A REGION OF `lever/sync/apply.rs`:
//! [`Db`]'s `conn` is PRIVATE (`mod.rs:183-184`) and nothing outside `storage/db` can
//! run SQL. The engine owns the DECISIONS — kind order, the conflict rule, the park
//! and drain — and this sibling owns the one thing it cannot: the statements.
//!
//! ⚠ THE NEVER-WRITE LIST IS THE WHOLE REASON THIS FILE EXISTS SEPARATELY FROM A
//! BLIND UPSERT. A pull that wrote every column would destroy local board ordering,
//! and the three columns that do it are named at each writer below:
//!
//! - `tasks.number` is DERIVED PER SPACE (`MAX(number) + 1 WHERE space_path`,
//!   `tasks.rs`), so a second device's number is a number this board never minted —
//!   two devices collide into duplicates inside ONE Space, and `number` is the label
//!   a person says out loud ("move T3 to doing").
//! - `tasks.sort_order` / `stages.sort_order` / `sessions.sort_order` are LOCAL
//!   LAYOUT: a column's display position is this machine's arrangement.
//! - `sessions.title_stage` is the column `set_session_title_stage` guards with a
//!   compare-and-set, so a blind write would overwrite a stage a human chose.
//!
//! ⚠ AND `messages.id` IS NEVER WRITTEN EITHER, for a reason the plan's list does not
//! name: it is the `INTEGER PRIMARY KEY`, and a pulled record's id is the id of a row
//! on ANOTHER machine. Writing it would collide with the local transcript's own ids —
//! the local row keeps its id and the content lands under it.
//!
//! THE SIX `RAW_*_COLUMNS` CONSTS ARE `pub(super)` AND REUSED BELOW, NOT
//! RE-DECLARED: from a `storage/db/<child>.rs` they reach `storage::db`, which is the
//! visibility `lever_sync.rs`'s `SyncRow` docs describe.

use rusqlite::params;
use rusqlite::OptionalExtension;

use archimedes_codes_harness::clock::now_ms;
use archimedes_codes_harness::debuglog;

use crate::lever::schema::RecordKind;

use super::lever_dirty::{artifact_record_id, task_record_id};
use super::{Db, DbError};

/// How many times ONE parked record is RETRIEVED for a re-open before it stops being
/// re-opened.
///
/// WHY A CAP AT ALL: `lever_sync_state` has no retry column and lever has no GC, so a
/// parent that never arrives would be a permanent row AND a permanent re-open cost on
/// every cycle. Five is enough for a parent that lands a page later (the normal case)
/// and small enough that the cost of a parent that never lands is bounded.
///
/// ⚠ THE CAP GATES THE **RE-OPEN COST** AND NEVER THE ROW'S EXISTENCE, and that
/// distinction is the whole of this change. The row is a local row a human can see and
/// a later cycle can still apply; deleting it at the threshold would destroy data
/// because of a fact about the SERVER's corpus. Past the cap the drain logs once with
/// the reason and leaves the row parked.
///
/// AND AN ATTEMPT IS ONE RETRIEVAL, NOT ONE PARK: re-parking a row that is already
/// parked adds nothing (the parent is still missing and nothing was learned), so the
/// count moves only where a retrieval actually happened.
pub const PARK_ATTEMPT_CAP: i64 = 5;

/// One row of the park, as the engine's drain reads it.
pub type ParkedRow = (String, RecordKind, String);

/// How one pulled record landed.
///
/// FOUR OUTCOMES AND EACH IS A DIFFERENT FACT, which is why they are variants and not
/// a `bool`: a record the local row already beat is not a failure, a record whose
/// parent is not here yet is not a refusal, and a record this build cannot read is a
/// refusal that must stay loud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyWrite {
    /// The row landed, and it is `true` when a row already existed (an UPSERT's
    /// update arm rather than its insert arm).
    Written { updated: bool },
    /// THE PULLED RECORD SAID THE ROW IS GONE, and the local row was DELETED through
    /// its own key. A tombstone is not "nothing to do": it is a delete the other
    /// device made, and a pull that observed it without acting on it left a live local
    /// row that the next push sent back under its original `record_id` — the far side
    /// resurrecting the record for every device.
    ///
    /// ⚠ IT CARRIES THE RECORD ID IT DELETED UNDER, and that is what keeps the delete
    /// out of `apply_pulled`'s `landed` set. A tombstone the writer did NOT ACT ON —
    /// the row was already gone, or its key is not one of the six ADR 0147 §2
    /// spellings — is [`Self::Rejected`], never this arm: a delete that landed nowhere
    /// must not clear the dirty row of a record it never touched.
    Deleted {
        record_id: String,
        /// The row's `space_path` BEFORE the delete ran — captured because a
        /// `WorkflowAction`/`WorkflowEdge` record id carries no `space_path`, and the
        /// caller uses it to re-sync the Space's stage mirrors once the graph changed.
        /// `Stage` and `Task` populate it from the record id's own parts.
        space_path: Option<String>,
    },
    /// The LOCAL row is newer, so it was kept: the record id and the local
    /// `updated_at` that won, in epoch millis. The engine appends this to its
    /// `conflicts` list and marks the local version dirty.
    Conflict {
        record_id: String,
        local_updated_at: i64,
    },
    /// The parent is not here yet, so the record is parked and its payload is the
    /// SEALED blob to retry with. NOT a refusal — the plan's rule is that a
    /// missing-parent record is parked and a later cycle applies it.
    Parked,
    /// The row's key would not fit the table's own contract: a kind the writer does
    /// not know, a key column that is absent or of the wrong type. Carries the reason.
    Rejected(String),
}

impl Db {
    // ── the six writers, one per kind ───────────────────────────────────────────

    /// Land one pulled `session` row.
    ///
    /// ⚠ `sort_order` and `title_stage` are NEVER written, and both are local: the
    /// list position is this machine's arrangement, and `title_stage` is guarded by a
    /// compare-and-set locally (`set_session_title_stage`) that a blind write would
    /// defeat. `created_at` IS written — it is the row's own age, not layout.
    /// NO CONFLICT DETECTION, and that is not an oversight: `sessions` has no
    /// `updated_at` column (measured against the DDL, `mod.rs:933`), so there is no
    /// local clock to compare lever's against. Last-write-wins, no conflict entry.
    pub fn apply_session(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        let id = text(cells, "id")?;
        let cwd = text(cells, "cwd")?;
        let capabilities = raw(cells, "capabilities_json");
        let is_subagent = integer(cells, "is_subagent")?;
        let archived = integer(cells, "archived")?;
        let created_at = integer(cells, "created_at")?;
        let title = optional_text(cells, "title");
        let context_usage = raw(cells, "context_usage_json");
        let todos = raw(cells, "todos_json");
        let cost_usd = optional_f64(cells, "cost_usd");
        let parent_session_id = optional_text(cells, "parent_session_id");
        let harness_id = optional_text(cells, "harness_id");
        let external_session_id = optional_text(cells, "external_session_id");
        let ready = optional_integer(cells, "ready");
        let advance_outcome = optional_text(cells, "advance_outcome");
        let guard = self.conn.lock().expect("db mutex poisoned");
        let updated = guard.execute(
            "INSERT INTO sessions
               (id, cwd, created_at, title, capabilities_json, archived, context_usage_json,
                is_subagent, todos_json, cost_usd, parent_session_id, ready, advance_outcome,
                harness_id, external_session_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(id) DO UPDATE SET
               cwd = excluded.cwd,
               created_at = excluded.created_at,
               -- ⚠ `title` IS COALESCED AND NOT REPLACED, and the reason is a column
               -- this table's OWN writer guards: `set_session_title_stage` writes a
               -- title and a `title_stage` in ONE statement, so a pull carrying a
               -- record from a device that had not yet generated a title would blank a
               -- title a human or the generator settled HERE. A record that DID carry a
               -- title wins (the COALESCE takes the first non-NULL, which is the pulled
               -- one); a record that carried none leaves the local one alone.
               title = COALESCE(excluded.title, sessions.title),
               capabilities_json = excluded.capabilities_json,
               archived = excluded.archived,
               context_usage_json = excluded.context_usage_json,
               is_subagent = excluded.is_subagent,
               todos_json = excluded.todos_json,
               cost_usd = excluded.cost_usd,
               parent_session_id = excluded.parent_session_id,
               ready = excluded.ready,
               advance_outcome = excluded.advance_outcome,
               harness_id = excluded.harness_id,
               external_session_id = excluded.external_session_id",
            params![
                id,
                cwd,
                created_at,
                title,
                capabilities,
                archived,
                context_usage,
                is_subagent,
                todos,
                cost_usd,
                parent_session_id,
                ready,
                advance_outcome,
                harness_id,
                external_session_id,
            ],
        )?;
        Ok(ApplyWrite::Written {
            updated: updated > 0,
        })
    }

    /// Land one pulled `message` row.
    ///
    /// ⚠ `id` IS NEVER WRITTEN — see this file's header. The conflict target is the
    /// table's own `UNIQUE(session_id, kind, message_key)`, so a replayed row
    /// collapses onto the row that is already here.
    ///
    /// A row whose `session_id` is not in `sessions` is [`ApplyWrite::Parked`], NOT a
    /// failure: `messages.session_id` carries `REFERENCES sessions(id)` and the
    /// foreign_keys pragma is live, so the insert would fail with a constraint error
    /// that reads like corruption. The parent's arrival is what unblocks it.
    /// NO CONFLICT DETECTION: `messages` has `created_at` only.
    pub fn apply_message(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        if !self.session_exists(cells, "session_id")? {
            return Ok(ApplyWrite::Parked);
        }
        let session_id = text(cells, "session_id")?;
        let kind = text(cells, "kind")?;
        let message_key = optional_text(cells, "message_key");
        let payload_json = text(cells, "payload_json")?;
        let created_at = integer(cells, "created_at")?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "INSERT INTO messages (session_id, kind, message_key, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id, kind, message_key) DO UPDATE SET
               payload_json = excluded.payload_json,
               created_at = excluded.created_at",
            params![session_id, kind, message_key, payload_json, created_at],
        )?;
        Ok(ApplyWrite::Written { updated: false })
    }

    /// Land one pulled `native_message` row.
    ///
    /// ⚠ NO `id` COLUMN EXISTS HERE (the key is `(session_id, seq)`) and the same
    /// parent rule as [`Self::apply_message`] applies: the FK is live, so a row whose
    /// session is absent is parked and not forced.
    /// NO CONFLICT DETECTION: `native_messages` has `created_at` only.
    pub fn apply_native_message(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        if !self.session_exists(cells, "session_id")? {
            return Ok(ApplyWrite::Parked);
        }
        let session_id = text(cells, "session_id")?;
        let seq = integer(cells, "seq")?;
        let role = text(cells, "role")?;
        let content_json = text(cells, "content_json")?;
        let created_at = integer(cells, "created_at")?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "INSERT INTO native_messages (session_id, seq, role, content_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id, seq) DO UPDATE SET
               content_json = excluded.content_json,
               created_at = excluded.created_at",
            params![session_id, seq, role, content_json, created_at],
        )?;
        Ok(ApplyWrite::Written { updated: false })
    }

    /// Land one pulled `stage` row.
    ///
    /// ⚠ `sort_order` IS NEVER WRITTEN — it is the column's DISPLAY POSITION on this
    /// board, and `reorder_stages` owns it locally. Everything else, including the two
    /// canvas coordinates and the two JSON columns, is the row's own content and is
    /// written as stored.
    ///
    /// NO CONFLICT DETECTION, and `stages` is the sharpest case for it: the table has
    /// NEITHER `created_at` NOR `updated_at` (Decision 3, measured against the DDL at
    /// `mod.rs:1010`), so there is no local clock and no wire clock to compare.
    pub fn apply_stage(
        &self,
        cells: &[(String, serde_json::Value)],
    ) -> Result<ApplyWrite, DbError> {
        let space_path = text(cells, "space_path")?;
        let slug = text(cells, "slug")?;
        let label = text(cells, "label")?;
        let on_enter = optional_text(cells, "on_enter");
        let on_enter_skill = optional_text(cells, "on_enter_skill");
        let next_slugs = raw(cells, "next_slugs");
        let next_outcomes = raw(cells, "next_outcomes");
        let auto = optional_integer(cells, "auto").unwrap_or(0);
        let prompt_prefix = optional_text(cells, "prompt_prefix");
        let position_x = optional_f64(cells, "position_x");
        let position_y = optional_f64(cells, "position_y");
        // `graph_mirrored` defaults to 0 when absent in older payloads — a record
        // from a device that predates the v2 mirror flag still lands, and the
        // lazy seed's predicate (`ensure_workflow_edges_seeded_on`) reads this
        // column to decide whether to re-seed. A pulled v2 stage that carried
        // `graph_mirrored = 1` but had the flag dropped here would re-seed stale
        // edges on the receiving PC, so the flag is written whenever present.
        let graph_mirrored = optional_integer(cells, "graph_mirrored").unwrap_or(0);
        let guard = self.conn.lock().expect("db mutex poisoned");
        // `on_enter` and `auto` carry `NOT NULL DEFAULT` in the DDL, so a record from
        // a device that omitted them still lands: the DEFAULT is this table's own
        // answer, not an invention here.
        guard.execute(
            "INSERT INTO stages
               (space_path, slug, label, on_enter, on_enter_skill, next_slugs, auto,
                prompt_prefix, position_x, position_y, next_outcomes, graph_mirrored)
             VALUES (?1, ?2, ?3, COALESCE(?4, 'none'), ?5, ?6, COALESCE(?7, 0), ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(space_path, slug) DO UPDATE SET
               label = excluded.label,
               on_enter = COALESCE(excluded.on_enter, stages.on_enter),
               on_enter_skill = excluded.on_enter_skill,
               next_slugs = excluded.next_slugs,
               auto = COALESCE(excluded.auto, stages.auto),
               prompt_prefix = excluded.prompt_prefix,
               position_x = excluded.position_x,
               position_y = excluded.position_y,
               next_outcomes = excluded.next_outcomes,
               graph_mirrored = excluded.graph_mirrored",
            params![
                space_path,
                slug,
                label,
                on_enter,
                on_enter_skill,
                next_slugs,
                auto,
                prompt_prefix,
                position_x,
                position_y,
                next_outcomes,
                graph_mirrored,
            ],
        )?;
        Ok(ApplyWrite::Written { updated: false })
    }

    /// Land one pulled `task` row, with the local-vs-pulled clock comparison.
    ///
    /// ⚠ `number` AND `sort_order` ARE NEVER WRITTEN. `number` is derived per Space
    /// (`MAX(number) + 1 WHERE space_path`) so a pulled number is a number this board
    /// never minted — two devices would collide into duplicates inside one Space, and
    /// it is the label a person says out loud. `sort_order` is the column's local
    /// position. A pulled row therefore lands with THIS board's number and position.
    ///
    /// THE CONFLICT RULE, per Decision 3: `tasks` has `updated_at` on BOTH sides, so
    /// `pulled_updated_at` (epoch millis, converted from lever's RFC 3339 by the
    /// caller) is compared against the local one and the OLDER side loses. An unparseable
    /// wire value reaches this function as `i64::MAX` — the caller's parse failure
    /// arm, "newer than anything" — which is the NO-CONFLICT arm. It is never
    /// `i64::MIN`: against `pulled < local` that reads as infinitely old, and every local
    /// edit of the record would be a conflict forever.
    pub fn apply_task(
        &self,
        cells: &[(String, serde_json::Value)],
        pulled_updated_at: i64,
    ) -> Result<ApplyWrite, DbError> {
        let id = text(cells, "id")?;
        let space_path = text(cells, "space_path")?;
        let title = text(cells, "title")?;
        let body = optional_text(cells, "body");
        let spec_path = optional_text(cells, "spec_path");
        let stage_slug = text(cells, "stage_slug")?;
        let created_at = integer(cells, "created_at")?;
        let updated_at = integer(cells, "updated_at")?;
        let tags = raw(cells, "tags");
        // THE RECORD ID, built from the SAME two columns the row's own writers mark
        // with, and not from the bare `id`.
        //
        // ⚠ A CONFLICT'S RECORD ID IS WHAT THE ENGINE MARKS DIRTY, and a task's record
        // id is `task ␁ <space_path> ␁ <id>` (ADR 0147 §2) — NOT the bare `tsk_<uuid>`.
        // The bare id reads back through `split_record_id` as an UNKNOWN KIND and is
        // refused, so the local version was never marked dirty and never went back out:
        // the opposite of what that function's own doc claims ("the recovery is a MARK").
        // The two now cannot disagree, because both are built by one helper.
        let record_id =
            task_record_id(&space_path, &id).map_err(super::messages::lever_marker_error)?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        let local: Option<(String, i64)> = guard
            .query_row(
                "SELECT space_path, updated_at FROM tasks WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        if let Some((local_space, local_updated_at)) = &local {
            if local_space != &space_path {
                // ⚠ A SPACE REMAP IS A **RECORD-ID CHANGE**, and `task_record_id`'s own
                // doc says so: the subject of a `task` row IS its `space_path`. Accepting
                // it as an update would move the card into another Space's numbering while
                // keeping the number it had in the old one — two cards in one Space sharing
                // the label a person says out loud ("move T3 to doing"), which is exactly
                // the collision the never-write list at this file's head exists to prevent.
                //
                // Refused rather than re-derived, and NOT parked: parking it would retry
                // forever on a parent that can never arrive, because the thing missing here
                // is not a row — it is a decision only a human can make (delete here, or
                // delete there and let this record arrive as a new one).
                return Ok(ApplyWrite::Rejected(format!(
                    "the card already exists in `{local_space}` and the pulled record says \
                     `{space_path}` — a Space remap is a record-id change, not a column \
                     update, so it is refused rather than moved into another Space's numbering"
                )));
            }
            if pulled_updated_at < *local_updated_at {
                return Ok(ApplyWrite::Conflict {
                    record_id: record_id.clone(),
                    local_updated_at: *local_updated_at,
                });
            }
        }
        // `number` / `sort_order` ARE NOT IN THIS STATEMENT. A brand-new row still has
        // to carry them because both are `NOT NULL`, so the insert arm floors them the
        // same way `create_task` does — and the floor is the LOCAL board's, which is
        // exactly what a pulled row must not overwrite on the update arm.
        let number: i64 = guard.query_row(
            "SELECT COALESCE((SELECT MAX(number) FROM tasks WHERE space_path = ?1), 0) + 1",
            params![space_path],
            |row| row.get(0),
        )?;
        let sort_order: i64 = guard.query_row(
            "SELECT COALESCE((SELECT MAX(sort_order) FROM tasks WHERE space_path = ?1), -1) + 1",
            params![space_path],
            |row| row.get(0),
        )?;
        guard.execute(
            "INSERT INTO tasks
               (id, space_path, number, title, body, spec_path, stage_slug, sort_order,
                created_at, updated_at, tags)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET
               -- `space_path` IS **NOT** IN THIS SET LIST, and the refusal above is the
               -- reason: this arm is only reached when the local row and the pulled record
               -- agree on the Space, so the column is a no-op here — and leaving it out
               -- makes the remap refusal a fact about the statement rather than a check
               -- somebody has to remember to run.
               title = excluded.title,
               body = excluded.body,
               spec_path = excluded.spec_path,
               stage_slug = excluded.stage_slug,
               created_at = excluded.created_at,
               updated_at = excluded.updated_at,
               tags = excluded.tags",
            params![
                id, space_path, number, title, body, spec_path, stage_slug, sort_order, created_at,
                updated_at, tags,
            ],
        )?;
        Ok(ApplyWrite::Written {
            updated: local.is_some(),
        })
    }

    /// Land one pulled `task_artifact` row.
    ///
    /// THE PARENT RULE IS A PARK, not a refusal: `task_artifacts.task_id` names a card
    /// and the artifact's own key is meaningless without it. `created_at` IS written
    /// (the artifact's own age); `updated_at` drives the conflict comparison.
    pub fn apply_task_artifact(
        &self,
        cells: &[(String, serde_json::Value)],
        pulled_updated_at: i64,
    ) -> Result<ApplyWrite, DbError> {
        let task_id = text(cells, "task_id")?;
        let key = text(cells, "key")?;
        let markdown = text(cells, "markdown")?;
        let created_at = integer(cells, "created_at")?;
        let updated_at = integer(cells, "updated_at")?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        let exists: Option<i64> = guard
            .query_row(
                "SELECT 1 FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .ok();
        if exists.is_none() {
            return Ok(ApplyWrite::Parked);
        }
        let local: Option<i64> = guard
            .query_row(
                "SELECT updated_at FROM task_artifacts WHERE task_id = ?1 AND key = ?2",
                params![task_id, key],
                |row| row.get(0),
            )
            .ok();
        // THE RECORD ID AND NOT `<task_id>/<key>`: an artifact's record id is
        // `task_artifact ␁ <empty subject> ␁ <task_id> ␁ <key>`, and the slashed form
        // reads back through `split_record_id` as an UNKNOWN KIND — so a conflict marked
        // under it never went back out. Same helper the row's own writers mark with.
        let record_id =
            artifact_record_id(&task_id, &key).map_err(super::messages::lever_marker_error)?;
        if let Some(local_updated_at) = local {
            if pulled_updated_at < local_updated_at {
                return Ok(ApplyWrite::Conflict {
                    record_id,
                    local_updated_at,
                });
            }
        }
        guard.execute(
            "INSERT INTO task_artifacts (task_id, key, markdown, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(task_id, key) DO UPDATE SET
               markdown = excluded.markdown,
               updated_at = excluded.updated_at",
            params![task_id, key, markdown, created_at, updated_at],
        )?;
        Ok(ApplyWrite::Written {
            updated: local.is_some(),
        })
    }

    // ── the park ────────────────────────────────────────────────────────────────

    /// Park `payload` — the SEALED blob, base64, VERBATIM — against `record_id`,
    /// logging `reason`.
    ///
    /// ⚠ THE SEALED BLOB AND NEVER AN OPENED RECORD. Re-sealing would rebuild the AAD
    /// from a different `record_id` and store a row that authenticates under an id the
    /// server never saw, so the parked row would be undecryptable by the only reader
    /// that can read it. The blob is stored as the wire sent it and re-opened on the
    /// drain, when its parent may have arrived.
    ///
    /// ⚠ A RE-PARK OF A ROW THAT IS ALREADY PARKED ADDS **NOTHING** — not an attempt,
    /// not a new `parked_at`. The parent is still missing and nothing was learned, so
    /// the only thing a second park could change is the counter that decides when the
    /// row stops being re-opened, and moving it there would let a record whose parent
    /// arrives in ten cycles be silently retired at five. The FIRST park counts as its
    /// first attempt; every later one is a no-op on the count.
    ///
    /// `reason` is LOGGED, never stored: it is diagnostic text about a local row, and
    /// the table's columns are the record, its kind, the blob, when it landed and how
    /// many times it has been tried.
    pub fn park(
        &self,
        record_id: &str,
        kind: RecordKind,
        payload: &str,
        reason: &str,
    ) -> Result<(), DbError> {
        let spelled =
            serde_json::to_string(&kind).map_err(|_| DbError::Sqlite(unspellable(&kind)))?;
        debuglog::log(&format!(
            "lever: a record could not be applied yet and is parked as {} — {reason}",
            serde_json::to_string(&kind).unwrap_or_else(|_| "?".to_string())
        ));
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::park_on(&guard, record_id, &spelled, payload)
    }

    /// [`Self::park`] under a connection the caller holds.
    pub fn park_on(
        conn: &rusqlite::Connection,
        record_id: &str,
        spelled_kind: &str,
        payload: &str,
    ) -> Result<(), DbError> {
        conn.execute(
            "INSERT INTO lever_parked (record_id, kind, payload, parked_at, attempts)
             VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT(record_id) DO UPDATE SET
               kind = excluded.kind,
               payload = excluded.payload,
               parked_at = excluded.parked_at,
               -- ⚠ A DIFFERENT PAYLOAD IS SOMETHING LEARNED AND GETS A FRESH BUDGET. A
               -- same-revision replay writes the IDENTICAL payload back, and that stays
               -- the no-op the constant's rule names: `attempts` does not move. But a
               -- pull can also hand over a NEWER revision of the same record id, and
               -- keeping the stale count then meant a row already at the cap discarded
               -- its replacement unread on the next re-open. Reset to 1 — a park's own
               -- first attempt — exactly where the payload differs.
               attempts = CASE
                 WHEN lever_parked.payload = excluded.payload THEN lever_parked.attempts
                 ELSE 1
               END",
            params![record_id, spelled_kind, payload, now_ms()],
        )?;
        Ok(())
    }

    /// How many rows the park holds.
    pub fn parked_count(&self) -> Result<i64, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let count: i64 =
            guard.query_row("SELECT COUNT(*) FROM lever_parked", [], |row| row.get(0))?;
        Ok(count)
    }

    /// The park's rows, OLDEST PARK FIRST — `(record_id, kind, payload)`.
    ///
    /// THE ORDER IS THE DRAIN'S CONTRACT and it is the same reasoning as
    /// `take_dirty`'s: oldest first, with `record_id` as the tie-break so the order is
    /// total. The engine re-opens each row and hands the ones that open back through
    /// the same apply path, in this order, so a parent that landed late unblocks its
    /// children in the order they were parked.
    ///
    /// ⚠ THE ROW IS TAKEN WHETHER OR NOT IT IS AT THE CAP, and that is the second half
    /// of the no-destroy rule: the drain decides what to do with a row it can see, and a
    /// reader that filtered the retired ones out here would make "present but no longer
    /// re-opened" indistinguishable from "gone".
    pub fn take_parked(&self) -> Result<Vec<ParkedRow>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(
            "SELECT record_id, kind, payload FROM lever_parked
             ORDER BY parked_at ASC, record_id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let record_id = row.get::<_, String>(0)?;
                let spelled: String = row.get(1)?;
                let kind = serde_json::from_str::<RecordKind>(&spelled)
                    .map_err(|_| unparseable(&spelled))?;
                let payload = row.get::<_, String>(2)?;
                Ok((record_id, kind, payload))
            })?
            .collect::<Result<Vec<ParkedRow>, _>>()?;
        Ok(rows)
    }

    /// The `attempts` count for one parked row, or `None` when it is not parked.
    pub fn parked_attempts(&self, record_id: &str) -> Result<Option<i64>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT attempts FROM lever_parked WHERE record_id = ?1",
                params![record_id],
                |row| row.get::<_, i64>(0),
            )
            .ok();
        Ok(found)
    }

    /// Add ONE attempt to a parked row, WITHOUT re-parking its payload.
    ///
    /// THE DISTINCTION FROM [`Self::park`] is the whole point of the cap: a retry that
    /// failed must not reset `parked_at` (that would make the drain order churn) and
    /// must not rewrite the payload (it is the same blob), but it MUST move `attempts`,
    /// or a parent that never arrives is a permanent row and a permanent re-open cost
    /// per cycle.
    ///
    /// ⚠ ONE CALL PER RETRIEVAL AND NO MORE. The count is what retires a row from the
    /// drain's re-open set, so it moves where a re-open actually happened — never on a
    /// re-park of a row that is already parked, and never for a row a pull simply
    /// observed. [`Self::retire_parked_row`] is the verb that logs the retirement; this
    /// one only counts.
    pub fn bump_parked_attempts(&self, record_id: &str) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        guard.execute(
            "UPDATE lever_parked SET attempts = attempts + 1 WHERE record_id = ?1",
            params![record_id],
        )?;
        Ok(())
    }

    /// Is `record_id` at or past [`PARK_ATTEMPT_CAP`]?
    ///
    /// THE DRAIN'S QUESTION, answered by the table rather than by the caller's own
    /// arithmetic: the cap gates the RE-OPEN cost and never the row's existence, so a
    /// caller needs to know the threshold has been reached before it spends a re-open.
    /// A row that is not parked answers `false` — there is nothing to retire.
    pub fn parked_at_cap(&self, record_id: &str) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found = guard
            .query_row(
                "SELECT attempts FROM lever_parked WHERE record_id = ?1",
                params![record_id],
                |row| row.get::<_, i64>(0),
            )
            .ok();
        Ok(found.is_some_and(|attempts| attempts >= PARK_ATTEMPT_CAP))
    }

    /// LOG that `record_id` has reached [`PARK_ATTEMPT_CAP`] and will no longer be
    /// re-opened, and LEAVE THE ROW WHERE IT IS.
    ///
    /// ⚠ THE ROW IS A LOCAL ROW AND IT IS NOT THIS BUILD'S TO DESTROY. The old shape
    /// dropped it at the cap, and the drop was data loss on ordinary input: a `task`
    /// whose `stage_slug` names no row in `stages` is not corruption — `tasks.stage_slug`
    /// is `NOT NULL` with no foreign key — so a record the server parked once, four
    /// times, was deleted locally on the fifth, and the record it named was gone from
    /// this device with nothing on the far side saying so.
    ///
    /// THE RETIREMENT IS THEREFORE A COUNTER AND A SENTENCE, and the sentence is the
    /// only durable trace of it: the id, the count, and the reason a row can sit at the
    /// cap (its parent never arrived). Never the payload, which is ciphertext.
    pub fn retire_parked_row(&self, record_id: &str, attempts: i64) -> Result<(), DbError> {
        debuglog::log(&format!(
            "lever: parked record `{record_id}` reached {attempts} attempts and is no longer \
             re-opened each cycle — its parent never arrived; the row STAYS parked and the \
             record stays on the server, so a later cycle or a re-seed can still apply it"
        ));
        let _ = attempts;
        Ok(())
    }

    /// Drop `record_ids` from the park.
    ///
    /// ⚠ A CLEAR FAILURE KEEPS THE IDS, and it keeps them by being ONE statement: the
    /// outcomes are "all gone" and "none gone", never a partial clear. The engine
    /// clears a parked row only after its record has been APPLIED, so an error here
    /// means the row is applied locally and still parked — and the next drain re-applies
    /// it, which is idempotent (every writer is an UPSERT on the table's own key).
    pub fn clear_parked(&self, record_ids: &[&str]) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::clear_rows_on(&guard, "lever_parked", record_ids)
    }

    /// Drop rows from a lever queue table by primary key. ONE statement, so a
    /// failure loses none of the ids it was asked to clear.
    fn clear_rows_on(
        conn: &rusqlite::Connection,
        table: &str,
        record_ids: &[&str],
    ) -> Result<(), DbError> {
        if record_ids.is_empty() {
            return Ok(());
        }
        // `table` is a compile-time literal at every call site in this file; it is a
        // parameter to the statement text for the same reason `gate`'s table and column
        // are bound as parameters — a name that cannot be bound cannot be checked.
        let mut sql = format!("DELETE FROM {table} WHERE record_id IN (");
        for index in 0..record_ids.len() {
            if index > 0 {
                sql.push_str(", ");
            }
            sql.push('?');
        }
        sql.push(')');
        let bound: Vec<&dyn rusqlite::ToSql> = record_ids
            .iter()
            .map(|record| record as &dyn rusqlite::ToSql)
            .collect();
        conn.execute(&sql, bound.as_slice())?;
        Ok(())
    }

    /// Drop a row from the park by primary key — for the arms where the PARK ITSELF is
    /// what cannot stand, and never for a row that merely reached
    /// [`PARK_ATTEMPT_CAP`].
    ///
    /// ⚠ THE CAP IS NOT THIS VERB'S CALLER ANY MORE, and the reason is data loss: a row
    /// at the cap is a LOCAL row whose parent never arrived, and deleting it destroyed
    /// the row over a fact about the server's corpus. [`Self::retire_parked_row`] is the
    /// cap's answer — a logged sentence and a counter that stops the re-open. What this
    /// verb is still for is the three arms where the parked ROW is the thing that is
    /// broken rather than the record: a payload that is not base64, a blob that will not
    /// open, and a row the writer refuses on its own shape. In all three the row can
    /// never become applicable, so it holds the park's key and nothing else.
    pub fn drop_parked(&self, record_id: &str, attempts: i64) -> Result<(), DbError> {
        debuglog::log(&format!(
            "lever: parked record `{record_id}` was DROPPED after {attempts} attempt(s) because \
             the parked row itself can never become applicable (an unreadable payload, an \
             unopenable blob, or a shape its own writer refuses) — the record stays on the \
             server and a re-seed will bring it"
        ));
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::clear_rows_on(&guard, "lever_parked", &[record_id])
    }

    // ── the tombstone: a pulled record whose payload says the row is GONE ─────────

    /// Delete the local row a TOMBSTONE names, through its own table's own key.
    ///
    /// WHY THIS IS A SEVENTH VERB AND NOT A SEVENTH ARM OF THE SIX WRITERS ABOVE: the six
    /// take the row's CELLS and know their table's key because the cells carry it. A
    /// tombstone carries NO cells — `row` is `{"deleted": true}` and nothing else — so it
    /// has exactly one address, and that address is the record id the wire handed over.
    /// Parsing it here means the delete and the six writers share ONE spelling of ADR
    /// 0147 §2's table — the same parts list the live row's own marker was built from.
    ///
    /// ⚠ WHAT IT RETURNS, AND WHY THE DISTINCTION IS THE POINT. [`ApplyWrite::Deleted`]
    /// is for a delete this build ACTED ON, and it names the record id so the caller can
    /// keep it out of the set of records that landed — a tombstone that cleared the dirty
    /// row of a record it did not touch is how a delete gets silently undone. Everything
    /// else is a [`ApplyWrite::Rejected`] with the reason:
    ///
    /// - the id is not one of the six spellings — a bare kind prefix, or a prefix that is
    ///   not one of the six, which [`crate::lever::ids::split_record_id`] refuses;
    /// - the id's ARITY does not match its kind (a `task_artifact` id with one component
    ///   instead of two, say), which is a record id that names no row rather than a row
    ///   that is gone;
    /// - **the row is already gone**, which is the common case and is NOT an error: the
    ///   delete has nothing left to do, and saying so keeps it out of the `applied`
    ///   count without pretending it was refused.
    ///
    /// ⚠ THE CASCADE IS THE TABLE'S AND NOT THIS VERB'S: `messages` and
    /// `native_messages` carry `REFERENCES sessions(id) ON DELETE CASCADE` with the
    /// `foreign_keys` pragma live, so deleting a session takes its transcript with it —
    /// which is the same thing `delete_session` does explicitly, minus the belt.
    pub fn apply_tombstone(&self, record_id: &str) -> Result<ApplyWrite, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        Self::delete_tombstoned_on(&guard, record_id)
    }

    /// [`Self::apply_tombstone`] under a connection the caller ALREADY holds.
    ///
    /// ⚠ THE `*_ON` FORM EXISTS FOR THE LOCK, not for taste: `Db`'s connection mutex is
    /// NOT reentrant, so a drain that holds the guard and called the `&self` verb would
    /// DEADLOCK rather than delete a row.
    pub fn delete_tombstoned_on(
        conn: &rusqlite::Connection,
        record_id: &str,
    ) -> Result<ApplyWrite, DbError> {
        let parts = match crate::lever::ids::split_record_id(record_id) {
            Ok(parts) => parts,
            Err(error) => {
                return Ok(ApplyWrite::Rejected(format!(
                    "a tombstone arrived under a record id that is not one of the six ADR 0147 \
                     §2 spellings ({error}), so there is no row this build can name as \
                     deleted"
                )))
            }
        };
        // THE TABLE'S KEY, from the SAME parts the record id was built from — one
        // spelling of ADR 0147 §2's table for the delete and for the six writers' marks.
        // An id whose arity does not match its kind is a refusal that names the parts,
        // never an empty string that would match a row whose key column is legitimately
        // empty.
        let key = match tombstone_key(parts.kind, record_id, &parts.subject, &parts.components) {
            Ok(key) => key,
            Err(reason) => return Ok(ApplyWrite::Rejected(reason)),
        };
        // THE PRIOR `space_path`, captured BEFORE the delete runs: a
        // `WorkflowAction`/`WorkflowEdge` record id carries no `space_path` (its sole
        // component is the globally unique id), so the only place the Space survives is
        // the row itself — and the row is what the DELETE erases. The caller uses the
        // captured path to re-sync the Space's stage mirrors once the graph changed.
        // `Stage` and `Task` populate it from the record id's own parts instead.
        let prior_space: Option<String> = match parts.kind {
            RecordKind::WorkflowAction => conn
                .query_row(
                    "SELECT space_path FROM workflow_actions WHERE id = ?1",
                    params![parts.components.first().cloned().unwrap_or_default()],
                    |row| row.get(0),
                )
                .optional()?,
            RecordKind::WorkflowEdge => conn
                .query_row(
                    "SELECT space_path FROM workflow_edges WHERE id = ?1",
                    params![parts.components.first().cloned().unwrap_or_default()],
                    |row| row.get(0),
                )
                .optional()?,
            RecordKind::Stage => parts.components.first().cloned(),
            RecordKind::Task => Some(parts.subject.clone()),
            _ => None,
        };
        let deleted = delete_one(conn, &key.table, &key.where_sql, &key.values)?;
        match deleted {
            // THE DELETE LANDED, and the id says so: the caller keeps it out of the set
            // of records that landed, which is what stops a tombstone clearing the dirty
            // row of a record it never touched.
            1 => Ok(ApplyWrite::Deleted {
                record_id: record_id.to_string(),
                space_path: prior_space,
            }),
            0 => Ok(ApplyWrite::Rejected(
                "the row this tombstone names is already gone, so there was nothing to delete"
                    .to_string(),
            )),
            // MORE THAN ONE ROW IS IMPOSSIBLE ON A PRIMARY KEY, and the statement that
            // would prove it says so: every predicate below names a table's own key. A
            // second row means a key that stopped being a key, which is a schema fact
            // this build must not paper over by deleting a row nobody named.
            count => Ok(ApplyWrite::Rejected(format!(
                "the tombstone's predicate matched {count} rows, which a table's own key cannot \
                 do — refusing rather than deleting a row nobody named"
            ))),
        }
    }

    // ── the two probes the parent rule needs ────────────────────────────────────

    /// Does the record name a `sessions` row?
    fn session_exists(
        &self,
        cells: &[(String, serde_json::Value)],
        column: &str,
    ) -> Result<bool, DbError> {
        let session_id = text(cells, column)?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        let found: Option<i64> = guard
            .query_row(
                "SELECT 1 FROM sessions WHERE id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .ok();
        Ok(found.is_some())
    }
}

/// ONE KEY, AS ONE PREDICATE: which table a tombstone deletes from, the `WHERE` clause
/// that names its key, and the values those placeholders bind.
///
/// ⚠ THE VALUES COME OFF THE RECORD ID'S OWN PARTS, and the first spelling of this function
/// got that exactly backwards: it re-assembled a CELLS list out of the parts and handed it
/// to a cells reader, which looks cells up BY COLUMN NAME — so every kind answered a refusal
/// naming a column no record id has (`id`, `key`, `seq`), and a delete that could have landed
/// read as a record this build could not key. The parts ARE the values.
///
/// THE SIX ARMS ARE THE SIX TABLES' OWN KEYS, in ADR 0147 §2's order, and they are the SAME
/// key the live row was marked under — that identity is the whole claim, because a tombstone
/// that deleted under a key no row carries would report success and leave the row here.
fn tombstone_key(
    kind: RecordKind,
    record_id: &str,
    subject: &str,
    components: &[String],
) -> Result<ParkKey, String> {
    // `parts[0]` IS THE SUBJECT and the rest are the components, so the list below is the
    // id's own halves in order and no cell lookup is involved anywhere.
    let parts: Vec<&str> = std::iter::once(subject)
        .chain(components.iter().map(String::as_str))
        .collect();
    let table = match kind {
        RecordKind::Session => "sessions",
        RecordKind::Message => "messages",
        RecordKind::NativeMessage => "native_messages",
        RecordKind::Stage => "stages",
        RecordKind::Task => "tasks",
        RecordKind::TaskArtifact => "task_artifacts",
        RecordKind::WorkflowAction => "workflow_actions",
        RecordKind::WorkflowEdge => "workflow_edges",
    };
    let named = |index: usize| -> Result<String, String> {
        parts
            .get(index)
            .map(|part| (*part).to_string())
            .ok_or_else(|| {
                format!(
                    "the tombstone's record id `{record_id:?}` carries only {} part(s) — \
                     subject={subject:?}, components={components:?} — and this kind's key needs \
                     the part at index {index}",
                    parts.len(),
                    subject = subject,
                    components = components,
                )
            })
    };
    let (where_sql, values) = match kind {
        RecordKind::Session => ("id = ?1".to_string(), vec![named(1)?]),
        RecordKind::Message => {
            // ⚠ `parts[0]` IS THE SUBJECT AND THE SUBJECT OF A `message` IS ITS SESSION —
            // `CorpusRow::subject` reads `session_id` for this kind — so the predicate's
            // three values are `parts[0]`, `parts[1]` and `parts[2]`, and NOT indices 1..3.
            // The first spelling of this arm bound `named(1)`, `named(2)` and the tiebreak,
            // which put the message's KIND in the `session_id` slot and its KEY in the `kind`
            // slot: a predicate no row in the table can satisfy, because `messages.session_id`
            // holds a session id and `messages.kind` holds `'user'` / `'agent-text'`. Every
            // `message` delete therefore answered "the row is already gone" — a delete that
            // landed nowhere and reported the honest-looking refusal rather than a success,
            // which is precisely the failure mode this function's own doc warns about, seen
            // from the other side.
            //
            // ⚠ AND THE ARITY IS CHECKED RATHER THAN ASSUMED, because `split_record_id`
            // enforces no per-kind rule (its doc calls that a deliberate limit — the parts
            // carry no field naming the table). `parts.len() == 3` sent EVERY other length
            // down the NULL-keyed branch, so a five-part id built
            // `message_key IS NULL AND id = ?3` out of parts describing no such row. It
            // deleted nothing — `messages.id` is an INTEGER primary key, so binding text to
            // it matches no row — but that safety came from SQL's type affinity and not from
            // this function, and the same accident against a TEXT-affinity column would have
            // deleted a row nobody named. A key that cannot be built completely is a refusal.
            if !matches!(parts.len(), 3 | 4) {
                return Err(format!(
                    "the tombstone's record id `{record_id:?}` carries {} part(s), and a \
                     `message` id is THREE for a keyed row or FOUR for a NULL-keyed one — \
                     subject={subject:?}, components={components:?}",
                    parts.len(),
                    subject = subject,
                    components = components,
                ));
            }
            let keyed = parts.len() == 3;
            // A FOUR-part id's key slot is EMPTY BY DEFINITION — that empty part is what says
            // "this row has no key" — and its last part is the row's own INTEGER id. Binding
            // either to the wrong column is the phantom-row shape ADR 0150 exists to prevent,
            // so both are checked here rather than trusted.
            if !keyed && !parts[2].is_empty() {
                return Err(format!(
                    "the tombstone's record id `{record_id:?}` is FOUR parts with a NON-EMPTY \
                     key slot ({:?}), which is neither spelling a `message` id has — a keyed \
                     row carries its key in part 2 and a NULL-keyed one carries an empty part \
                     there",
                    parts[2],
                ));
            }
            if !keyed && parts[3].parse::<i64>().is_err() {
                return Err(format!(
                    "the tombstone's record id `{record_id:?}` names a NULL-keyed `message` \
                     whose tiebreak ({:?}) is not an integer, and `messages.id` is an INTEGER \
                     primary key",
                    parts[3],
                ));
            }
            let built = vec![
                named(0)?, // the subject IS the session id
                named(1)?, // the message's own kind
                named(if keyed { 2 } else { 3 })?,
            ];

            let where_sql = if keyed {
                "session_id = ?1 AND kind = ?2 AND message_key = ?3"
            } else {
                "session_id = ?1 AND kind = ?2 AND message_key IS NULL AND id = ?3"
            };
            (where_sql.to_string(), built)
        }
        // ⚠ THE INDICES ARE `named(0)` AND `named(1)`, NOT `named(1)` AND `named(2)`:
        // `parts[0]` IS THE SUBJECT and the subject of a `native_message` IS its
        // session id — so the predicate's two values are the subject (index 0) and the
        // seq (index 1). The first spelling of this arm bound `named(1)` and `named(2)`,
        // which put the seq in the `session_id` slot and read past the id's parts for
        // the second value: a `native_message` id is THREE parts (`[session, seq]`), so
        // `named(2)` answered a refusal naming a part the id does not carry, and every
        // `native_message` delete read as "this build cannot key the row" rather than a
        // delete that landed.
        RecordKind::NativeMessage => (
            "session_id = ?1 AND seq = ?2".to_string(),
            vec![named(0)?, named(1)?],
        ),
        // ⚠ THE SUBJECT IS PART OF THE KEY FOR A `task`, and that is not redundancy:
        // `tasks` is keyed by `id` ALONE, so naming the Space too is what makes a tombstone
        // for a card in Space A leave a card of the same id in Space B alone.
        RecordKind::Task => (
            "id = ?1 AND space_path = ?2".to_string(),
            vec![named(1)?, named(0)?],
        ),
        RecordKind::TaskArtifact => (
            "task_id = ?1 AND key = ?2".to_string(),
            vec![named(1)?, named(2)?],
        ),
        RecordKind::Stage => (
            "space_path = ?1 AND slug = ?2".to_string(),
            vec![named(1)?, named(2)?],
        ),
        RecordKind::WorkflowAction | RecordKind::WorkflowEdge => {
            ("id = ?1".to_string(), vec![named(1)?])
        }
    };
    Ok(ParkKey {
        table: table.to_string(),
        where_sql,
        values,
    })
}

/// One table, one `WHERE` clause and the values it binds — a tombstone's key as one
/// value, so the DELETE is ONE statement and the key is decided in one place.
struct ParkKey {
    /// The table the delete runs against, one of the six corpus tables.
    table: String,
    /// The predicate, with `?1…?n` placeholders in the order `values` binds them.
    where_sql: String,
    /// The bound values, in placeholder order.
    values: Vec<String>,
}

/// One DELETE, as one statement: `DELETE FROM <table> WHERE <predicate>`.
///
/// ⚠ `table` IS A PARAMETER OF THE STATEMENT TEXT AND NEVER OF THE BINDINGS, for the
/// same reason `clear_rows_on` spells its table that way and binds only ids: a NAME
/// cannot be bound, so the value that reaches it is a compile-time literal at every call
/// site — and it is, because [`Db::tombstone_key`] picks it from a `match` on
/// [`RecordKind`] and no caller supplies one.
fn delete_one(
    conn: &rusqlite::Connection,
    table: &str,
    where_sql: &str,
    values: &[String],
) -> Result<usize, DbError> {
    let sql = format!("DELETE FROM {table} WHERE {where_sql}");
    let bound: Vec<&dyn rusqlite::ToSql> = values
        .iter()
        .map(|value| value as &dyn rusqlite::ToSql)
        .collect();
    Ok(conn.execute(&sql, bound.as_slice())?)
}

/// One cell, as text — a refusal when the column is absent or is not text.
fn text(cells: &[(String, serde_json::Value)], name: &str) -> Result<String, DbError> {
    cell(cells, name)?
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| missing_cell(name, None))
}

/// One cell, as optional text — `None` for a NULL, a missing column or a non-text
/// value, because the three are the same fact from a writer's side: there is no
/// string here.
fn optional_text(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    cell(cells, name)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
}

/// One cell, as an integer — a refusal when the column is absent, NULL or not a
/// number.
fn integer(cells: &[(String, serde_json::Value)], name: &str) -> Result<i64, DbError> {
    let value = cell(cells, name)?;
    value
        .as_i64()
        .ok_or_else(|| missing_cell(name, Some("not an integer")))
}

/// One cell, as an optional integer — `None` for a NULL, which is a real state in
/// `sessions.ready`'s three meanings and must not collapse into `0`.
fn optional_integer(cells: &[(String, serde_json::Value)], name: &str) -> Option<i64> {
    cell(cells, name).ok().and_then(|value| value.as_i64())
}

/// One cell, as an optional REAL.
fn optional_f64(cells: &[(String, serde_json::Value)], name: &str) -> Option<f64> {
    cell(cells, name).ok().and_then(|value| value.as_f64())
}

/// One cell, as the TEXT its column stores.
///
/// ⚠ A `serde_json::Value::String` IS A SQL TEXT VALUE, and it lands as its own text —
/// NOT as `value.to_string()`, which is the JSON encoding of that text and therefore a
/// second layer of quoting: `"gamma,delta"` for a cell whose content is `gamma,delta`.
/// Every column this reads is TEXT on the local side (`tasks.tags` is comma-joined by
/// `Db::encode_tags`; `stages.next_slugs` / `next_outcomes`, `sessions.capabilities_json`
/// / `context_usage_json` / `todos_json` are JSON text whose readers parse the string), so
/// the wrapped form corrupts each of them: `parse_tags` splits `"gamma` and `delta"` and
/// puts quote marks in the user's tags, and `lenient_next_slugs` answers `None` for a JSON
/// string of a JSON array because that decoder shortens what it cannot parse.
///
/// Every OTHER JSON value keeps `to_string()`, and that is not an oversight: for a Number
/// or a Real it is the storage form, and for an Object or an Array it is the JSON text a
/// TEXT column would hold. `String` is the one variant whose JSON encoding is not its
/// content, which is why the rule is per-variant and not "encode everything".
fn raw(cells: &[(String, serde_json::Value)], name: &str) -> Option<String> {
    let value = cell(cells, name).ok()?;
    match value {
        serde_json::Value::Null => None,
        serde_json::Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

/// The cell by name, or a refusal naming the column.
fn cell<'c>(
    cells: &'c [(String, serde_json::Value)],
    name: &str,
) -> Result<&'c serde_json::Value, DbError> {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .map(|(_, value)| value)
        .ok_or_else(|| missing_cell(name, None))
}

/// A record's cell that a column this writer must have was not carrying, as a
/// [`DbError`].
///
/// THE CARRIER IS `DbError::Sqlite`, and that is this unit's own precedent rather
/// than a convenience: `advise.rs:499` converts a `DbError` with no `BoardError`
/// twin the same way, on the stated ground that `ToSqlConversionFailure` is the one
/// `rusqlite::Error` variant that holds an arbitrary boxed error. `DbError` stays
/// three-variant, so no `From` impl is added for it here. `extra` names the shape
/// that was wrong when the column was present but of another type.
fn missing_cell(name: &str, extra: Option<&'static str>) -> DbError {
    let shape = match extra {
        Some(extra) => format!(" ({extra})"),
        None => String::new(),
    };
    DbError::Sqlite(rusqlite::Error::ToSqlConversionFailure(Box::new(
        MissingCell(format!("{name}{shape}")),
    )))
}

/// A record's cell that a column this writer must have was not carrying.
#[derive(Debug, thiserror::Error)]
#[error("the pulled record carries no usable `{0}` cell")]
struct MissingCell(String);

/// A `kind` cell that held nothing, as a [`DbError`] — the same carrier and the same
/// precedent as `lever_dirty.rs`'s two.
fn unspellable(kind: &RecordKind) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(
        super::lever_dirty::RecordKindError::Unspellable(*kind),
    ))
}

/// A `kind` cell whose spelling no reader accepts, as a [`DbError`].
fn unparseable(spelled: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(
        super::lever_dirty::RecordKindError::Unparseable(spelled.to_string()),
    ))
}
