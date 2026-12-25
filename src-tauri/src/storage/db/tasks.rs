//! The **task write** subject of `db`: `get_task`, `create_task`, `edit_task`,
//! `move_task`, lifted verbatim out of the unit that was `storage/db.rs`
//! (ADR 0113).
//!
//! `create_task` is ADR 0090's rendezvous: the `MAX(number)` read and the `INSERT`
//! are two statements under ONE `conn.lock()`. `move_task` is where the Strict
//! workflow gate lives (ADR 0099) — the reason `delete_stage`'s relocation is a
//! bulk UPDATE and never a per-card `move_task`.

// WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule):
// every `.expect("db mutex poisoned")` below guards `Db`'s ONE shared
// `rusqlite::Connection` — a single, shared resource a panic mid-transaction
// can leave genuinely unusable — so these sites panic rather than recover.
// They moved here with the methods that hold them; the rule and the in-repo
// worked example (`record_messages_batch`) are documented on that method.

use rusqlite::{params, OptionalExtension};

use crate::lever::schema::RecordKind;
use archimedes_codes_harness::clock::now_ms;

use super::lever_dirty::{syncable_task_record_id, LeverMarker};

use super::archive::is_archive_slug;
use super::rows::{task_row_from, TaskRow, TASK_COLUMNS};
use super::seams::space_key;
use super::stages::{
    available_slugs, lenient_next_slugs, missing_stage, seed_default_stages, stage_slug_exists,
};
use super::{BoardError, Db, DbError, FieldPatch, MoveOutcome};

/// WHO is asking for a move, named for the **door** and not for a trust level.
///
/// D12's argument in one sentence: `Db::move_task` is where both doors converge
/// (`commands/tasks.rs` for a person's drag, `agent/host_tools/exec/board.rs` for a
/// model's call), and the file's own doc argues a gate belongs there for a
/// structural reason — *"the bypass is only free when the gate sits where the write
/// is."* An unconditional forward gate there refuses human drags too, which D11
/// forbids; a gate in `exec/board.rs` keeps humans free but reads the graph on a
/// SECOND lock, breaking the refuse-before-write atomicity every other check in this
/// method follows. The caller-kind argument is what keeps both, and it is the reason
/// this parameter exists rather than a boolean: a name that says which door rang is
/// not re-derivable from anything else the method is given.
///
/// WHY "door" AND NOT "trust". `Person` is not more trusted than `Model` in any
/// sense this gate reasons about — the model is the intended author of most moves
/// and its `mark_done` is the door this design WANTS it to use. The distinction is
/// which verb a caller reached, because the two verbs have different affordances: a
/// person drags a card with their own hand and is not the party a teaching sentence
/// is written for, while a model's `move_task` is the bypass D7 closes. Naming the
/// variants `Trusted`/`Untrusted` would invite a reader to widen the gate to
/// whichever one looks suspicious, and the answer for a human drag is not "more
/// checks later", it is "not this check, ever".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveAuthor {
    /// A person's drag, through the `move_task` IPC command. Unrestricted by the
    /// forward gate (D11) — a human may move a card anywhere the columns allow, and
    /// the Strict gate keeps refusing undeclared drags exactly as it does today.
    Person,
    /// A model's `move_task` Host tool. Refused before the write when the
    /// destination is forward-reachable ([`super::edges::forward_reachable`]), with
    /// the sentence that teaches it to call `mark_done` instead (D7/D9).
    Model,
}

