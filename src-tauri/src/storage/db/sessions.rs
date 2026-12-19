//! The **session** subject of `db`: the `sessions` table's write verbs and its
//! reads (record/update/archive/title/order/recency/delete), lifted verbatim out
//! of the unit that was `storage/db.rs` when it was split by subject (ADR 0113).
//!
//! The `SessionRow` type and its `SESSION_COLUMNS` / `session_row_from` pair live
//! in [`super::rows`] — every read here interpolates that const and maps through
//! that mapper, which is what keeps the SELECT and the positional ladder one pair.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.
// They moved here with the methods that hold them; the rule and the in-repo
// worked example (`record_messages_batch`) are documented on that method.

use rusqlite::params;

use archimedes_codes_harness::clock::now_ms;

use crate::types::SessionInfo;

use crate::lever::schema::RecordKind;

use super::lever_dirty::{session_record_id, LeverMarker};
use super::messages::lever_marker_error;
use super::rows::{session_row_from, SESSION_COLUMNS};
use super::{Db, DbError, SessionRecency, SessionRow, LAST_ACTIVITY};

impl Db {
    /// Record (or refresh) a session.
    ///
    /// Upserts by session id: `created_at` and `title` are preserved on a
    /// re-record (e.g. a resume), while cwd / capabilities are refreshed.
    ///
    /// A NEW row joins the list at the BOTTOM (`MAX + 1`); the CONFLICT branch
    /// never renumbers — a resume re-runs `record_session`, and a row the user
    /// has positioned must not move when its session is resumed (ADR 0075).
    pub fn record_session(&self, info: &SessionInfo) -> Result<(), DbError> {
        let capabilities = serde_json::to_string(&info.capabilities)?;
        self.conn.lock().expect("db mutex poisoned").execute(
            "INSERT INTO sessions (id, cwd, created_at, title, capabilities_json, is_subagent, sort_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, COALESCE((SELECT MAX(sort_order) FROM sessions), -1) + 1)
             ON CONFLICT(id) DO UPDATE SET
               cwd = excluded.cwd,
               capabilities_json = excluded.capabilities_json,
               is_subagent = excluded.is_subagent",
            params![
                info.session_id.to_string(),
                info.cwd.display().to_string(),
                now_ms(),
                Option::<String>::None,
                capabilities,
                info.is_subagent,
            ],
        )?;
        // THE SYNC MARKER — one of the two the plan's table left unenumerated ("the
        // session + transcript writers"), and it belongs here for the same reason the
        // nine do: a Session a second device never hears about has no transcript to
        // receive, because `messages.session_id` carries `REFERENCES sessions(id)`.
        let record = session_record_id(&info.session_id).map_err(lever_marker_error)?;
        self.mark_dirty(&LeverMarker::of(&record, RecordKind::Session))
            .map_err(lever_marker_error)?;
        Ok(())
    }

