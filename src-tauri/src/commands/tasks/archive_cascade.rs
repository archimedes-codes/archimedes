//! The **Archive cascade**: a card that arrives in the Archive flags every **Session**
//! linked to it, and the live ones are then closed (ADR 0124, on ADR 0016's mechanism).
//!
//! WHY THIS LIVES ABOVE `storage` AT ALL. `Db::move_task` answers `archives` and
//! `Db::delete_stage` answers the ids it relocated, and neither does anything with them,
//! because running the cascade needs the `SessionManager` — and `storage` never names
//! `crate::agent` (`db/advise.rs`'s header records that edge as measured, and
//! [`crate::storage::MoveOutcome::archives`] names it as the reason the fact is data
//! rather than an act). This module is the other half of that split: the fact arrives
//! from storage, the act happens here.
//!
//! THE ACT REUSES ADR 0016'S EXISTING MECHANISM, IN ITS EXISTING ORDER — set
//! `sessions.archived`, then close the live ones. It is the same call
//! [`set_session_archived_core`] makes for a sidebar Archive click, reached through that
//! same `pub(crate)` function rather than a second spelling of the flag write, the flush
//! and the child prune. `SessionManager::close_session` then answers `UnknownSession`
//! for a Session that is stored rather than live, which is exactly why the close is
//! best-effort and the flag is not.
//!
//! THE LOCK RULE, STATED IN AS MANY WORDS BECAUSE THE FAILURE IS A HANG AND NOT AN
//! `Err`: the SQLite connection mutex is NOT reentrant, so calling any `&self` `Db` verb
//! while a storage guard is held **hangs** — it does not return an error, and a hang in
//! the command layer reads as a frozen window rather than as a bug. Every `Db` verb in
//! this module therefore runs AFTER the move's or the delete's `spawn_blocking` has
//! returned, because that is when the guard that verb's own write held is already
//! dropped. Nothing here holds a guard: each function takes `&Db` / `&BatchingPersistence`
//! and calls `&self` verbs at the top level, so each takes the lock and releases it on its
//! own. [`archive_relocated_cards`]' per-card link read is on a `spawn_blocking` of its
//! own for the same reason — the delete's lock is long gone by then, and a read written
//! *inside* the delete's closure would be the hang.
//!
//! THE THREE DOORS AN ARCHIVE MOVE CAN ARRIVE ON, and only two of them are here:
//!
//!   * [`move_task`](super::move_task) — a person's drag, and the auto-chain, which moves
//!     through `store/taskMove.ts` to this same command;
//!   * [`delete_stage`](super::delete_stage) — the bulk relocation into the Archive, which
//!     cascades for every card the one `UPDATE` moved;
//!   * the model's `move_task` **host tool**, which cannot receive an archive move at all,
//!     so `agent/host_tools/` needed no change: `Db::move_task`'s `MoveAuthor::Model` arm
//!     tests `is_archive_slug(to_stage)` before the reachability walk and answers
//!     `ArchiveMoveRefused` (`storage/db/tasks.rs`, `storage/db/mod.rs`). It is SECOND in
//!     that chain, not first: the `board_strict` gate above the `match` on the author reads
//!     the card's row and may answer `StrictMoveRefused` first on a strict Space, and it
//!     refuses too, so nothing lands either way. It is refused because the act needs
//!     the `SessionManager` this module has and `host_tools::run` does not: that tool's
//!     `run(db, …)` holds an `Arc<Db>` and no `SessionManager`, which is the same boundary
//!     this module sits on the other side of. Note the refusal is a fact about the DOOR and
//!     not about the graph — the Archive is NOT downstream of `done` by construction (the
//!     seed merely inserts it at `MAX(sort_order) + 1`, `reorder_stages` writes any
//!     `sort_order` it is handed, and `forward_reachable`'s `sort_order + 1` fallback never
//!     applies over a configured `next_slugs`), so the forward gate D7/D8 refuses would
//!     not have covered it on every board shape. ADR 0124's amendment records the
//!     correction.

use std::sync::Arc;

use crate::agent::worker::manager::WorkerManager;
use crate::agent::{debuglog, SessionManager};
use crate::commands::history::set_session_archived_core;
use crate::storage::{BatchingPersistence, Db, TaskSessionRow};

