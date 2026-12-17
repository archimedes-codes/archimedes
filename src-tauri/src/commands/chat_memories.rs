//! The Chat tenant's MEMORY panel IPC commands: see, edit, delete, clear.
//!
//! Four commands and nothing more, all thin: every one of them is a scope
//! resolution, one `spawn_blocking` hop and a call into the verb that owns the
//! SQL. WHAT IS NOT HERE, AND WHY IT STAYS OUT:
//!
//!   * **No memory-writing command.** A memory is written by the model, through the
//!     `remember` host verb (`agent/host_tools/`), never by a hand-typed IPC call:
//!     the panel's half of D4 is SEE / EDIT / DELETE, and a `chat_add_memory` here
//!     would be a second door into the table with no escaper and no digest behind it.
//!   * **No cap check, no escaping, no trimming.** Those live in `storage/` and in
//!     `agent/session/chat_memory.rs`, and this layer re-derives none of them. The
//!     shape is `task_tags.rs`'s argument against a per-door normalisation verbatim:
//!     two doors into ONE cell that each tidy the string differently are how a panel
//!     ends up showing `"a, b"` for what the model wrote as `"a,b"`. A refusal
//!     therefore arrives from storage (a body over `Db::MAX_CHAT_MEMORY_BYTES`, an
//!     empty one) and is flattened by `From<DbError> for HistoryError` into the
//!     sentence `storage/db/chat_memories.rs` already writes.
//!
//! WHY THIS IS ITS OWN FILE rather than four more commands in `commands/chat.rs`:
//! ADR 0113's split-on-a-subject-boundary rule — the rule that gave `task_tags.rs`
//! its file beside `tasks.rs`, and `storage/db/chat_memories.rs` its file beside
//! `storage/db/chat_sessions.rs`. The subject here is the memory table, not the
//! session lifecycle, and `commands/chat.rs`'s header argues the lifecycle side of
//! that boundary (it is about the tenant's `cwd` and its marker rows).
//!
//! THE ERROR TYPE IS `HistoryError`, AND THE REASON IS THE WIRE. `DbError` derives
//! only `Debug, thiserror::Error` — no `Serialize` — so `Result<_, DbError>` does
//! not compile as a command's return, and `agent/errors.rs`'s header states the rule
//! that decides the type: the family is chosen by the wire, and a command's failure
//! has to cross a `{kind, message}` envelope (ADR 0063). `HistoryError` is that
//! envelope for a read-or-write over stored rows, `chat_list_sessions` in
//! `commands/chat.rs` answers with it, and `impl From<DbError> for HistoryError`
//! already exists — so no new variant and no new `kind()` string is needed, and
//! `tests/error_wire_gate.rs`'s family count does not move.
//!
//! THE WORKSPACE KEY IS RESOLVED HERE FROM THE MANAGER, NEVER FROM `params`. The
//! caller is a webview: a key taken from the invoke body would be a key the panel
//! picks for itself, and the memory table's whole isolation story is that its scope
//! is not a request parameter (`storage/db/chat_memories.rs`'s header — every verb
//! takes the key first, so a caller that cannot resolve a Chat workspace can spell
//! no call at all). This file resolves it through
//! [`crate::agent::SessionManager::chat_workspace_cwd_keys`], the door built for
//! exactly this "a `TenantFilter::cwd_keys` built OUTSIDE `agent/session/`" case,
//! and takes `keys[0]` — see [`chat_memory_workspace_key`] for why the index is a
//! rule and not a detail. `None` is an EMPTY PANEL, never an error and never
//! "everything".
//!
//! `rusqlite` is a BLOCKING driver, so each body is one
//! `tauri::async_runtime::spawn_blocking` hop (the house dialect —
//! `task_tags.rs::set_task_tags`, `chat.rs::chat_list_sessions`): calling a verb
//! directly on an async command holds a tokio worker thread for the length of the
//! SQL. The handles are cloned out of their `State` first, so the closure owns them
//! and the borrow of the `State` ends with the clone.

use std::sync::Arc;

use tauri::State;

use crate::agent::errors::HistoryError;
use crate::agent::SessionManager;
use crate::storage::{ChatMemoryRow, Db};