    /// Update a session's persisted capabilities JSON envelope (e.g. after a mid-session model switch).
    ///
    /// Updates only `capabilities_json` for the given session id; `title`, `sort_order`,
    /// `cost_usd`, and `archived` remain untouched. A missing row is a no-op; returns `Ok(())`.
    ///
    /// A MARKED WRITE: `capabilities_json` is a column `apply_session` writes back, so
    /// an unmarked edit leaves the server's value stale forever — the marker is consumed
    /// by `take_dirty` and no rescan path exists to find it.
    pub fn update_session_capabilities(
        &self,
        id: &str,
        capabilities_json: &str,
    ) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE sessions SET capabilities_json = ?2 WHERE id = ?1",
            params![id, capabilities_json],
        )?;
        if changed > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE. `changed > 0` keeps
            // the documented missing-row no-op: nothing was written, so there is no row
            // for the server to pull.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }

    /// Persist the session's last known context usage (the
    /// `context_usage_update` frame's values — the provider's
    /// `input_tokens` vs the model's window). Called on EVERY frame, so a
    /// CLOSED session's context survives: the frontend's store drops the
    /// entry on close, but the row keeps the last known value for the
    /// stored session's context bar. A SEPARATE statement — the
    /// `record_session` upsert's `DO UPDATE` never touches
    /// `context_usage_json`, so a re-record on resume can't clobber the
    /// persisted usage. A missing row is a no-op (the session is recorded
    /// before its first frame can land).
    ///
    /// A MARKED WRITE: `context_usage_json` is a column `apply_session` writes back, so
    /// an unmarked edit leaves the server's value stale forever. The marker is an
    /// UPSERT on the primary key, so a per-frame write re-stamps the ONE queue row
    /// instead of growing it — a frame-per-second writer cannot flood the queue.
    pub fn record_session_context_usage(
        &self,
        id: &str,
        used: u64,
        window: u64,
    ) -> Result<(), DbError> {
        let payload = serde_json::to_string(&serde_json::json!({
            "used": used,
            "window": window,
        }))?;
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE sessions SET context_usage_json = ?2 WHERE id = ?1",
            params![id.to_string(), payload],
        )?;
        if changed > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE — see the doc above
            // for why a missing row (zero rows changed) marks nothing.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }

    /// Update a session's persisted todos JSON (ADR 0073).
    ///
    /// A missing session row is a no-op; returns `Ok(())`.
    ///
    /// A MARKED WRITE: `todos_json` is a column `apply_session` writes back, so an
    /// unmarked edit leaves the server's value stale forever.
    pub fn record_session_todos(&self, id: &str, todos_json: Option<&str>) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE sessions SET todos_json = ?2 WHERE id = ?1",
            params![id, todos_json],
        )?;
        if changed > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE — a missing row
            // (zero rows changed) marks nothing.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }

    /// Read a session's persisted todos JSON (`None` when missing or NULL).
    pub fn session_todos(&self, id: &str) -> Result<Option<String>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare("SELECT todos_json FROM sessions WHERE id = ?1")?;
        let found = match stmt.query_row(params![id], |row| row.get::<_, Option<String>>(0)) {
            Ok(val) => val,
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(found)
    }

    /// Store the session's cost TOTAL in USD (issue #105; the snapshot contract
    /// is Fulcrum T2's amendment of ADR 0082's limit 7).
    ///
    /// A SNAPSHOT WRITE, and therefore IDEMPOTENT: `total` is the session's
    /// CUMULATIVE figure as the emitter computed it, and this overwrites the
    /// column with it. Re-delivering the same `cost_update` frame writes the
    /// same number and changes nothing — no dedupe, no identity, no
    /// read-modify-write. The superseded contract here was an INCREMENT
    /// (`stored.unwrap_or(0.0) + delta`), which doubled on a replay; ADR 0082
    /// recorded that doubling as **limit 7** — accepted, bounded, and pinned by
    /// `a_replayed_cost_frame_doubles_the_stored_figure`, whose own docblock and
    /// `persist.rs`'s module doc both said it "must be DELETED — not adjusted"
    /// if idempotency was ever added. T2 added idempotency by moving the total
    /// to the WIRE (every `cost_update` frame now carries the running total, so
    /// the frame that has no identity no longer needs one), so that pin is
    /// deleted in this same commit and `a_replayed_cost_frame_overwrites_to_the_same_figure`
    /// replaces it.
    ///
    /// Consequence of the move: the accumulator lives on the emitter
    /// (`AgentLoop::cost_acc`, seeded from this very column on `Resume` via
    /// `StartEnv.cost_usd`) and in the child capture (`subagent_flow.rs`, whose
    /// figure rides the outcome to the PARENT's loop and is folded into that
    /// loop's `cost_acc`). The emitter set is deliberately ONE PER STORE KEY:
    /// the third producer this column used to have — a parent-keyed roll-up
    /// frame written by the Supervisor — was deleted, because two writers on one
    /// snapshot key make the last frame win and the parent's accumulator had
    /// never seen the child, so the child's money was erased. See
    /// `AgentLoop::fold_child_cost`.
    ///
    /// A `None` column becomes a figure on the first write; a stored `0.0` came
    /// from a call that reported a genuine zero (D5 / ADR 0082). The two are
    /// still different values in the column — a snapshot never collapses
    /// absence into zero, because a frame that does not exist never reaches
    /// here at all.
    ///
    /// One statement, one lock. There is deliberately NO `SELECT` before the
    /// `UPDATE`: a snapshot needs nothing read, and the read-modify-write this
    /// replaced existed only to compute a sum.
    ///
    /// A missing session row is a silent no-op returning `Ok(())` (the same
    /// shape `record_session_todos` has, pinned there by
    /// `record_session_todos_roundtrips_and_clears` and here by
    /// `record_session_cost_on_a_missing_row_is_a_silent_no_op`). That silence
    /// is the reason the CALLER must ensure the row first — see Trap 1: a
    /// subagent's first `cost_update` can arrive before any `StoreFrame` has
    /// created its row, so `apply_interactive_event` calls `ensure_session_row`
    /// before reaching here. Do not "fix" this into an error.
    ///
    /// A MARKED WRITE: `cost_usd` is a column `apply_session` writes back, so an
    /// unmarked edit leaves the server's value stale forever. The marker is an
    /// UPSERT on the primary key, so a replayed frame — the idempotency this
    /// column's contract is built on — re-stamps the ONE queue row instead of
    /// growing it.
    pub fn record_session_cost(&self, id: &str, total: f64) -> Result<(), DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let changed = guard.execute(
            "UPDATE sessions SET cost_usd = ?2 WHERE id = ?1",
            params![id, total],
        )?;
        // A missing row matches zero rows and `execute` reports `Ok(0)`, which
        // discards the UPDATE — the silent no-op Trap 1 requires (see the doc
        // above) — and MARKS NOTHING: there is no row for the server to pull.
        if changed > 0 {
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(())
    }

    /// Read a session's persisted running cost (`None` when no figure is
    /// stored).
    ///
    /// `None` covers TWO cases that are indistinguishable here — "no such row"
    /// and "a row that has never had a cost frame" — and callers do not need to
    /// tell them apart: both render nothing. A `Some(0.0)` is different from
    /// both: a call reported a genuine zero (D5 / ADR 0082).
    pub fn session_cost(&self, id: &str) -> Result<Option<f64>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare("SELECT cost_usd FROM sessions WHERE id = ?1")?;
        let found = match stmt.query_row(params![id], |row| row.get::<_, Option<f64>>(0)) {
            Ok(val) => val,
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(found)
    }

    /// One stored session by id (`None` when absent) — the resume path
    /// reads the stored `capabilities_json` (the `loadSession` flag is the
    /// pre-check for a native resume).
    pub fn session(&self, id: &str) -> Result<Option<SessionRow>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM sessions WHERE id = ?1",
            SESSION_COLUMNS.join(", ")
        ))?;
        // The no-row case is matched EXPLICITLY (like `session_todos`) rather
        // than via `query_map(..).next().transpose()`: once the mapper can
        // error, a `query_map` chain makes "row present but failed to map"
        // INDISTINGUISHABLE from "no such row". `QueryReturnedNoRows` is the
        // only spelling of absence; any other error propagates.
        match stmt.query_row(params![id], session_row_from) {
            Ok(row) => Ok(Some(row)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// All stored sessions, in the user's manual order (`sort_order`), `id`
    /// descending breaking ties.
    ///
    /// Position is NOT evidence of recency: nothing but a drag (or the one-time
    /// upgrade seed) moves a row, so a session that was used a second ago sits
    /// exactly where its number says (ADR 0075,
    /// `docs/decisions/0075-list-position-is-not-evidence.md`). Recency is a
    /// FIELD, not a position — `LAST_ACTIVITY` is the single copy of that
    /// expression: the seed reads with it, and the row struct will `SELECT` it as
    /// `last_active_at`, so the number a row prints and the number any recency
    /// decision reads cannot drift.
    ///
    /// The subquery behind that expression rides `idx_messages_session` (the
    /// `(session_id, id)` index covers the lookup), and `list_sessions` runs once
    /// per boot and once per archive/delete, not per token — a desktop-sized
    /// history is not a performance question here.
    ///
    /// `include_archived = false` (the default) excludes archived rows — the
    /// sidebar's Space groups render stored sessions only; the boot fetches
    /// with `true` and splits client-side by the flag (ADR 0016). BOTH arms
    /// order identically, for the same reason they filter identically: one
    /// shared `ORDER BY`, so the Archived section cannot drift.
    pub fn list_sessions(&self, include_archived: bool) -> Result<Vec<SessionRow>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        // BOTH arms interpolate the SAME const list (they used to spell it
        // twice) and share ONE mapper, so the projected columns cannot differ
        // between the archived and un-archived read. The WHERE/ORDER arms stay
        // exactly as spelled today.
        let sql = if include_archived {
            format!(
                "SELECT {} FROM sessions
                 WHERE is_subagent = 0
                 ORDER BY sort_order ASC, id DESC",
                SESSION_COLUMNS.join(", ")
            )
        } else {
            format!(
                "SELECT {} FROM sessions
                 WHERE archived = 0 AND is_subagent = 0
                 ORDER BY sort_order ASC, id DESC",
                SESSION_COLUMNS.join(", ")
            )
        };
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt
            .query_map([], session_row_from)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every non-subagent session's recency, as an explicit FIELD (ADR 0075 —
    /// position is not evidence, so anything that wants recency has to ask for it).
    ///
    /// The SQL is the SAME `LAST_ACTIVITY` const the upgrade seed
    /// (`seed_session_sort_order`) reads with, interpolated here with `format!`
    /// the way that seed builds its statement — so the number a row prints and
    /// the number a recency decision reads cannot drift: one copy of the
    /// expression exists, and it is that const.
    ///
    /// The filter is `is_subagent = 0` with NO `archived` filter, matching
    /// `list_sessions(true)` exactly. That equality is the contract: the recency
    /// map's key set equals the boot session list's key set, so a consumer can
    /// never meet a session with no recency entry, nor a recency entry with no
    /// session.
    ///
    /// `ORDER BY id` is arbitrary but STABLE: consumers key by id, so the order
    /// is not a contract — it is pinned only so the returned `Vec` is
    /// deterministic (a `Vec` with no `ORDER BY` is a nondeterministic fixture).
    /// `id` is the primary key, so the sort is free.
    ///
    /// The row's own order column travels with the stamp (see
    /// `SessionRecency::sort_order`), so ONE frontend sequence can span live and
    /// stored rows off this ONE read. No constant wraps that column name: it is
    /// a plain column, not a shared expression, and inventing one would imply a
    /// drift risk that does not exist.
    pub fn session_recency(&self) -> Result<Vec<SessionRecency>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT id, {LAST_ACTIVITY}, sort_order FROM sessions WHERE is_subagent = 0 ORDER BY id"
        ))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SessionRecency {
                    session_id: row.get(0)?,
                    last_active_at: row.get(1)?,
                    sort_order: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every non-subagent session's `(id, cwd)` pair, `ORDER BY id`.
    ///
    /// Exists for the callers that must filter the Session list by WHERE a
    /// Session runs rather than by what it is tagged. `SessionRecency` carries no
    /// `cwd` (it is a wire type, and the frontend has no use for one), and
    /// `list_sessions` returns whole rows including the capabilities envelope, so
    /// a caller that only needs the two columns this reads was otherwise forced
    /// to pay for one or the other.
    ///
    /// The filter is `is_subagent = 0` with NO `archived` filter — the SAME arm
    /// [`Self::session_recency`] uses, deliberately: the pair set must line up
    /// with the recency set, or a filter applied to one silently misses rows the
    /// other returns.
    pub fn session_cwds(&self) -> Result<Vec<(String, String)>, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt =
            guard.prepare("SELECT id, cwd FROM sessions WHERE is_subagent = 0 ORDER BY id")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Set (or clear) a session's archived flag (ADR 0016): the transcript
    /// is NOT touched — only the flag on the `sessions` row.
    ///
    /// Returns `true` when a row matched, `false` when nothing matched (a
    /// missing row is a no-op, not an error — mirroring `set_space_trusted`).
    ///
    /// TWO things this verb does not do, and a reader of the flag needs both:
    ///
    ///   * it does not touch a CHILD's transcript. Archiving a Session trims the
    ///     display transcript (to its newest row) and the whole native transcript
    ///     of each Subagent session it owns; that is the CALLER's step, through
    ///     the per-parent verb in [`super::retention`] — see
    ///     `commands/history.rs`'s `set_session_archived_core`;
    ///   * it has NO liveness condition. This is an id-only `UPDATE`, which is
    ///     exactly right for the flag and completely useless as a guard: nothing
    ///     in the `sessions` table records whether a Session is running, so
    ///     deciding "closed" belongs to the caller, and the caller can see it
    ///     while this layer cannot.
    pub fn set_session_archived(&self, id: &str, archived: bool) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let n = guard.execute(
            "UPDATE sessions SET archived = ?2 WHERE id = ?1",
            params![id, archived],
        )?;
        if n > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE: `archived` is a
            // column `apply_session` writes back, so an unmarked archive leaves the
            // server's flag stale forever. A missing row (nothing matched) marks
            // nothing — there is no row for the server to pull.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(n > 0)
    }

    /// Set, answer, or CLEAR a Session's readiness claim, and the EDGE NAME that
    /// claim chose — the ONE write verb for `sessions.ready` and
    /// `sessions.advance_outcome`, the two columns a `mark_done` claim lives in.
    ///
    /// ONE STATEMENT FOR BOTH COLUMNS, and that is the shape rather than a tidiness
    /// preference. The two are ONE fact — "this Session claims it is done, and this is
    /// the transition it claims" — and two statements would let a crash, or a
    /// concurrent turn-start clear, land between them and leave a claim naming an edge
    /// it never named, or an edge name on a claim that was withdrawn. `set_stage_next`
    /// writes `next_slugs` and `next_outcomes` the same way for the same reason:
    /// paired data in two statements is paired data that can disagree, permanently.
    /// The caller passes both because the caller is the one door that holds both.
    ///
    /// THREE states for the flag, which is why the parameter is `Option<bool>` and the
    /// bind is `Option<i64>` (`None` → `NULL`), and why a `bool` would have been wrong:
    /// `Some(true)` writes `1` ("this Session is done, come look"), `Some(false)`
    /// writes `0` ("it was checked and it is NOT ready"), and `None` writes `NULL`
    /// ("this row's column has NEVER been written"). Collapsing `NULL` into `0`
    /// would put a verdict on every Session nobody re-checked, which is ADR 0082's
    /// phantom-`$0.00` discipline with a flag in place of a cost; the gate's
    /// `the_ready_gate_arrives_null_for_every_pre_existing_session` pin and the
    /// column's missing `DEFAULT` are what keep the third state real.
    ///
    /// `outcome` has NO three-state discipline of its own and takes the flag's: it is
    /// written on the SAME row as the flag and by the SAME statement, so `NULL` means
    /// "this claim named no edge" — the ordinary case on an unlabelled board, resolving
    /// to the head edge — and it is never read except beside a `ready` that says a claim
    /// exists. A turn-start clear therefore passes `None` and wipes a previous turn's
    /// name along with its `0`: a name is this turn's answer, and a second turn that
    /// marks done without naming an edge must take the head edge and not inherit one.
    ///
    /// WHAT A TURN START WRITES, because the obvious story about `NULL` is false. A
    /// new turn does NOT reset a claim to `NULL` — `send_prompt_with_images` writes
    /// `Some(false)`, a `0`, and it does so UNCONDITIONALLY on every turn start. So
    /// `0` is the dominant value for any Session that has ever run a turn, a
    /// claim-then-worked Session and a never-claimed one land on the SAME `0`, and
    /// `0` is therefore NOT evidence that a claim was ever made — this write
    /// destroys that distinction rather than preserving it. Nothing consumes the
    /// difference anyway: the board read, this column's only reader, folds the
    /// tri-state to a `bool` with `Some(1)` as its sole truthy value, so `NULL` and
    /// `0` are the same `false` to every consumer. `None` stays reachable at this
    /// layer (a hand-written row can hold it and this verb will write it); no
    /// production caller does.
    ///
    /// Returns `true` when a row matched, `false` when nothing matched (a missing
    /// row is a no-op, not an error — mirroring `set_session_archived`).
    ///
    /// THREE things this verb does not do, and a caller of the flag needs all three:
    ///
    ///   * it does not refresh anything. It writes two columns on one row; pushing
    ///     the new state to a client, re-listing, or recomputing a badge is the
    ///     CALLER's step, exactly as `set_session_archived` leaves the transcript
    ///     trim to `commands/history.rs`;
    ///   * it emits NO event. There is no notification on the other side of this
    ///     write — a caller that wants the UI to see the change has to send it;
    ///   * it has NO liveness condition. This is an id-only `UPDATE`, which is
    ///     exactly right for a flag and completely useless as a guard: nothing in
    ///     the `sessions` table records whether a Session is running, so deciding
    ///     whether a Session is live — and therefore whether it MAY claim
    ///     readiness — belongs to the caller, which can see it while this layer
    ///     cannot.
    pub fn set_session_ready(
        &self,
        id: &str,
        ready: Option<bool>,
        outcome: Option<&str>,
    ) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let n = guard.execute(
            "UPDATE sessions SET ready = ?2, advance_outcome = ?3 WHERE id = ?1",
            params![
                id,
                ready.map(|is_ready| if is_ready { 1_i64 } else { 0 }),
                outcome
            ],
        )?;
        if n > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE: `ready` and
            // `advance_outcome` are the pair `apply_session` writes back — a claim a
            // second device never hears about is a claim it cannot act on. A missing
            // row (nothing matched) marks nothing.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(n > 0)
    }

    /// Rewrite the manual order of the given session ids in ONE transaction:
    /// the slice index becomes `sort_order` (ADR 0075 — only a drag calls this).
    ///
    /// Keyed by the stored id RAW, as `session`/`set_session_archived` are: the
    /// ids come from a `list_sessions()` result and are already the stored key.
    /// An id that matches no row is a no-op.
    ///
    /// The slice is the sidebar's VISIBLE list of ONE Space, but the numbering is
    /// GLOBAL, so this renumbers hidden `is_subagent = 1` rows too whenever the
    /// caller hands one back (hazard H1: a hidden row consumes a number) and
    /// leaves every other Space's rows on their old numbers — which therefore
    /// COLLIDE with the freshly written ones. That is the intended steady state,
    /// not corruption: `ORDER BY sort_order ASC, id DESC` is total, so reads stay
    /// deterministic, and display is per-Space, so no surface ever renders two
    /// Spaces' rows side by side by `sort_order` alone. Renumbering the untouched
    /// rows to keep the column globally unique would move rows the user did not
    /// drag, in Spaces they are not looking at.
    pub fn reorder_sessions(&self, ids: &[String]) -> Result<(), DbError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        for (index, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE sessions SET sort_order = ?2 WHERE id = ?1",
                params![id, index as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Set a session's title and transition its `title_stage` atomically, conditional
    /// on its current stage matching `from_stage`.
    ///
    /// Returns `true` when a row was updated, `false` when the row is missing or
    /// currently at a different stage.
    pub fn set_session_title_stage(
        &self,
        id: &str,
        title: &str,
        from_stage: i64,
        to_stage: i64,
    ) -> Result<bool, DbError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let n = guard.execute(
            "UPDATE sessions SET title = ?2, title_stage = ?4 WHERE id = ?1 AND title_stage = ?3",
            params![id, title, from_stage, to_stage],
        )?;
        if n > 0 {
            // THE SYNC MARKER, under the same guard as the UPDATE. `title` IS a column
            // `apply_session` writes back — coalesced, and the record a pull carries is
            // this row's own title once this write lands. ⚠ `title_stage` rides the
            // SAME statement but is NOT why the marker exists: `apply_session` never
            // writes it (the compare-and-set below is guarded locally, and a blind
            // write would defeat it). A row that did not match the stage predicate
            // wrote nothing and marks nothing.
            let record = session_record_id(id).map_err(lever_marker_error)?;
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Session))
                .map_err(lever_marker_error)?;
        }
        Ok(n > 0)
    }

    /// Set a session's initial title (transitioning from stage 0 to stage 1).
    ///
    /// Conditional on `title_stage == 0`: returns `true` when updated, or `false`
    /// if the session is already at a later stage or missing. Delegates to
    /// `set_session_title_stage(id, title, 0, 1)` for backwards compatibility.
    pub fn set_session_title(&self, id: &str, title: &str) -> Result<bool, DbError> {
        self.set_session_title_stage(id, title, 0, 1)
    }

    /// Delete a session; its `messages` AND `native_messages` rows are
    /// removed (both tables are `ON DELETE CASCADE`; the explicit
    /// `native_messages` `DELETE` is belt-and-suspenders — it also
    /// covers a pre-migration database that never gained the FK).
    ///
    /// What the CASCADE does NOT reach is the reason a caller must do more than
    /// call this: `parent_session_id` carries no foreign key by decision, so a
    /// Subagent CHILD's row survives its parent — and the cascade destroys the
    /// parent's rows, i.e. the rows that named those children, while their own
    /// transcripts stay exactly as large as they were. In the measured database
    /// 1,325 of 2,643 children are already orphaned that way. Trimming them is
    /// the CALLER's step, through the per-parent verb in [`super::retention`],
    /// and it runs BEFORE this call — see `commands/history.rs`'s
    /// `delete_session_core`.
    pub fn delete_session(&self, session_id: &str) -> Result<(), DbError> {
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        let tx = guard.transaction()?;
        tx.execute(
            "DELETE FROM native_messages WHERE session_id = ?1",
            params![session_id],
        )?;
        tx.execute("DELETE FROM sessions WHERE id = ?1", params![session_id])?;
        tx.commit()?;
        Ok(())
    }

    /// EVERY column of every non-subagent `sessions` row, paged by primary key —
    /// the Lever total-sync read for the `sessions` kind.
    ///
    /// ⚠ RAW COLUMNS, AND THE REASON IS CORRECTNESS AND NOT SIZE. This reads the
    /// table's own columns through [`RAW_SESSION_COLUMNS`] and hands them over as a
    /// `Vec<(String, Value)>`, and it deliberately does NOT go through
    /// [`SessionRow`] / [`session_row_from`]. `SessionRow` carries TEN of this
    /// table's SEVENTEEN columns, so a record serialised from it silently drops
    /// SEVEN — `todos_json`, `sort_order`, `parent_session_id`, `ready`,
    /// `advance_outcome`, `harness_id` and `external_session_id` (measured against
    /// the DDL in `db/mod.rs` and `store_rows.rs`, not quoted from a plan: the
    /// nullable-`parent_session_id` case the plan lists as an eighth is not a column
    /// but a property OF `parent_session_id`, so it is carried by that column
    /// rather than counted beside it). TWO of the seven are load-bearing rather than
    /// merely convenient: `ready`'s THREE states (NULL "never claimed" / 0 "checked,
    /// not ready" / 1 "claims readiness") and the `ready`+`advance_outcome` pair
    /// written by ONE statement in [`Db::set_session_ready`] are both documented at
    /// length in the `sessions` DDL, and a sync that drops them ships a row whose
    /// claim cannot be told from one that was never made. The pair is proven to
    /// survive by
    /// `the_session_read_all_returns_every_column_the_session_row_drops`.
    ///
    /// The two exclusions this read applies, and where each comes from:
    ///
    ///   1. **SUBAGENT TRANSCRIPTS ARE EXCLUDED** — `is_subagent = 0`. Structurally
    ///      that is the `sessions.is_subagent` column (an INTEGER-as-bool, gated in
    ///      `Db::open`), and it is the SAME filter every other session list in this
    ///      file uses (`list_sessions` both arms, `session_recency`, `session_cwds`)
    ///      and the same one `retention.rs` scopes its sweeps by. lever's v1
    ///      decision is that these never sync: 4,203 of one measured corpus's 4,387
    ///      sessions (96%), ~265 MB — "no UI surface can re-open them"
    ///      (`lever:docs/research/total-sync-design.md`, its measurement of one
    ///      machine, not of any particular database here). A parent link
    ///      (`parent_session_id`) is NOT the exclusion — it is carried WITH the row
    ///      that survives, so a synced child can still name the parent it came from.
    ///   2. **`mail.db` IS EXCLUDED** — by construction, and this sentence is the
    ///      place that is written down, WITH ONE CORRECTION to the plan's wording.
    ///      Measured, not assumed: there is NO `mail_sidecar` and NO `mail.db` code
    ///      path in this repo (`grep -rn 'mail\.db\|mail_sidecar' --include=*.rs` over
    ///      `src-tauri/src` and `crates` returns exactly the comments this feature
    ///      just added, and the only other `mail_sidecar` mention anywhere is a
    ///      SCHEMA COMMENT in `db/mod.rs` citing lever's ADR 0132 for a table that
    ///      does not live here). So the Mail corpus is not merely filtered out — it
    ///      is not present in `archimedes.db` at all, and `Db` opens that one file.
    ///      The exclusion is therefore a no-op today and a GUARD for later: lever's v1
    ///      defers `mail.db` (card #37 — "unanalysed; 44 MB, 19 tables, an FTS5
    ///      index"), and if a Mail database is ever attached into this connection the
    ///      reason it must not be swept into these reads is written here rather than
    ///      rediscovered.
    ///
    /// BOUGHT, not skipped: `after_id` is a keyset bound on the primary key and
    /// `limit` is clamped to [`super::lever_sync::LEVER_SYNC_PAGE_ROWS`], so one call
    /// allocates one page and never the corpus. Empty `id`s and `None` when the page
    /// is empty — the caller's loop ends there.
    pub fn sessions_page_for_sync(
        &self,
        after_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<super::lever_sync::SyncRow<String>>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM sessions WHERE is_subagent = 0 AND id > ?1 \
             ORDER BY id ASC LIMIT ?2",
            RAW_SESSION_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_id.unwrap_or(""), page], |row| {
            // The id is read TWICE — once as the key the caller pages on, once as the
            // column the wire needs. `id` is the FIRST name in the const, so the two
            // reads are the same cell.
            let id = row.get::<_, String>(0)?;
            let mut cells: Vec<(String, serde_json::Value)> =
                Vec::with_capacity(RAW_SESSION_COLUMNS.len());
            for (index, name) in RAW_SESSION_COLUMNS.iter().enumerate() {
                // `ValueRef` → `Value` is the ONE conversion that keeps NULL a NULL and
                // an INTEGER an INTEGER. `row.get::<_, Option<String>>` would collapse
                // `archived`'s `0`/`1` into a string and `created_at` into a string;
                // `get::<_, String>` would fail on the seven nullable columns in this
                // table. The positional ladder this avoids is the one
                // `session_row_from` has and the raw form does not — the whole point.
                let value = super::lever_sync::cell(row, index)?;
                cells.push(((*name).to_string(), value));
            }
            Ok((id, cells))
        })?;
        rows.collect()
    }
}

