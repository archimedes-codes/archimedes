//! The `remember` verb — the model's door into the Chat tenant's MEMORY
//! (`chat_memories`, ADR 0148), and the mirror of `agent/session/chat_memory.rs`'s
//! read half on the write side.
//!
//! # THE SCOPE IS NOT A PARAMETER, and that is this file's whole subject
//!
//! `params` is untrusted model JSON — `super`'s own rule for `origin` /
//! `is_subagent` says a host verb whose subject is the CALLER takes that subject
//! from the FRAME and never from `params`, and this verb's subject is the TENANT,
//! which is the same fact one level out. A `workspace_key` in `params` would be a
//! store the MODEL chose, and the spec does not advertise one
//! (`super::tests::surface::every_host_tool_spec_advertises_the_keys_its_executor_reads`
//! is the pin on that parameter set). So the key arrives as an argument, threaded
//! from `HostToolContext::workspace_key` at the dispatch arm, and a frame with no key
//! is REFUSED there rather than sent somewhere by default.
//!
//! `None` means a non-Chat tenant — a Task Assistant or Space Scratchpad Session, or a
//! Supervisor whose app data dir was never wired — and the refusal is the enforcement
//! of the tenant boundary at the frame. `super::tests::memories` is the test that makes
//! it reviewable.
//!
//! # What is NOT decided here
//!
//! * **The caps are storage's.** `Db::add_chat_memory` owns `MAX_CHAT_MEMORIES` and
//!   `MAX_CHAT_MEMORY_BYTES` and refuses before it takes the connection mutex, so
//!   "a rejection writes nothing" holds for this door exactly as for the panel's.
//!   This file adds no second check; a duplicated cap is a cap that drifts.
//! * **The digest is the composer's.** What this verb writes is what
//!   `chat_memory_digest_block` renders into the next Chat session's prompt, newest
//!   first. Both sides read the table through
//!   `SessionManager::chat_memory_workspace_key` — the one door that owns the scope,
//!   and the key `host_dispatch.rs` hands this verb — so a write here lands in the
//!   scope the digest queries.
//! * **No `details` key.** The payload is a payload the model just sent, and
//!   `src/lib/toolDetailsRegistry.test.ts` freezes the producer-key tuple at 40
//!   names — `write_artifact` answers with meta and no echo for the same reason. The
//!   answer here is one sentence carrying the COUNT the storage verbs answer with,
//!   because `add_chat_memory` trims the scope to `MAX_CHAT_MEMORIES` inside the same
//!   lock acquisition and only it knows how many rows now stand.

use std::sync::Arc;

use serde_json::Value;

use super::{req_str, spawn_host_call};
use crate::agent::tools::ToolResult;
use crate::storage::{Db, HostToolError};

/// `remember` — store one durable fact under the frame's Chat workspace key.
///
/// `params`: `{ fact }`, required. `workspace_key` is the SCOPE and arrives from the
/// dispatch, never from `params`.
///
/// The answer is `remembered (N of M memories stored)`, where `M` is
/// `Db::MAX_CHAT_MEMORIES` and `N` is the length of the scope's row set as it
/// stands after the write — read back on the SAME blocking-pool task as the insert,
/// so the sentence can never name a count a concurrent write moved between the two.
/// The `N of M` form is not decoration: the three caps do not compose
/// (`MAX_CHAT_MEMORIES * MAX_CHAT_MEMORY_BYTES` is ~5 KB of body against a 2 KB
/// digest ceiling, and the ceiling binds at six rows — the arithmetic is written
/// out in `agent/session/chat_memory.rs`), so the row count a person sees in
/// Settings is not the count that reaches a prompt, and a sentence that said only
/// "remembered" would hide that.
pub(super) async fn remember(
    db: &Arc<Db>,
    workspace_key: &str,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let fact = req_str(params, "fact")?.to_string();
    let db = db.clone();
    let key = workspace_key.to_string();
    // `spawn_host_call` for the reason every other arm here gives: `rusqlite` is a
    // blocking driver and `Db`'s methods take the connection mutex, so calling one
    // straight from this `async` fn would hold a tokio worker for the duration of a
    // SQLite statement. One closure covers the insert AND the read-back, so the
    // sentence names a count that includes the row it just wrote.
    let kept = spawn_host_call("remember", move || {
        Db::add_chat_memory(&db, &key, &fact)?;
        // The scope's own row set, newest first — the read the digest and the panel
        // both use, so this count is the count those two surfaces agree on.
        let rows = Db::list_chat_memories(&db, &key)?;
        Ok::<usize, HostToolError>(rows.len())
    })
    .await?;
    Ok(ToolResult::ok_text(
        format!(
            "remembered ({kept} of {} memories stored)",
            Db::MAX_CHAT_MEMORIES
        ),
        None,
    ))
}