/// The workspace key every one of the four commands below reads and writes under.
///
/// INDEX 0 IS THE RULE, AND IT WAS DECIDED BY Task 3 rather than re-derived here:
/// `agent/session/chat_session.rs`'s memory-digest read (the composer's other end)
/// takes `chat_workspace_cwd_keys().and_then(|keys| keys.into_iter().next())`, and
/// the note beside it states the reason — `chat_workspace_cwd_keys` returns TWO
/// spellings, canonical FIRST, and a mismatch between this read and a write is a
/// SILENTLY EMPTY DIGEST, the failure mode `Db::chat_scratchpad_session_ids`'s
/// docblock spends a dozen lines on and that no test can see without asserting on
/// both sides. Canonical is also the spelling `ensure_chat_workspace` returns, so it
/// is the one the rows' `cwd` carries.
///
/// `None` — "no Chat Session was ever started here", the owning function's own
/// documented meaning — answers with no key at all, and every caller turns that into
/// the EMPTY arm rather than into a failure: a fresh install has no workspace
/// directory to canonicalize, so it has no memories to list, no row to edit and
/// nothing to clear. `None` is NEVER "unscoped": there is no unscoped verb
/// (`storage/db/chat_memories.rs`'s header), so an empty answer here is the only
/// honest one.
fn chat_memory_workspace_key(sessions: &SessionManager) -> Option<String> {
    sessions
        .chat_workspace_cwd_keys()
        .and_then(|keys| keys.into_iter().next())
}

/// The join-mapping half of the `spawn_blocking` hop, spelled ONCE for the four
/// commands below — each of them is still exactly ONE hop, and the closure it takes
/// owns the verb call (the `move` capture is at the call site, as `task_tags.rs`'s
/// body spells it).
///
/// WHAT IT MAPS: a DEAD blocking task (`tauri::Error`, the join) has no `DbError`
/// behind it, so `HistoryError::Io` is the honest variant — the same one
/// `chat.rs::chat_list_sessions` and `task_assistant.rs::task_assistant_list_sessions`
/// spend on the same shape. The verb's OWN failure is mapped at the call site by
/// `map_err(HistoryError::from)`, which is the `From<DbError>` conversion rather than
/// a second copy of its three arms.
///
/// THE CONTRACT THE CALLERS OWE IT: `T` is the payload, so the closure has to answer
/// `Result<T, HistoryError>` and the caller unwraps the join with `.await?` — the three
/// board/list commands below are that shape, and [`chat_list_memories`] is the worked
/// example. `chat.rs::chat_list_sessions` states the same split with a named inner
/// function (`chat_list_sessions_inner` returns the `Result`, the command unwraps only
/// the join), and `task_tags.rs` states it by passing `spawn_blocking`'s
/// `Result<Result<..>>` straight to a flattener that unwraps BOTH layers; either is the
/// precedent, and what is NOT either is a closure that unwraps its own layer and then
/// leaves the doubled `Result` for the harness to find. Where a command has a THIRD
/// layer — `chat_update_memory`'s `Option<ChatMemoryRow>`, a `None` that means the row
/// is absent from this scope — the two refusals are composed into ONE `Result` with
/// `.and_then(..)` rather than a `?` inside the closure: a `?` there exits the
/// CLOSURE, so its body is still a `Result` and `join_blocking` wraps it a second time.
///
/// A helper rather than four copies of those two lines because the sentence
/// (`HistoryError::Io(e.to_string())`) is a fact about this file's wire type, and
/// four spellings of one rule is the drift `task_tags.rs`'s header argues about.
async fn join_blocking<T, F>(task: F) -> Result<T, HistoryError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|e| HistoryError::Io(e.to_string()))
}