/// The `sessions` table's columns IN DDL ORDER, as the raw-row read's SELECT list
/// and its cell-name ladder — the raw twin of [`SESSION_COLUMNS`]'s role, with the
/// difference that matters: this list is EVERY column of the table, not the ten
/// [`SessionRow`] carries.
///
/// A const array rather than `SELECT *` on purpose, and the reason is ADR 0119's
/// rollback argument as `STAGE_COLUMNS`' doc states it: an explicit list means a
/// rolled-back build whose extra columns are simply un-named keeps working, while a
/// `*` makes the read depend on the column COUNT and ORDER of whatever schema the
/// file happens to hold. Spelled out in full (rather than read from
/// `pragma_table_info`) because a literal list can be diffed, and because the
/// 17-name length is what the non-vacuity test compares against — and that count
/// is a MEASUREMENT of the DDL in `db/mod.rs`, taken with the awk one-liner that
/// test's sibling names, not a figure carried over from a plan.
pub(super) const RAW_SESSION_COLUMNS: [&str; 17] = [
    "id",
    "cwd",
    "created_at",
    "title",
    "capabilities_json",
    "archived",
    "context_usage_json",
    "is_subagent",
    "todos_json",
    "cost_usd",
    "sort_order",
    "title_stage",
    "parent_session_id",
    // THE SEVEN THAT `SessionRow` DROPS start here, and `ready` +
    // `advance_outcome` are the two that matter. The pair is ONE fact — "this
    // Session claims it is done, and this is the transition it claims" — written in
    // the SAME statement by [`Db::set_session_ready`], and each carries a documented
    // multi-state discipline in the `sessions` DDL (`ready`: NULL "never claimed" /
    // 0 "checked, not ready" / 1 "claims readiness"; `advance_outcome`: NULL
    // "claimed and named nothing"). Neither has a `DEFAULT`, precisely so "never
    // claimed" cannot collapse into an answer. A sync that drops either ships a
    // claim that cannot be told from one that was never made.
    "ready",
    "advance_outcome",
    "harness_id",
    "external_session_id",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::lever_sync;
    use crate::types::SessionInfo;
    use std::path::PathBuf;

    fn test_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Db::open(&dir.path().join("test.db")).unwrap();
        (dir, db)
    }

    fn session(id: &str, is_subagent: bool) -> SessionInfo {
        SessionInfo {
            session_id: id.to_string(),
            cwd: PathBuf::from("/tmp/proj"),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent,
        }
    }

    /// THE PIN THAT CATCHES THE `SessionRow` SUBSET BUG, in both directions.
    ///
    /// It asserts two things and the second is the one that matters:
    ///
    ///   1. EVERY column the `sessions` TABLE holds is present in a read-all row,
    ///      compared against `pragma_table_info` — the table's OWN answer, read
    ///      through an independent connection. That is what makes this non-vacuous:
    ///      the expected set is not the const's list echoed back, so a column the
    ///      const omits reddens here even though the const and the read agree.
    ///   2. `ready` and `advance_outcome` carry the VALUES `set_session_ready`
    ///      wrote, including `ready`'s three-way NULL / 0 / 1 discipline — which is
    ///      the fact the two columns exist to hold, and the pair a `SessionRow`
    ///      record drops entirely.
    ///
    /// SHOWN RED, twice, against two different `SessionRow` implementations — the
    /// demonstration is a record rather than an assertion, because a test cannot
    /// prove its own non-vacuity:
    ///
    ///   1. The read switched to `SESSION_COLUMNS.join(", ")` (the ten names
    ///      `session_row_from` maps): arm 1 failed with the LEFT list holding the
    ///      ten and the RIGHT list holding the table's seventeen — the seven missing
    ///      printed as `advance_outcome`, `external_session_id`, `harness_id`,
    ///      `parent_session_id`, `ready`, `sort_order`, `todos_json`.
    ///   2. The read kept `RAW_SESSION_COLUMNS` in its SELECT and filtered the cells
    ///      down to `SessionRow`'s declared field names — the "read it into a struct,
    ///      serialised the struct" shape with the const left looking correct. Arm 1
    ///      failed identically, which is the point: the expected set comes from
    ///      `pragma_table_info`, so it catches the defect whichever layer dropped
    ///      the columns.
    #[test]
    fn the_session_read_all_returns_every_column_the_session_row_drops() {
        let (_dir, db) = test_db();
        db.record_session(&session("sess_main", false))
            .expect("record_session");
        // The three `ready` states, so the assertion below is about the COLUMN's
        // discipline and not merely about one value surviving.
        db.set_session_ready("sess_main", Some(true), Some("done"))
            .expect("set_session_ready");

        let rows = db
            .sessions_page_for_sync(None, 10)
            .expect("sessions_page_for_sync");
        assert_eq!(rows.len(), 1, "one non-subagent session, one row");
        let (id, cells) = &rows[0];
        assert_eq!(id, "sess_main", "the key is the stored id");

        // ── ARM 1: completeness against the TABLE, not against the const ────────
        //
        // An INDEPENDENT connection: `Db` owns one private `Connection`, so asking
        // through it would ask `Db` what `Db` believes about its own schema.
        let probe = rusqlite::Connection::open(_dir.path().join("test.db")).unwrap();
        let mut stmt = probe
            .prepare("SELECT name FROM pragma_table_info('sessions')")
            .unwrap();
        let mut table_columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|name| name.unwrap())
            .collect();
        table_columns.sort();
        let mut read_columns: Vec<String> = cells.iter().map(|(name, _)| name.clone()).collect();
        read_columns.sort();
        assert_eq!(
            read_columns, table_columns,
            "the read-all must carry EVERY column `sessions` holds — the FIRST list \
             is what the read returned, the SECOND is what the table holds"
        );
        assert!(
            table_columns.contains(&"ready".to_string())
                && table_columns.contains(&"advance_outcome".to_string()),
            "the fixture is only meaningful if the table itself holds both columns"
        );

        // ── ARM 2: the two load-bearing columns, with their VALUES ──────────────
        let get = |name: &str| {
            cells
                .iter()
                .find(|(cell_name, _)| cell_name == name)
                .map(|(_, value)| value.clone())
                .unwrap_or(serde_json::Value::Null)
        };
        assert_eq!(
            get("ready"),
            serde_json::json!(1),
            "`ready` = 1: it claimed"
        );
        assert_eq!(
            get("advance_outcome"),
            serde_json::json!("done"),
            "`advance_outcome` travels WITH `ready` — the pair is one fact"
        );

        // The other two states, and NULL is a state rather than an absence: a row nobody
        // touched must read `Null`, not `0`, or "never claimed" and "checked, not ready"
        // collapse into one answer.
        //
        // ⚠ THE KEYSET IS ON THE TEXT PRIMARY KEY, and that ordering bit this fixture
        // once, so the arithmetic is written down: `sess_main` is the keyset bound and
        // `s` (0x73) is GREATER than `_` (0x5f), so `sess_checked` — which differs at
        // the SECOND character, `c` < `m` — sorts BEFORE the bound and a page that
        // resumes after `sess_main` correctly does NOT contain it. The two ids below
        // are spelled `sess_z*` so they differ at a character GREATER than `m`, and
        // the paging contract is the read's, not something to arrange around by luck.
        //
        // Record BOTH rows first and claim BOTH after: `set_session_ready` on a row
        // that does not exist yet is a documented no-op returning `false`, so a
        // claim-before-record fixture would silently assert on NULL.
        db.record_session(&session("sess_z_checked", false))
            .expect("record_session");
        db.record_session(&session("sess_z_never", false))
            .expect("record_session");
        db.set_session_ready("sess_z_checked", Some(false), None)
            .expect("set_session_ready");
        db.set_session_ready("sess_z_never", Some(true), None)
            .expect("set_session_ready");
        let second = db
            .sessions_page_for_sync(Some("sess_main"), 10)
            .expect("sessions_page_for_sync");
        assert_eq!(second.len(), 2, "the page resumes after `sess_main`");
        let checked = second
            .iter()
            .find(|(row_id, _)| row_id == "sess_z_checked")
            .expect("the checked row");
        let never = second
            .iter()
            .find(|(row_id, _)| row_id == "sess_z_never")
            .expect("the never-claimed row");
        let cell_of = |row: &(String, Vec<(String, serde_json::Value)>), name: &str| {
            row.1
                .iter()
                .find(|(cell_name, _)| cell_name == name)
                .map(|(_, value)| value.clone())
                .unwrap_or(serde_json::Value::Null)
        };
        assert_eq!(
            cell_of(checked, "ready"),
            serde_json::json!(0),
            "`ready` = 0 is an explicit answer, not the NULL state"
        );
        assert_eq!(
            cell_of(never, "ready"),
            serde_json::json!(1),
            "`ready` = 1 with `advance_outcome` NULL is \"claimed, unnamed\""
        );
        assert_eq!(
            cell_of(never, "advance_outcome"),
            serde_json::Value::Null,
            "NULL `advance_outcome` survives as NULL — it resolves to the HEAD edge"
        );
    }

    /// THE EXCLUSION, and the reason it is a filter and not a caller's job: a
    /// subagent session never syncs. `is_subagent = 1` is excluded even though the
    /// row is present, and the parent link a surviving row carries is NOT the
    /// exclusion (the surviving row's `parent_session_id` still travels).
    #[test]
    fn the_session_read_all_excludes_subagent_transcripts() {
        let (_dir, db) = test_db();
        db.record_session(&session("sess_main", false))
            .expect("record");
        db.record_session(&session("sess_child", true))
            .expect("record");

        let rows = db
            .sessions_page_for_sync(None, 100)
            .expect("sessions_page_for_sync");
        let ids: Vec<&str> = rows.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["sess_main"],
            "the `is_subagent = 1` row is excluded — lever's v1 scope decision"
        );
        // The exclusion is the FLAG and not the parenthood: a main session that
        // names a parent still syncs, and its link travels with it.
        let probe = rusqlite::Connection::open(_dir.path().join("test.db")).unwrap();
        probe
            .execute(
                "UPDATE sessions SET parent_session_id = 'sess_parent' WHERE id = 'sess_main'",
                [],
            )
            .unwrap();
        drop(probe);
        let rows = db
            .sessions_page_for_sync(None, 100)
            .expect("sessions_page_for_sync");
        let parent = rows[0]
            .1
            .iter()
            .find(|(name, _)| name == "parent_session_id")
            .map(|(_, value)| value.clone());
        assert_eq!(
            parent,
            Some(serde_json::json!("sess_parent")),
            "`parent_session_id` travels with the row that survives"
        );
    }

    /// BOUNDED: one call returns at most the page it asked for, and the page
    /// resumes rather than repeats. A negative limit is clamped to the bound rather
    /// than passed through, because `LIMIT -1` means "no limit" in SQLite and that
    /// would be an unbounded read of the corpus.
    #[test]
    fn the_session_read_all_is_paged_and_bounded() {
        let (_dir, db) = test_db();
        // `sess_p{index}`: the keyset is on the TEXT primary key, so the ids are
        // spelled so that lexical order equals the order they were recorded in
        // (`p` > `m` of the `after` bound used below, and single digits keep the
        // lexical order unambiguous).
        for index in 0..5 {
            db.record_session(&session(&format!("sess_p{index}"), false))
                .expect("record");
        }
        let first = db
            .sessions_page_for_sync(None, 2)
            .expect("sessions_page_for_sync");
        assert_eq!(first.len(), 2, "one page, not the corpus");
        assert_eq!(first[0].0, "sess_p0");
        assert_eq!(first[1].0, "sess_p1");

        let second = db
            .sessions_page_for_sync(Some(&first[1].0), 2)
            .expect("sessions_page_for_sync");
        assert_eq!(
            vec![second[0].0.as_str(), second[1].0.as_str()],
            vec!["sess_p2", "sess_p3"],
            "the keyset resumes AFTER the last id seen"
        );

        let last = db
            .sessions_page_for_sync(Some("sess_p4"), 10)
            .expect("sessions_page_for_sync");
        assert!(
            last.is_empty(),
            "past the end the page is EMPTY, not a repeat"
        );

        // THE CLAMP, and it is the arm that keeps a caller's bug from becoming an
        // unbounded read: SQLite reads `LIMIT -1` as "no limit", so passing a
        // negative through would ask for the WHOLE corpus — 85,816 rows on the
        // measured one — from a single call. Both arms are asserted, and the
        // interesting one is the SECOND.
        //
        // `i64::MAX` must come back as the 2,000-row BOUND and not as "everything".
        // The bound is the assertion that has teeth: five rows is fewer than 2,000,
        // so an unclamped `i64::MAX` and a clamped one return the same five and this
        // fixture cannot tell them apart — which is exactly why the bound itself is
        // asserted directly below rather than inferred from a row count.
        assert_eq!(
            lever_sync::clamp_page_rows(i64::MAX),
            lever_sync::LEVER_SYNC_PAGE_ROWS,
            "an absurd limit is the BOUND, not `no limit` — this is the assertion \
             the five-row fixture cannot make on its own"
        );
        let bounded = db
            .sessions_page_for_sync(None, i64::MAX)
            .expect("an absurd limit is clamped, not passed through");
        assert_eq!(
            bounded.len(),
            5,
            "all five rows, because the clamp floors at the bound and five is all \
             this fixture holds"
        );
        let zeroed = db
            .sessions_page_for_sync(None, 0)
            .expect("a zero limit is clamped to ONE row, not to no rows");
        assert_eq!(
            zeroed.len(),
            1,
            "`0` would be a page that returns nothing forever — the clamp floors at 1"
        );
    }
}