/// Flag every linked Session archived, and answer with the ids that were LIVE and so
/// still need closing. The close is the CALLER's async half, because `close_session` is
/// `async` and this runs on a `spawn_blocking` thread.
///
/// ONE CALL PER LINK, in the order the links were handed over — which for both doors is
/// `Db::task_sessions`' oldest-link-first. Reusing [`set_session_archived_core`] rather
/// than writing the `UPDATE` here is the point: that function owns the flag, the
/// conditional batch flush and the conditional child-transcript prune, together with the
/// `!is_live` guard that keeps a mid-turn child's transcript from being trimmed and
/// re-appended out of order (ADR 0016). A second spelling of the flag would be a second
/// owner of that guard, and the failure it prevents is silent.
///
/// `is_live` is the caller's answer to "is this Session running right now?" — in
/// production the `WorkerManager`'s registry view, passed explicitly here for the same
/// reason `commands/history/tests/triggers.rs` passes it: it is the one input this core
/// cannot compute for itself, and the tests need to name a live Session without owning a
/// Worker.
///
/// NEVER an error, and that is a decision rather than a shortcut. Three layers swallow
/// into the debug log below: `set_session_archived_core` already swallows its flush and
/// its prune; its `Err` is the flag write alone, and one bad link must not abandon the
/// rest of the card's Sessions — the ADR 0016 asymmetry ("the close is best-effort; the
/// flag is not") argues about one Session, and a card with five links is the same
/// argument five times. A failure is logged with the id in it, because a support log is
/// grepped by id.
///
/// The `bool` (`did a row match?`) is IGNORED for the close decision and that is
/// deliberate: a Session with no row cannot be live either, so `matched == false` adds
/// nothing to what `is_live` already said. Collecting `matched && is_live(..)` instead
/// would be a conjunction whose second term implies the first, and the reader would have
/// to prove that to believe the loop.
pub(super) fn archive_linked_sessions_core(
    db: &Db,
    batched: &BatchingPersistence,
    links: &[TaskSessionRow],
    is_live: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut live_ids: Vec<String> = Vec::new();
    for link in links {
        let session_id = &link.session_id;
        let live = is_live(session_id);
        // `true` — arriving in the Archive only ever ARCHIVES. Nothing here derives a
        // flag from where the card came FROM, which is what makes the cascade one-way
        // (`the_cascade_never_unarchives`) and idempotent on a re-archive.
        match set_session_archived_core(db, batched, session_id, true, live) {
            // The `matched` answer is bound and dropped, on the reasoning above.
            Ok(_matched) => {}
            Err(e) => debuglog::log(&format!(
                "archive cascade: flagging session {session_id} FAILED — its card is in \
                 the Archive and this session is still unflagged: {e}"
            )),
        }
        if live {
            live_ids.push(session_id.clone());
        }
    }
    live_ids
}