/// Every memory of this installation's Chat workspace, NEWEST FIRST.
///
/// Newest first is the verb's own order — the digest renders the newest
/// `Db::MAX_CHAT_MEMORIES` rows in it and the panel lists rows in it, so one `ORDER
/// BY` serves both and neither can drift from the other (`Db::list_chat_memories`).
/// The empty-workspace answer is an EMPTY ARRAY, which is what the panel renders as
/// "nothing remembered yet" rather than as an error.
#[tauri::command]
pub async fn chat_list_memories(
    db: State<'_, Arc<Db>>,
    sessions: State<'_, Arc<SessionManager>>,
) -> Result<Vec<ChatMemoryRow>, HistoryError> {
    let db = db.inner().clone();
    let key = chat_memory_workspace_key(sessions.inner());
    // `None` never reaches the verb: an empty vec is the truth about a workspace that
    // was never created, and the alternative would be a `""` key that matches nothing
    // today and would match something the day a row carried it.
    let Some(key) = key else {
        return Ok(Vec::new());
    };
    join_blocking(move || db.list_chat_memories(&key).map_err(HistoryError::from)).await?
}

/// Rewrite one memory's body, and answer with the row as it now reads.
///
/// `None` from the verb is a REFUSAL, never a silent insert: the verb's `workspace_key`
/// predicate means "no such row IN THIS SCOPE", so an edit of a row another scope
/// owns — or of an id that never existed — answers `None` here with a message naming
/// the id. Inserting would be the shape that lets an edit create a row the caller
/// does own, and the verb's docblock forbids it for exactly that reason.
///
/// `body` is a plain `String`, not an `Option`, for the reason `set_task_tags` states
/// about its own: a memory edit always means "this is the body now", so there is no
/// KEEP/CLEAR three-state for `tauri::ipc::Request` to disambiguate. An empty body is
/// a refusal from storage, not a clear.
#[tauri::command]
pub async fn chat_update_memory(
    db: State<'_, Arc<Db>>,
    sessions: State<'_, Arc<SessionManager>>,
    id: i64,
    body: String,
) -> Result<ChatMemoryRow, HistoryError> {
    let db = db.inner().clone();
    let Some(key) = chat_memory_workspace_key(sessions.inner()) else {
        return Err(HistoryError::Io(format!(
            "chat memory {id}: no Chat workspace exists here, so there is no memory \
             {id} to edit"
        )));
    };
    join_blocking(move || {
        db.update_chat_memory(&key, id, &body)
            .map_err(HistoryError::from)
            .and_then(|row| {
                row.ok_or_else(|| {
                    HistoryError::Io(format!(
                        "chat memory {id}: no such memory in this Chat workspace — the id is \
                         unknown or belongs to another scope"
                    ))
                })
            })
    })
    .await?
}

/// Forget one memory, answering whether there was one to forget.
///
/// `Ok(false)` is an ANSWER and not a failure: the verb cannot distinguish "never
/// existed" from "belongs to another scope", on purpose, and it says so — so the
/// panel refreshes its list off the `Ok` and never shows a red for a row a second
/// window already removed.
#[tauri::command]
pub async fn chat_delete_memory(
    db: State<'_, Arc<Db>>,
    sessions: State<'_, Arc<SessionManager>>,
    id: i64,
) -> Result<bool, HistoryError> {
    let db = db.inner().clone();
    let Some(key) = chat_memory_workspace_key(sessions.inner()) else {
        // Same answer as "there was nothing to delete", for the reason above: an
        // absent workspace holds no rows, and a refusal here would be a red the user
        // cannot act on.
        return Ok(false);
    };
    join_blocking(move || db.delete_chat_memory(&key, id).map_err(HistoryError::from)).await?
}

/// Forget every memory of this installation's Chat workspace, answering how many went.
///
/// The count is the verb's own — ROWS REMOVED, not rows seen beforehand — so a
/// concurrent clear cannot report a number this click did not cause, and the panel
/// can say what it just deleted. Other scopes are untouched by construction.
#[tauri::command]
pub async fn chat_clear_memories(
    db: State<'_, Arc<Db>>,
    sessions: State<'_, Arc<SessionManager>>,
) -> Result<usize, HistoryError> {
    let db = db.inner().clone();
    let Some(key) = chat_memory_workspace_key(sessions.inner()) else {
        return Ok(0);
    };
    join_blocking(move || db.clear_chat_memories(&key).map_err(HistoryError::from)).await?
}