impl Db {
    /// One card by its GLOBAL key (`tsk_<uuid>`); `Ok(None)` when absent — the
    /// `find_space` shape: a read of a deleted card is an answer, not an error.
    pub fn get_task(&self, task_id: &str) -> Result<Option<TaskRow>, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&format!(
            "SELECT {} FROM tasks WHERE id = ?1",
            TASK_COLUMNS.join(", ")
        ))?;
        let found = match stmt.query_row(params![task_id], task_row_from) {
            Ok(row) => Some(row),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(found)
    }

    /// Create a card, handing out the next per-Space `number`.
    ///
    /// THE LOAD-BEARING LOCK. The `MAX(number)` read and the `INSERT` are two
    /// statements and they run under ONE `conn.lock()` — ADR 0090's rendezvous.
    /// SQLite serialises the writes themselves, so the hazard the single guard
    /// closes is not a torn write but the two-statement interleave where two
    /// creates in the same tick both read the same `MAX` and both insert `#4`.
    /// `create_task_reads_and_inserts_under_one_lock` releases N threads off a
    /// `Barrier` and asserts N distinct numbers; with two locks it fails.
    ///
    /// - `stage_slug: None` → the Space's FIRST stage (by `sort_order`), which
    ///   is why this method seeds too (see `seed_default_stages`).
    /// - `number`: `COALESCE((SELECT MAX(number) …), 0) + 1` — floors at `0`, so
    ///   the first card is `#1`.
    /// - `sort_order`: `COALESCE((SELECT MAX(sort_order) …), -1) + 1` — this
    ///   file's bottom-join idiom, floors at `-1`, so the first card is position
    ///   `0`. THE TWO FLOORS DIFFER ON PURPOSE; see the numbering note below.
    ///
    /// THE TITLE RULE LIVES HERE, and it now holds on BOTH doors. `title` is run
    /// through [`crate::text::clean_title`] and a title that cleans to nothing is
    /// `EmptyTitle` — the SAME refusal the command layer's pre-flight makes, mapped
    /// variant-to-variant so both doors answer with one sentence. It used to live in
    /// `commands/tasks.rs` alone, which was safe while the IPC command was the only
    /// door; the crate seam's `TaskStore::create_task` (impl'd in `db/seams.rs`, which
    /// the split moved out of this file) is the second, it delegates straight
    /// here, and `tasks.title` is `TEXT NOT NULL` with no `CHECK` — so a model could
    /// write a card with no label that a human could not, and `TaskCard.tsx` renders
    /// `{task.title}` with no fallback. A rule with two doors belongs on the single
    /// path both pass through.
    ///
    /// What is stored is the CLEANED title, and it is cleaned exactly ONCE — here.
    /// Callers pass the raw string; see [`crate::text::clean_title`] for why a second
    /// clean is not a no-op (the trim runs before the quote strip, so cleaning twice
    /// quietly rewrites a person's title).
    pub fn create_task(
        &self,
        space_path: &str,
        title: &str,
        body: Option<&str>,
        stage_slug: Option<&str>,
    ) -> Result<TaskRow, BoardError> {
        // BEFORE the lock, exactly as `write_artifact`'s two pure refusals are: a
        // rejection touches no connection at all, so the "a rejection writes
        // NOTHING" rule holds for every door and not just the command's.
        let title = crate::text::clean_title(title, None).ok_or(BoardError::EmptyTitle)?;
        let mut guard = self.conn.lock().expect("db mutex poisoned");
        // Seed inside the SAME guard as the read and the insert: a card cannot
        // be created in a Space with no columns, and the seed must not take a
        // second lock that the number read could interleave with.
        seed_default_stages(&mut guard, space_path)?;

        // NUMBERING NOTE — read this before "correcting" the `0` below.
        //
        // `number` is a USER-VISIBLE LABEL: it is what a person says out loud
        // ("move T3 to doing"), and a card labelled `#0` reads as a bug. So this
        // bottom join floors at `0` and the first card of a Space is `#1`.
        //
        // That is a DELIBERATE deviation from the `sort_order` bottom-join idiom the
        // rest of `db` uses — `COALESCE((SELECT MAX(sort_order) …), -1) + 1`, spelled
        // in `spaces.rs`'s `upsert_space`, `sessions.rs`'s `record_session` and the
        // space backfill inside `Db::open` in `db/mod.rs` (the split moved all three
        // out of this file; this file's own `sort_order` join below keeps the same
        // idiom). That idiom floors
        // at `-1` so the first row lands at position `0`. `sort_order` is a
        // zero-based POSITION INDEX — the `-1` is precisely what makes "join at
        // the bottom" mean 0 — and the statement below keeps that idiom
        // untouched. One is a label, one is an index; they are not the same
        // quantity and a reviewer must not unify them. ADR 0090 records the
        // decision and
        // `create_task_sort_order_is_zero_based_where_number_is_one_based` pins it.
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
        let stage = match stage_slug {
            Some(slug) => {
                // An explicit slug is VALIDATED, not trusted: a card in a column
                // that does not exist is invisible on the board, and an
                // invisible card is the silent-green shape this repo keeps
                // documenting. The rejection names the valid slugs (ADR 0090).
                if !stage_slug_exists(&guard, space_path, slug)? {
                    return Err(missing_stage(&guard, space_path, slug));
                }
                slug.to_string()
            }
            None => guard
                .query_row(
                    "SELECT slug FROM stages WHERE space_path = ?1 \
                     ORDER BY sort_order ASC, slug ASC LIMIT 1",
                    params![space_path],
                    |row| row.get::<_, String>(0),
                )
                .ok()
                // UNREACHABLE in practice — `seed_default_stages` just ensured
                // at least five rows exist (the five defaults, or the Archive
                // fixture, or whatever the Space's owner arranged). Surfaced as
                // an error rather than unwrapped so
                // the "no card without a column" invariant stays total, without
                // widening `DbError` (which the crate seam forbids) to carry a
                // kanban-shaped case. `available_slugs` cannot realistically fail
                // here either, and its failure would only empty the message, so
                // `unwrap_or_default` is the honest degradation, not a swallowed
                // error: the `wanted`/`available` pair is diagnostic text.
                .ok_or_else(|| BoardError::MissingStage {
                    wanted: String::new(),
                    available: available_slugs(&guard, space_path).unwrap_or_default(),
                })?,
        };
        let id = format!("tsk_{}", uuid::Uuid::new_v4());
        let now = now_ms();
        guard.execute(
            "INSERT INTO tasks (id, space_path, number, title, body, spec_path, stage_slug, \
             sort_order, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?8)",
            params![id, space_path, number, &title, body, stage, sort_order, now],
        )?;
        // THE SYNC MARKER, and it is NOT a cache: `lever_dirty` is the queue the push
        // drains, so a card created here and never marked is a card no second device
        // ever hears about. Marked under the SAME guard as the insert, which is what
        // makes "the write landed and the marker did not" a state this verb cannot
        // leave behind — one connection, one lock, and a marker that failed fails the
        // write with it.
        // ⚠ AN OVER-LEVER'S-BOUND ID IS NOT A LOCAL FAILURE: a `space_path` nested
        // deep enough to overflow `RECORD_ID_MAX_BYTES` is ordinary data, and the
        // card SAVED — `syncable_task_record_id` logs the row as saved-but-unsynced
        // and the queue gets no marker for it (never an empty id; `mark_dirty_in`
        // refuses one). See the helper's doc for the mechanism.
        if let Some(record) = syncable_task_record_id(space_path, &id) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Task))?;
        }
        drop(guard);
        // Re-read rather than rebuild the struct from the arguments: the row
        // that comes back IS the row that is stored, so a DDL default can never
        // drift from what the caller sees. `get_task` takes its own lock — this
        // one is dropped first, so nothing is held across the call.
        self.get_task(&id)?.ok_or_else(|| {
            BoardError::MissingTask(format!("the row just inserted ({id}) vanished"))
        })
    }

    /// Patch a card's TEXT fields.
    ///
    /// Each field is a [`FieldPatch`]: [`FieldPatch::Keep`] leaves the stored value
    /// exactly as it is, [`FieldPatch::Set`] writes the given value, and
    /// [`FieldPatch::Clear`] writes NULL. The three states are the reason this verb
    /// does not take `Option<&str>` — under the old `COALESCE` statement `NULL` meant
    /// "leave it alone", so a card could never stop naming a spec file that `finish`
    /// deleted on ship (ADR 0100).
    ///
    /// `updated_at` is stamped unconditionally, as before: an all-`Keep` patch writes
    /// no column and still moves the clock. That is the old statement's behaviour
    /// carried over, not a regression — and it is why the `touched == 0` check below
    /// can only ever mean "no row matched `WHERE id`".
    ///
    /// THE TITLE RULE: the CLEAN and the EMPTY-REFUSAL are decided HERE, on the
    /// single path both doors pass through. A [`FieldPatch::Set`] title is run
    /// through [`crate::text::clean_title`] and one that cleans to nothing is
    /// `EmptyTitle`, refused BEFORE the statement; `Keep` and `Clear` are untouched
    /// (a `Keep` must never re-clean what is stored, and `Clear` is refused upstream).
    /// This mirrors [`Db::create_task`], and the two together are why the rule cannot
    /// be bypassed: `TaskCall::EditTask { title: Some("") }` was a fully expressible
    /// `FieldPatch::Set("")` and the `CASE` below writes `''` without complaint, so
    /// the model's door could blank a label a person had typed.
    ///
    /// The `Clear` refusal stays in the COMMAND layer, and that split is not an
    /// inconsistency. `tasks.title` is `NOT NULL`, so a card without a label is not
    /// a thing — but the seam maps `None → Keep` and this crate consumes the published
    /// `TaskCall` as a registry pin, so NO wire value a model can send expresses a
    /// `Clear` on title. That one refusal is genuinely about the WIRE — it refuses a
    /// state only the IPC body can reach, so `patch_title` is the layer that can see
    /// it. A `Clear` that slipped past would still surface SQLite's constraint as
    /// [`BoardError::Sqlite`]: defence-in-depth, not a hole to paper over here.
    ///
    /// Deliberately cannot touch `stage_slug` (that is `move_task`, which also
    /// runs the destination's `on_enter`), `number` (a label that is never
    /// renumbered), or `sort_order` (that is [`Db::reorder_tasks`] — spec §3's
    /// second drag verb, and a whole-slice write rather than a per-row patch, so
    /// a reorder stays atomic). The exclusion is about THIS verb's shape, not
    /// about position being unpersisted: within a column no HARNESS tool mirrors
    /// position (ADR 0075 — position is not evidence), but the human's drag is
    /// written and survives a restart.
    ///
    /// A missing row is `MissingTask`, not a silent `Ok`: this is a WRITE the
    /// caller believes succeeded.
    pub fn edit_task(
        &self,
        task_id: &str,
        title: FieldPatch<'_>,
        body: FieldPatch<'_>,
        spec_path: FieldPatch<'_>,
    ) -> Result<TaskRow, BoardError> {
        // THE TITLE CLEAN — before the lock, before the statement, exactly as
        // `create_task` and `write_artifact` do it, so a refused patch touches no
        // connection and the stored title is provably untouched.
        //
        // A `Set` only: `Keep` must not re-clean what is stored (that would rewrite
        // a title on an unrelated patch) and `Clear` is refused upstream. The cleaned
        // `String` is OWNED BY THIS FUNCTION so the `FieldPatch` below can borrow it
        // into `params!` — the bind needs a borrow that outlives the `execute`.
        let cleaned_title: Option<String> = match &title {
            FieldPatch::Set(raw) => {
                Some(crate::text::clean_title(raw, None).ok_or(BoardError::EmptyTitle)?)
            }
            _ => None,
        };
        // Rebuilt rather than mutated in place, and with no `unreachable!()` /
        // `expect()` anywhere: this runs inside `spawn_blocking`, where a panic is
        // the `JoinError` the router reports as `Io` — the exact failure the
        // `From<BoardError> for TaskStoreError` docblock refuses to introduce. A
        // non-`Set` patch therefore maps to the state it arrived as, by a match the
        // compiler checks and no runtime path can misreport.
        let title = match cleaned_title.as_deref() {
            Some(cleaned) => FieldPatch::Set(cleaned),
            None => match title {
                FieldPatch::Clear => FieldPatch::Clear,
                _ => FieldPatch::Keep,
            },
        };
        let guard = self.conn.lock().expect("db mutex poisoned");
        let touched = guard.execute(
            "UPDATE tasks SET \
               title     = CASE WHEN ?2 = 0 THEN title     WHEN ?2 = 1 THEN ?3  ELSE NULL END, \
               body      = CASE WHEN ?4 = 0 THEN body      WHEN ?4 = 1 THEN ?5  ELSE NULL END, \
               spec_path = CASE WHEN ?6 = 0 THEN spec_path WHEN ?6 = 1 THEN ?7  ELSE NULL END, \
               updated_at = ?8 \
             WHERE id = ?1",
            params![
                task_id,
                title.mode(),
                title.value(),
                body.mode(),
                body.value(),
                spec_path.mode(),
                spec_path.value(),
                now_ms(),
            ],
        )?;
        // THE SYNC MARKER (`updated_at` moved above, so the row is dirty whether or
        // not a column changed — an all-`Keep` patch still stamps the clock, and a
        // marker that waited for a changed column would miss exactly the edits a
        // caller makes to "touch" a card). Under the same guard, for the reason
        // `create_task`'s marker states.
        // ⚠ THE MARK IS TAKEN ONLY WHEN A ROW MATCHED, and the reason is this verb's own
        // single-reading argument one paragraph below: a marker read BEFORE the `touched`
        // check would answer `QueryReturnedNoRows` on a missing card and REPLACE
        // `BoardError::MissingTask` with a sqlite error — the discriminator the frontend
        // drops a card on. The check is after the write precisely because nothing the
        // statement binds can make the write fail, so the mark can be after it too.
        if touched > 0 {
            let space_path: String = guard.query_row(
                "SELECT space_path FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )?;
            // Same rule as `create_task`: an unnameable row saves and does not mark.
            if let Some(record) = syncable_task_record_id(&space_path, task_id) {
                Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Task))?;
            }
        }
        drop(guard);
        // The ONLY board write that refuses AFTER the write, and the reason is the
        // shape of the statement above: one fixed-arity UPDATE whose `CASE` arms
        // cannot fail, so `touched == 0` has exactly one reading — no row matched
        // `WHERE id`. Every other board write (`move_task`'s stage gate,
        // `create_task`'s number) checks first and writes nothing when it refuses;
        // this one is allowed to check after because nothing it can bind makes the
        // write itself fail.
        //
        // Which is also why an all-`Keep` patch, and a `Clear` on a column that is
        // already NULL, must NOT land here: SQLite counts an UPDATE that re-sets a
        // column to the value it already holds, so rowcount stays 1. Pinned by
        // `edit_task_clearing_an_already_null_column_is_not_reported_as_a_missing_task`.
        if touched == 0 {
            return Err(BoardError::MissingTask(task_id.to_string()));
        }
        self.get_task(task_id)?
            .ok_or_else(|| BoardError::MissingTask(task_id.to_string()))
    }

    /// Move a card to another column and report that column's `on_enter`.
    ///
    /// Reads `on_enter` AFTER the write, under the same lock — one read of the
    /// destination row, taken against the state the write landed in.
    ///
    /// The storage layer does NOT run the boost. `on_enter = 'compact'` needs
    /// `compact_session`, which needs the `SessionManager` — a command-layer
    /// object. Returning the value IS the seam (spec §5).
    ///
    /// Under `spaces.board_strict = 1` it ALSO refuses a move that is not an edge
    /// of the FROM stage's `next_slugs`, before writing (ADR 0099, spec §4.2).
    /// That check lives HERE rather than in the command layer for one structural
    /// reason: `delete_stage`'s bulk relocation must bypass it, `delete_stage` is a
    /// storage method, and a gate in the command layer would be out of its reach —
    /// the bypass is only free when the gate sits where the write is.
    ///
    /// `author` is the second gate's discriminator and the reason this verb's
    /// signature is not what it was: a MODEL's forward move (one the graph says is
    /// REACHABLE, not merely one it declares) is refused with the sentence that
    /// sends it to `mark_done` ([`BoardError::ForwardMoveRefused`], D7/D9), while a
    /// PERSON's drag is unrestricted by it (D11). Both gates run before the `UPDATE`
    /// and under the one guard, so a refusal writes nothing from either door. See
    /// [`MoveAuthor`] for why the discriminator is the door and not a trust level,
    /// and [`super::edges`] for the walk and its `NULL` fallback.
    pub fn move_task(
        &self,
        space_path: &str,
        task_id: &str,
        to_stage: &str,
        author: MoveAuthor,
    ) -> Result<MoveOutcome, BoardError> {
        let guard = self.conn.lock().expect("db mutex poisoned");
        let exists: Option<String> = guard
            .query_row(
                "SELECT space_path FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(stored_space) = exists else {
            return Err(BoardError::MissingTask(task_id.to_string()));
        };
        if !super::seams::space_paths_match(&stored_space, space_path) {
            // Task ids are global, but a move is Space-scoped. Do not let a
            // canonical-aware caller address a card in another Space; preserve
            // the existing wrong-namespace refusal before any stage write.
            return Err(missing_stage(&guard, space_path, to_stage));
        }
        // All board reads and writes for this move use the Task's stored key.
        // The requested path was already proven to name the same folder, so a
        // canonical linked path can move a legacy raw-spelled Task without
        // silently updating zero rows or changing namespaces.
        // The destination stage may have been created through the canonical
        // Space key while this Task retained a legacy raw path. Validate against
        // the equivalent stored stage key instead of requiring one SQL spelling.
        let stage_space = super::stages::stage_space_key(&guard, &stored_space, to_stage)?;
        let Some(stage_space) = stage_space else {
            return Err(missing_stage(&guard, &stored_space, to_stage));
        };
        let from_stage = guard.query_row(
            "SELECT stage_slug FROM tasks WHERE id = ?1",
            params![task_id],
            |row| row.get::<_, String>(0),
        )?;
        let from_stage_space = super::stages::stage_space_key(&guard, &stored_space, &from_stage)?
            .unwrap_or_else(|| stored_space.clone());
        let space_path = stored_space.as_str();
        // ADR 0099: the Strict-workflow gate, checked BEFORE the write so a
        // refused move writes nothing (the same refuse-before-write rule the
        // `stage_slug_exists` check above follows, under the same lock).
        //
        // Flag 0 — or no `spaces` row at all — means the check does not happen,
        // which is the entire compatibility story: an upgrade cannot change how an
        // existing board answers a drag.
        //
        // THE KEY IS `space_key(path)`, NOT the raw string, and that is not
        // cosmetic. `set_board_strict` (and `upsert_space`/`set_space_trusted`)
        // key `spaces` by the CANONICAL path with a raw fallback; `Db::board_strict`
        // reads with the same normalization. Read the flag by the raw string here
        // and the two disagree for any caller whose raw path is not its canonical
        // form (a symlink, a `..`, a trailing `/.`): the editor's Strict Switch
        // would show ON while drags are accepted, which is a workflow that binds
        // nothing while claiming to bind everything. Pinned by
        // `the_board_strict_read_and_the_move_gate_agree_on_a_non_canonical_path`.
        let strict_key = space_key(space_path).unwrap_or_else(|| space_path.to_string());
        let strict: i64 = guard
            .query_row(
                "SELECT board_strict FROM spaces WHERE path = ?1",
                params![strict_key],
                |row| row.get(0),
            )
            .unwrap_or(0);
        if strict == 1 {
            // The FROM stage, read under THIS lock. The command layer also reads
            // it (to feed the `compact` boost's handoff sentence) and that read is
            // a separate, earlier lock — fine for the same reason `create_task`'s
            // numbering invariant is unaffected by a read beside it: this one
            // decides a WRITE, so it must be inside it.
            let from_stage: String = guard.query_row(
                "SELECT stage_slug FROM tasks WHERE id = ?1",
                params![task_id],
                |row| row.get(0),
            )?;
            let allowed: Option<String> = guard.query_row(
                "SELECT next_slugs FROM stages WHERE space_path = ?1 AND slug = ?2",
                params![from_stage_space, from_stage],
                |row| row.get(0),
            )?;
            // NULL passes unconditionally: unconfigured is NOT forbidden
            // (ADR 0099 — the opposite reading would make every existing board
            // that opts in refuse every drag). A cell that is not a JSON array
            // leniently reads as NULL and therefore also passes.
            if let Some(json) = allowed {
                let edges: Vec<String> = lenient_next_slugs(Some(json)).unwrap_or_default();
                if !edges.iter().any(|edge| edge == to_stage) {
                    return Err(BoardError::StrictMoveRefused {
                        from: from_stage,
                        to: to_stage.to_string(),
                        // An explicit `[]` is a configured graph with no edges, so
                        // the sentence must say that rather than print nothing —
                        // an empty list reads like a bug, not like an answer.
                        allowed: if edges.is_empty() {
                            "(no outgoing transitions)".to_string()
                        } else {
                            edges.join(", ")
                        },
                    });
                }
            }
        }
        // D7: the forward gate, checked AFTER the Strict gate and BEFORE the write
        // — the same refuse-before-write rule every other check in this method
        // follows, under the SAME guard, which is the whole reason it lives here and
        // not in `exec/board.rs` (see [`MoveAuthor`]'s doc for the two-door
        // argument, and `agent/host_tools/exec/board.rs` for the door that passes
        // `Model`).
        //
        // `MoveAuthor::Person` skips it entirely (D11): the sentence this refusal
        // carries is a teaching text for a model, and a person who drags a card to
        // the next column is not the party it is written for. Nothing about a
        // person's drag becomes stricter on any path here — `board_strict` above is
        // untouched and still the only gate that binds a human.
        //
        // TWO GATES, TWO ANSWERS, and the order is not arbitrary. Strict asks "is
        // this a DECLARED edge" and a `NULL` origin is unconstrained, so it steps
        // aside; this asks "is the destination REACHABLE" and a `NULL` origin still
        // has the shape the column order implies (D15's fallback), so it fires on a
        // default board. Strict therefore passes and this refuses on exactly the
        // board a fresh install has, and `db/tests/tasks.rs` pins the two side by
        // side rather than leaving the reader to infer it from two doc comments.
        //
        // The FROM stage is read here rather than hoisted out of the Strict block
        // above, and that duplication of one `query_row` is deliberate: sharing it
        // would put this gate's read inside a `strict == 1` condition it does not
        // depend on, and the two gates' independence is the property the tests name.
        // A `query_row` on a primary key is not the cost worth bending that for.
        // An exhaustive `match` and NOT `matches!(author, Model)`, so a THIRD door
        // added later has to be classified here rather than defaulting silently into
        // whichever arm a wildcard would drop it in. Which door is gated is the
        // policy; a policy that a new variant bypasses by omission is the silent-green
        // shape this repo keeps documenting.
        match author {
            MoveAuthor::Person => {}
            MoveAuthor::Model => {
                // THE ARCHIVE IS REFUSED BEFORE THE WALK — and it is SECOND IN THE
                // CHAIN, not first: the `board_strict` gate above `match author` reads
                // the card's own row and may answer `StrictMoveRefused` first, and it
                // refuses too, so nothing lands either way.
                //
                // WHY IT IS NOT ENOUGH TO LET THE FORWARD GATE DO THIS. On the DEFAULT
                // board it does — the seed inserts the Archive at `MAX(sort_order) + 1`
                // and the `sort_order + 1` fallback walks into it, which is why every
                // archive test written against a seeded board was green. But the
                // fallback is per-row and never applies over a configured `Some(vec)`
                // (`db/edges.rs`), and `reorder_stages` writes any `sort_order` with no
                // Archive check (`db/stages.rs`), so a configured graph that does not
                // name the Archive, a `sort_order` hole left by a deleted column, or a
                // board dragged with the Archive first each leave it UNreachable — and
                // the walk says `false` and the write lands. The plan's claim is about
                // the DOOR, so it is enforced on the door and not on one board shape.
                //
                // THE FORCED REASON IS THE CASCADE, and it is why this cannot be fixed
                // one layer up. A card arriving here flags every Session linked to it
                // and closes the live ones, and that needs the `SessionManager` — which
                // `storage` cannot name — so the act lives in
                // `commands/tasks/archive_cascade.rs`, which this door does not reach:
                // `agent/host_tools/exec/board.rs` holds an `Arc<Db>` and nothing else.
                // A model-authored arrival would read `archived: true` off the derived
                // column with every linked Session still live.
                //
                // `is_archive_slug` and not a literal, so the Archive keeps its one
                // owner (`db/archive.rs`) — the same rule `advise.rs`'s `starts_nothing`
                // arm follows for the destination row it holds.
                if is_archive_slug(to_stage) {
                    return Err(BoardError::ArchiveMoveRefused {
                        task_id: task_id.to_string(),
                        to: to_stage.to_string(),
                    });
                }
                let from_stage: String = guard.query_row(
                    "SELECT stage_slug FROM tasks WHERE id = ?1",
                    params![task_id],
                    |row| row.get(0),
                )?;
                // Borrows the guard it is handed — the connection mutex is NOT
                // reentrant (ADR 0119 §2), so a `Db::list_stages` call from in here
                // would hang rather than answer. See `db/edges.rs`.
                if super::edges::forward_reachable(
                    &guard,
                    &from_stage_space,
                    &from_stage,
                    to_stage,
                )? {
                    return Err(BoardError::ForwardMoveRefused {
                        task_id: task_id.to_string(),
                        from: from_stage,
                        to: to_stage.to_string(),
                    });
                }
            }
        }
        let touched = guard.execute(
            "UPDATE tasks SET stage_slug = ?3, updated_at = ?4 WHERE id = ?1 AND space_path = ?2",
            params![task_id, space_path, to_stage, now_ms()],
        )?;
        // The card exists but lives in ANOTHER Space: `id` is global and
        // `space_path` is not a key, so this is a caller that addressed a card
        // in the wrong namespace. The `UPDATE` matched 0 rows, and reporting
        // that as a stage that does not exist in THIS Space is the honest
        // sentence — a silent `Ok` here would show the user a card that never
        // moved.
        if touched == 0 {
            return Err(missing_stage(&guard, space_path, to_stage));
        }
        // THE SYNC MARKER. A move is the edit a user notices most, and `updated_at`
        // moved with it — so the row is dirty and the queue has to know. Under the
        // same guard as the `UPDATE`, for the reason `create_task`'s marker states.
        // Same rule as `create_task`: an unnameable row saves and does not mark.
        if let Some(record) = syncable_task_record_id(space_path, task_id) {
            Db::mark_dirty_in(&guard, &LeverMarker::of(&record, RecordKind::Task))?;
        }
        let on_enter: String = guard.query_row(
            "SELECT on_enter FROM stages WHERE space_path = ?1 AND slug = ?2",
            params![stage_space, to_stage],
            |row| row.get(0),
        )?;
        // `archives` is the SECOND fact and it is a READ of the slug the write just
        // landed on, not a second query: `to_stage` was validated against this
        // Space's `stages` rows above (both the early `stage_slug_exists` guard and
        // the `touched == 0` arm below it), so naming the slug is naming a row that
        // exists. Storage reports and does not act — the cascade needs the
        // `SessionManager`, which `storage` cannot name — and `on_enter` beside it
        // stays the boost's discriminator. See [`MoveOutcome::archives`] for why the
        // two are independent facts rather than one.
        Ok(MoveOutcome {
            on_enter,
            archives: is_archive_slug(to_stage),
        })
    }

    /// EVERY column of every `tasks` row past `after_id`, paged — the Lever
    /// total-sync read for the `task` kind.
    ///
    /// ⚠ RAW COLUMNS, AND THIS IS THE ONE TABLE WHERE A STRUCT READ WOULD BE MORE
    /// THAN TIGHT: [`TASK_COLUMNS`] carries TWELVE entries of which the eleventh is
    /// the DERIVED `(stage_slug = 'archive') AS archived` expression, not a column at
    /// all. A read built on it would ship a value the receiving client cannot
    /// recompute the same way — the slug's spelling is ADR 0124's, and a derived
    /// column is a VIEW's business, not a row's — while a struct read in general says
    /// nothing at all about whether its fields cover the table. The table has ELEVEN
    /// columns (measured against the DDL, see [`TASK_RAW_COLUMNS`]); this read
    /// carries all eleven and names none of them twice.
    ///
    /// The exclusions are the two every read-all in this unit states: no `is_subagent`
    /// column lives on `tasks`, and `mail.db` is not in `archimedes.db` at all —
    /// MEASURED, there is no `mail_sidecar` and no `mail.db` code path in this repo
    /// (only the comments this feature adds, and one SCHEMA COMMENT citing lever's
    /// ADR 0132 for a table that does not live here), so the exclusion is a no-op
    /// today and a guard for later: lever's v1 defers it (card #37).
    ///
    /// Keyset on the TEXT primary key `id`: `after_id` is the last id seen, `ORDER BY
    /// id` walks the primary key's own order, and `limit` is clamped to
    /// [`super::lever_sync::clamp_page_rows`]. NO `space_path` filter and NO
    /// `archived` filter: a card in a Space the server has never seen still has to
    /// sync (its `space_path` is a machine-local absolute path, which is exactly why
    /// lever's design gives a Space a stable opaque key and remaps it at restore),
    /// and an archived card is a card whose stage the user chose.
    pub fn tasks_page_for_sync(
        &self,
        after_id: &str,
        limit: i64,
    ) -> Result<Vec<super::lever_sync::SyncRow<String>>, DbError> {
        let page = super::lever_sync::clamp_page_rows(limit);
        let sql = format!(
            "SELECT {} FROM tasks WHERE id > ?1 ORDER BY id ASC LIMIT ?2",
            TASK_RAW_COLUMNS.join(", ")
        );
        let guard = self.conn.lock().expect("db mutex poisoned");
        let mut stmt = guard.prepare(&sql)?;
        let rows = stmt.query_and_then(params![after_id, page], |row| {
            let id = row.get::<_, String>(0)?;
            let mut cells: Vec<(String, serde_json::Value)> =
                Vec::with_capacity(TASK_RAW_COLUMNS.len());
            for (index, name) in TASK_RAW_COLUMNS.iter().enumerate() {
                let value = super::lever_sync::cell(row, index)?;
                cells.push(((*name).to_string(), value));
            }
            Ok((id, cells))
        })?;
        rows.collect()
    }
}