/// The whole cascade: flag on the blocking thread, close on the async one, in ADR 0016's
/// order.
///
/// Answers the number of link rows the flag was run through — a diagnostic for the
/// caller's log, and the value `move_task`'s arm tests for `> 0`. It counts link ROWS and
/// not confirmed flag writes, because the core ignores `matched` (see its doc) and a link
/// whose Session row is gone is ordinary in this table (`task_sessions` has no FK on
/// `task_id` and the board is documented to carry dangling ids, ADR 0090).
///
/// The ORDER is the order that matters, and it is the order ADR 0016 ships: flag first,
/// close second. Reversing it would make the flag depend on a close that is allowed to
/// fail, and a card in the Archive with an unflagged Session is the silent-green state
/// this feature exists to prevent. Closing after the flag also means a close that errors
/// (`UnknownSession` for a Session that is stored rather than live, or an `Io` when no
/// `WorkerManager` is attached) costs nothing: the flag is already committed.
///
/// `is_live` is the `WorkerManager`'s registry view — `test_is_attached`, the
/// `#[cfg(test)]`-ungated predicate `commands/history.rs`' own Archive command takes for
/// the same reason (`SessionState`'s `live` field is private to that module, and a parent
/// is always a MAIN session so `workers` is the right map).
pub(super) async fn archive_linked_sessions(
    db: &Arc<Db>,
    batched: &Arc<BatchingPersistence>,
    wm: &Arc<WorkerManager>,
    sm: &Arc<SessionManager>,
    links: &[TaskSessionRow],
) -> usize {
    let flagged = links.len();
    // The flag half, on a worker thread — SQLite work never runs on the async executor's
    // thread (the file rule, restated in `commands/spaces.rs`), and `tauri::async_runtime`
    // is the dialect this file speaks.
    let (db_block, batched_block, links_block, wm_block) =
        (db.clone(), batched.clone(), links.to_vec(), wm.clone());
    let live_ids = match tauri::async_runtime::spawn_blocking(move || {
        // The closure borrows `wm_block`, which moved in with it — the one place the
        // liveness question is asked, so the flag and the close cannot disagree about it.
        let is_live = |session_id: &str| wm_block.test_is_attached(session_id);
        archive_linked_sessions_core(&db_block, &batched_block, &links_block, &is_live)
    })
    .await
    {
        Ok(live_ids) => live_ids,
        Err(join) => {
            // The closure is pure against owned `Arc`s, so this is a genuine panic and
            // not a control-flow arm. Nothing was flagged, so nothing is owed a close.
            debuglog::log(&format!(
                "archive cascade: the flag step never completed — {join}"
            ));
            return 0;
        }
    };

    // The close half, best-effort in the order the links came in. Each `Err` is logged
    // and dropped for the stated reason: an already-stored Session answers
    // `UnknownSession`, and the flag is already in the database either way.
    for session_id in live_ids {
        if let Err(e) = sm.close_session(&session_id).await {
            debuglog::log(&format!(
                "archive cascade: closing session {session_id} FAILED — it is flagged \
                 archived and its worker may still be attached: {e}"
            ));
        }
    }
    flagged
}

/// The `delete_stage` door's half: read the relocated cards' links, then cascade.
///
/// Separate from [`archive_linked_sessions`] because the delete knows only the card IDS
/// — the bulk `UPDATE` moved them and storage answered their ids precisely so this read
/// could happen after the fact (only the statement's own `WHERE` knew the set). The link
/// read therefore runs on its own `spawn_blocking`, and that is the lock rule of this
/// module's header made concrete: the delete's guard is dropped by the time this runs, so
/// one `&self` `Db` verb per id takes and releases the lock each time. Writing the same
/// read inside the delete's closure would call a `&self` verb under a held guard, which
/// HANGS instead of answering.
///
/// Links are concatenated in the order the ids arrived (storage reads them `ORDER BY
/// rowid`, so that is column order) and within each card oldest-link-first, which is
/// `Db::task_sessions`' own order. A card with no links contributes nothing — the empty
/// cascade is the common case for a column of cards nobody opened.
pub(super) async fn archive_relocated_cards(
    db: &Arc<Db>,
    batched: &Arc<BatchingPersistence>,
    wm: &Arc<WorkerManager>,
    sm: &Arc<SessionManager>,
    relocated: Vec<String>,
) -> usize {
    if relocated.is_empty() {
        // The common arm: a relocation into a column that is not the Archive answers no
        // ids at all, and an empty `Vec` from storage means "nothing moved into the
        // Archive", not "I did not look".
        return 0;
    }
    let db_read = db.clone();
    let links = match tauri::async_runtime::spawn_blocking(move || {
        let mut all: Vec<TaskSessionRow> = Vec::new();
        for task_id in &relocated {
            match db_read.task_sessions(task_id) {
                Ok(rows) => all.extend(rows),
                Err(e) => debuglog::log(&format!(
                    "archive cascade: reading the links of relocated card {task_id} \
                     FAILED — its sessions stay unflagged: {e}"
                )),
            }
        }
        all
    })
    .await
    {
        Ok(links) => links,
        Err(join) => {
            debuglog::log(&format!(
                "archive cascade: the relocated-link read never completed — {join}"
            ));
            return 0;
        }
    };
    archive_linked_sessions(db, batched, wm, sm, &links).await
}
