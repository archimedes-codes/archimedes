//! The **card tags** command: a card's tag set, replaced wholesale.
//!
//! WHY THIS IS ITS OWN FILE AND NOT A FOURTH `edit_task` PARAMETER. Two reasons,
//! and the second is the one that decided the shape:
//!
//!   * **A tag set is REPLACEABLE as a unit where a title is not.** `edit_task`
//!     answers on `tauri::ipc::Request` because it must tell an ABSENT key (KEEP)
//!     from an explicit `null` (CLEAR), and that three-state is documented as its
//!     own contract (`docs/research/edit-task-cannot-clear-a-field.md`). A wholesale
//!     replace has no such state: this command takes a plain `String`, an empty one
//!     means "no tags", and there is no `FieldPatch`, no presence probe and no
//!     `Option` in the signature.
//!   * **`commands/tasks.rs` sits at its size baseline — 735 code lines against a
//!     735-line entry in `scripts/file-size-baseline.txt`, zero slack.** Threading a
//!     `tags` field through `edit_task_core` plus a presence probe in `edit_task` is
//!     SEVERAL code lines however small it is written, so it reddens
//!     `scripts/check-file-size.sh` and the ratchet refuses a baselined file growing
//!     by one. A new subject file (ADR 0113's split-on-a-subject-boundary rule — the
//!     rule that gave `storage/db/tags.rs` and `commands/tasks/archive_cascade.rs`
//!     their own files) is what lets the field ship without a ledger diff.
//!
//! WHAT IS NOT HERE, ON PURPOSE: no grammar check. The refusing predicate is
//! [`Db::set_task_tags`] in `storage/db/tags.rs`, and so is the split-and-trim. This
//! command passes the raw string straight through, exactly as the `tag_task` host
//! verb does (`agent/host_tools/exec/board.rs`) — the two are DOORS to ONE cell, and
//! a normalisation in either door is how they drift into writing `"a, b"` where the
//! other writes `"a,b"` for the same intent. A refusal therefore arrives from storage
//! as [`BoardError::BadTaskTag`] and is flattened by `From<BoardError> for TasksError`
//! into the sentence that file already writes.
//!
//! [`board_call`] is `commands/tasks.rs`'s flattener and it is REUSED (that is why it
//! is `pub(super)` rather than private) instead of re-derived here: it exists to write
//! `Ok(inner) => …map_err(…)` and `Err(join) => Other(join.to_string())`, and a second
//! copy of those two lines in this file would be the "two spellings of one rule" that
//! this module's own argument against a per-door trim is about.
//!
//! [`BoardError::BadTaskTag`]: crate::storage::BoardError::BadTaskTag

use std::sync::Arc;

use tauri::State;

use crate::agent::TasksError;
use crate::storage::{Db, TaskRow};

/// Set a card's tag set, replacing it wholesale.
///
/// `tags` is a plain `String`, not an `Option`, because a tags write always means
/// "this is the set now" and an EMPTY string means "no tags" — so there is no
/// three-state for `tauri::ipc::Request` to disambiguate, and that absence is what
/// keeps this file small. `""` writes the empty set (`encode_tags(&[])` is NULL,
/// never `""`, so the cell and the wire agree that no list is not an empty tag).
///
/// `board_call` is the right flattener here: there is no command-layer refusal in
/// front of the storage call, so the only two layers to cross are the join and
/// `BoardError`. `reorder_tasks` in `commands/tasks.rs` is the worked example of the
/// same shape.
#[tauri::command]
pub async fn set_task_tags(
    state: State<'_, Arc<Db>>,
    task_id: String,
    tags: String,
) -> Result<TaskRow, TasksError> {
    let db = state.inner().clone();
    super::tasks::board_call(
        tauri::async_runtime::spawn_blocking(move || db.set_task_tags(&task_id, &tags)).await,
    )
}