/// The `tasks` table's ELEVEN columns IN DDL ORDER — every column of the table, and
/// NOT [`TASK_COLUMNS`], whose twelve entries include a DERIVED expression
/// (`(stage_slug = 'archive') AS archived`) that is not a column. See
/// [`Db::tasks_page_for_sync`] for the argument.
///
/// The count is a MEASUREMENT of the DDL in `db/mod.rs`, taken with the awk
/// one-liner that reads it, not a figure carried over from a plan: `tasks` grew
/// `tags` after the board tables arrived, and a plan figure for this table would be
/// stale on arrival.
pub(super) const TASK_RAW_COLUMNS: [&str; 11] = [
    "id",
    "space_path",
    "number",
    "title",
    "body",
    "spec_path",
    "stage_slug",
    "sort_order",
    "created_at",
    "updated_at",
    // LAST, and the one column whose encoding is a grammar of its own: ONE TEXT cell,
    // comma-joined in insertion order, NULL for a card with no tags (an EMPTY LIST is
    // NULL, never `""`). Synced as the raw cell — the parsed `Vec<String>` is
    // `TaskRow::tags`' wire form, and a reader that wants the parsed form parses it
    // (`db/tags.rs` owns the grammar).
    "tags",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// EVERY column the `tasks` table holds, paged — and the read is NOT built on
    /// [`TASK_COLUMNS`], whose twelfth entry is a DERIVED expression.
    ///
    /// The expected column set comes from `pragma_table_info` and not from the const,
    /// so the pin catches a const that agrees with the read while both omit a column
    /// (the shape the `sessions` pin records twice). The derived-`archived` argument is
    /// asserted directly: the read must NOT carry a name that is not a column.
    #[test]
    fn the_task_read_all_returns_every_column_and_no_derived_one() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("test.db");
        let db = Db::open(&path).expect("db opens");
        let space = "/board-space/sync";
        db.upsert_space(space, true).expect("upsert_space");
        let card = db
            .create_task(space, "First card", Some("body"), None)
            .expect("create_task");
        db.write_artifact(&card.id, "notes", "# notes")
            .expect("write_artifact");
        db.set_task_tags(&card.id, "alpha, beta")
            .expect("set_task_tags");

        let page = db.tasks_page_for_sync("", 10).expect("tasks_page_for_sync");
        assert_eq!(page.len(), 1, "one card, one row");
        assert_eq!(page[0].0, card.id, "the key is the stored task id");

        let probe = rusqlite::Connection::open(&path).unwrap();
        let mut stmt = probe
            .prepare("SELECT name FROM pragma_table_info('tasks')")
            .unwrap();
        let mut table_columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|name| name.unwrap())
            .collect();
        table_columns.sort();
        let mut read_columns: Vec<String> =
            page[0].1.iter().map(|(name, _)| name.clone()).collect();
        read_columns.sort();
        assert_eq!(
            read_columns, table_columns,
            "the read must carry EVERY column `tasks` holds — and NOTHING ELSE: a \
             derived expression like `(stage_slug = 'archive') AS archived` is a VIEW's \
             column, not a row's, and shipping it would send the receiving client a \
             value it cannot recompute the same way"
        );
        assert!(
            !read_columns.iter().any(|name| name == "archived"),
            "`archived` is DERIVED (`stage_slug = 'archive'`, ADR 0124) and is not a \
             column — the read must not carry it"
        );
        // The two cells whose shape a struct read would have decided for us.
        let cell = |name: &str| {
            page[0]
                .1
                .iter()
                .find(|(cell_name, _)| cell_name == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            cell("tags"),
            Some(serde_json::json!("alpha,beta")),
            "`tags` travels as the RAW comma-joined cell — the parsed `Vec<String>` is \
             the wire type's business, and `db/tags.rs` owns the grammar"
        );
        assert_eq!(
            cell("body"),
            Some(serde_json::json!("body")),
            "a nullable column that IS set reads as its value"
        );
        assert_eq!(
            cell("spec_path"),
            Some(serde_json::Value::Null),
            "a nullable column that is NOT set reads as NULL"
        );
    }

    /// Paged and bounded, on a TEXT keyset.
    #[test]
    fn the_task_read_all_is_paged_and_bounded() {
        let (_dir, db) = {
            let dir = tempfile::TempDir::new().unwrap();
            let db = Db::open(&dir.path().join("test.db")).unwrap();
            let space = "/board-space/sync";
            db.upsert_space(space, true).unwrap();
            for index in 0..3 {
                db.create_task(space, &format!("card {index}"), None, None)
                    .expect("create_task");
            }
            (dir, db)
        };
        let page = db.tasks_page_for_sync("", 2).expect("tasks_page_for_sync");
        assert_eq!(page.len(), 2, "one page, not the board");
        let tail = db
            .tasks_page_for_sync(&page[1].0, 10)
            .expect("tasks_page_for_sync");
        assert_eq!(tail.len(), 1, "the keyset resumes after the last id seen");
        assert!(
            db.tasks_page_for_sync(&tail[0].0, 10)
                .expect("tasks_page_for_sync")
                .is_empty(),
            "past the end the page is EMPTY"
        );
        assert_eq!(
            super::super::lever_sync::clamp_page_rows(-1),
            1,
            "`-1` is clamped, because SQLite reads `LIMIT -1` as \"no limit\""
        );
    }
}
