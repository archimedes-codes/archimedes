//! The host-tool executors, run Supervisor-side (ADR 0102 D1).
//!
//! These were `archimedes-codes-harness` 0.7.0's `tools/exec/task_tools.rs` `exec_*` arms.
//! They move here because their substance is the desktop's SQLite: the Worker has no
//! `Db` and cannot have one (ADR 0025 makes this process the sole SQLite writer), so
//! the answer is computed HERE and shipped back over
//! [`Inbound::HostToolResponse`](archimedes_codes_harness::worker::protocol::Inbound::HostToolResponse).
//!
//! # The layout of this module
//!
//!   * **this file** — the name-keyed dispatch ([`exec`], entered through [`run`]),
//!     the parameter readers (`req_str` / `opt_str` / `missing`), the shared shaping
//!     (`to_details`, `row_result`) and the blocking-pool wrapper ([`spawn_host_call`]).
//!     Every verb needs all of these and only one of them is a board verb, which is
//!     why they sit above the split rather than inside one half of it;
//!   * [`board`] — the seven board / artifact verb bodies;
//!   * [`session`] — the one verb whose subject is the calling Session rather than a
//!     card, and therefore the one verb that reads [`run`]'s origin identity;
//!   * [`memories`] — the one verb whose subject is the TENANT, and therefore the one
//!     that reads [`HostToolContext`]'s workspace key rather than the frame identity
//!     (ADR 0148: a Chat memory is stored under a scope the model never names);
//!   * [`search`] — the one verb whose subject is neither: ADR 0121's desktop-owned
//!     Search provider, and the ONLY arm that awaits the network. That is why it
//!     enters [`with_board_deadline`] directly instead of through [`spawn_host_call`],
//!     whose `FnOnce` is `sync` on purpose (`rusqlite` is a blocking driver) and would
//!     park a blocking-pool thread on a socket.
//!
//! # What the move REMOVES, and why that is not a loss
//!
//! 0.7.0's arm had five parts: take the seam handle, validate params, park on the
//! seam racing the turn token, DECODE the answer into a DTO, shape the result. Parts
//! three and four are gone and both disappearances are structural:
//!
//!   * **the park** — an `HostTool` executor in the Worker owns the park, the
//!     oneshot registration order and the turn-token vote now
//!     (`worker/host_tools.rs` there). There is no `TaskCaller` to park on and no
//!     `ctx.cancel` in this process to race.
//!   * **the decode** — 0.7.0's `run_task_call` returned a `serde_json::Value` and
//!     the Worker re-derived the DTO from it, which is where the
//!     `"task response was not a move outcome"` family of failures came from. This
//!     code builds the `ToolResult` directly, so no answer is ever re-decoded and
//!     that whole failure class ceases to exist. It is not moved; it is gone.
//!
//! Parts one, two and five are here, and part five's payloads are a contract:
//! `src/lib/toolDetailsRegistry.test.ts` pins `details.board`, `details.task`,
//! `details.moveOutcome` and `details.artifactMeta` in a frozen 40-key tuple, so the
//! `json!` keys below must stay byte-identical in SHAPE even though the producing
//! file changed. `super::tests::shape` asserts that on decoded VALUES.
//!
//! # THE LOSSY-TWIN RULE — read this before editing any arm
//!
//! Six of the seven board verbs have an INHERENT `Db` method of the same name with a
//! THINNER shape, and Rust prefers inherent methods. So `db.move_task(…)` binds the
//! desktop's own `move_task`, whose [`storage::MoveOutcome`] is `{ on_enter }` ALONE
//! — no `toStage`, no `note` — and `db.get_task(…)` binds the one whose row has no
//! `artifactKeys`. A `TaskDetail` answer needs both.
//!
//! Until this commit, `impl TaskStore for Db` is what FORCED the full shape, and
//! `run_task_call` spelled every arm `<Db as TaskStore>::verb(…)` to reach it. The
//! trait is deleted. NOTHING forces the shape now. So every arm runs the inherent
//! verb and then maps to the wire DTO with a WRITTEN-OUT struct literal, and
//! `super::tests::shape` asserts the three load-bearing keys on the decoded value —
//! never on source text, because a `contains` on a string cannot see a wrong type
//! being serialized. The mutation that test exists to catch is passing the storage
//! shape straight through: it COMPILES, it is desktop-green and CI-green, and every
//! `move_task` answer is missing `toStage`.
//!
//! [`storage::MoveOutcome`]: crate::storage::MoveOutcome

mod board;
mod history;
mod memories;
mod search;
mod session;
mod session_context;
mod worktree;

// The provider id, one hop up. `exec` is a private module and `commands/search_providers.rs`
// — the Settings layer that WRITES the key this verb READS — must name the same spelling,
// so the const has exactly one owner and one exit. `search.rs`'s own docblock carries why
// the const lives with the verb and not in the IPC layer or in storage.
pub(crate) use search::SPECSTREAM_PROVIDER_ID;

// The test-only door into the Search verb's body, so the cases whose subject is the
// REQUEST BYTES (the clamp, the bearer header, which credential won) can point the
// fetch at a mock. Production reaches the verb through the dispatch arm below and the
// shipped `const` endpoint and nothing else — see `search`'s own header.
#[cfg(test)]
pub(crate) use search::specstream_search_at;

use std::time::Duration;

use serde_json::{json, Value};

use super::HostToolContext;
use crate::agent::tools::ToolResult;
use crate::storage::{HostToolError, TaskRow};

/// Run one host-tool call against the Supervisor's [`HostToolContext`].
///
/// The body of `host_dispatch.rs`'s `dispatch_host_tool_call`, factored out so it
/// is testable without a live Worker: the arm needs a `WorkerManager` and an attached
/// session to deliver its answer, this needs only a [`HostToolContext`], a tool NAME
/// and the params the Worker sent.
///
/// `origin` / `is_subagent` sit HERE and not on the individual verbs because a host
/// verb whose subject is the caller takes that subject from the FRAME and never from
/// `params`: `params` is untrusted model JSON and a session id in it is a session id
/// the model chose, while `origin` is the `session_id` the Worker put on the frame and
/// `is_subagent` is the router's own answer to "is this frame's sender a child". The
/// board verbs ignore both, which is precisely why they ride the one entry point every
/// verb passes through rather than being re-decided per arm.
///
/// The `Err` half is a `String` because that is what the frame carries —
/// `Inbound::HostToolResponse` holds a `Result<ToolResult, String>`, since a crate
/// that has no idea what a host tool is cannot name a host tool's failure kind. The
/// crate turns that string into `ToolResult::fail(message, None)`, which is exactly
/// the shape 0.7.0's arms produced for a refusal, so the model reads the same
/// sentence either way. [`HostToolError`]'s `Display` IS that sentence and it is
/// rendered exactly once, here.
///
/// An unknown name is a LOUD failure, never a silent one. The engine only composes
/// entries from `super::host_tool_specs()`, so reaching this arm with a name this
/// function does not handle means the two lists drifted apart — and the honest answer
/// to "advertised and unreachable" is a failure naming itself.
pub(crate) async fn run_with_ctx(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    tool: &str,
    params: Value,
) -> Result<ToolResult, String> {
    exec(ctx, origin, is_subagent, tool, &params)
        .await
        .map_err(|e| e.to_string())
}

/// Convenience test entry delegating to [`run_with_ctx`].
///
/// THE SCOPE IT THREADS IS `None`, and the reason is that this door's shape has no
/// room for one: its whole point is "a `Db` and a frame", so a caller that needs a
/// Chat workspace key reaches [`run_with_ctx`] with a `HostToolContext` it built
/// itself. What that means for the verbs is the split `super::tests::memories`
/// depends on: the board verbs are UNAFFECTED (they never read the field), and
/// `remember` takes its refusal path through here — which is the case that file
/// asserts, and the happy path is built at the context level where the key is an
/// argument rather than a missing one.
#[cfg(test)]
pub(crate) async fn run(
    db: &std::sync::Arc<crate::storage::Db>,
    origin: Option<&str>,
    is_subagent: bool,
    tool: &str,
    params: Value,
) -> Result<ToolResult, String> {
    let ctx = HostToolContext {
        db: db.clone(),
        workspace_key: None,
        session: None,
    };
    run_with_ctx(&ctx, origin, is_subagent, tool, params).await
}

/// The name-keyed dispatch. Kept separate from [`run_with_ctx`] so the
/// sentence-wrapping of the error half lives in exactly one place.
async fn exec(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    tool: &str,
    params: &Value,
) -> Result<ToolResult, HostToolError> {
    let db = &ctx.db;
    match tool {
        "list_board" => board::list_board(db, params).await,
        "get_task" => board::get_task(db, params).await,
        "create_task" => board::create_task(db, params).await,
        "edit_task" => board::edit_task(db, params).await,
        "move_task" => board::move_task(db, params).await,
        "get_artifact" => board::get_artifact(db, params).await,
        "write_artifact" => board::write_artifact(db, params).await,
        // The board verb that is NOT one of the seven above: `edit_task`'s two-state
        // wire has no spelling for "blank it", so a card's tag set — the one card
        // value that IS replaceable as a unit, and therefore the one that has a clear
        // — gets its own verb rather than a third state bolted onto `edit_task`. It
        // forwards `tags` to `Db::set_task_tags` WHOLE; storage owns the split-and-trim.
        "tag_task" => board::tag_task(db, params).await,
        // THE ELEVENTH, and the only arm that reads the CONTEXT's workspace key
        // rather than the frame identity. It is also the only one whose subject is
        // neither a card nor the caller nor the web but the TENANT, and the key is
        // therefore taken from `HostToolContext` and never from `params`: a
        // `workspace_key` in model JSON would be a store the model chose, which is
        // the same objection `origin` / `is_subagent` settle at the top of this
        // module. `None` is a refusal rather than a default scope — a non-Chat
        // tenant, or a Supervisor with no workspace wired, cannot write a memory —
        // and `ok_or_else` puts that refusal on the error half the frame carries.
        "remember" => {
            memories::remember(
                db,
                ctx.workspace_key
                    .as_deref()
                    .ok_or_else(|| HostToolError::Invalid {
                        message: "`remember` needs a Chat workspace scope, and this frame's \
                              Session has none — a memory belongs to one Chat workspace, \
                              so a Task Assistant or Space Scratchpad Session (or a \
                              Supervisor with no data dir wired) cannot write one"
                            .to_string(),
                    })?,
                params,
            )
            .await
        }
        // The ONE verb whose subject is the calling Session, so the ONE verb the
        // frame identity is threaded into. The board verbs above take a card id from
        // `params` because a card is not the caller; this one takes the SUBJECT from the
        // frame and reads exactly one non-subject thing out of `params` — the optional
        // `outcome` that names which edge to follow. Identity never comes from `params`.
        "mark_session_done" => session::mark_session_done(db, origin, is_subagent, params).await,
        // The five session-context verbs. Their subject is the CALLING Session, so
        // the frame identity (`origin` / `is_subagent`) is threaded into each arm,
        // and the narrow `SessionContextFacade` arrives on the context — never a
        // session id from `params`. A context with no facade REFUSES: the ACP bridge
        // and every DB-only test context pass `None`, and these verbs have no
        // DB-only shortcut (see `HostToolContext::session`'s doc).
        "change_session_directory" => {
            session_context::change_session_directory(ctx, origin, is_subagent, params).await
        }
        "create_session_worktree" => {
            worktree::create_session_worktree(ctx, origin, is_subagent, params).await
        }
        "list_session_worktrees" => {
            worktree::list_session_worktrees(ctx, origin, is_subagent, params).await
        }
        "get_session_history" => {
            history::get_session_history(ctx, origin, is_subagent, params).await
        }
        "save_session" => session_context::save_session(ctx, origin, is_subagent, params).await,
        // The second tenant, and the one that takes NEITHER of the frame arguments:
        // its subject is the live web, so there is no caller-identity question to
        // answer and no id for `params` to spoof. It is also the only arm that awaits
        // the network, which is why it does not go through `spawn_host_call` — see
        // `search`'s header for the blocking-pool argument and the timeout budget.
        "specstream_search" => search::specstream_search(db, params).await,
        other => Err(HostToolError::Invalid {
            message: format!("`{other}` is not a host tool this Supervisor implements"),
        }),
    }
}

// ── The shared shaping ───────────────────────────────────────────────────────

/// The shared shaping for the two write verbs' row answer.
pub(super) fn row_result(verb: &str, row: TaskRow) -> Result<ToolResult, HostToolError> {
    Ok(ToolResult::ok_text(
        format!(
            "{verb} #{} [{}] {} — {}",
            row.number, row.space_path, row.id, row.title
        ),
        Some(to_details("task", &row)?),
    ))
}

/// Wrap one payload in the `details` envelope under its pinned key.
///
/// The KEY is the contract: `board` / `task` / `moveOutcome` / `artifactMeta` /
/// `advanceAdvice` are five of the 40 names in
/// `toolDetailsRegistry.test.ts`'s frozen producer tuple. Name the file that reddens
/// on a rename accurately, because the obvious candidate does not: that file's seal
/// and its vacuity guard 4 both cross-pin its OWN two hand-written lists (the tuple
/// against the const, the const against the Part-3 fixtures), so neither one can see
/// this source file at all — a key renamed HERE leaves the TS side green. What
/// reddens on a rename is the Rust side, `super::tests::shape`'s exact-key-set
/// assertion, and what reddens on a key added or dropped WITHIN these payloads is the
/// same test. A `json!` literal at each call site would work equally well; this exists
/// so the serialization failure has one sentence and one owner.
pub(super) fn to_details<T: serde::Serialize>(
    key: &str,
    value: &T,
) -> Result<Value, HostToolError> {
    serde_json::to_value(value)
        .map(|v| json!({ key: v }))
        .map_err(|e| HostToolError::Invalid {
            message: format!("host tool response could not be serialized: {e}"),
        })
}

/// The model-facing half of a structured host-tool answer.
///
/// `ToolResult.details` is for the UI; only `content` reaches the agent. These
/// two read verbs therefore put their bounded JSON payload in the text block as
/// well, so the model can page through the data instead of receiving only a
/// count. The byte cap is deliberate: a transcript row can contain an arbitrarily
/// large tool output, and an unbounded reply would turn a bounded page into an
/// unbounded model turn.
pub(super) fn data_content<T: serde::Serialize>(
    summary: String,
    key: &str,
    value: &T,
) -> Result<String, HostToolError> {
    const MAX_DATA_CONTENT_BYTES: usize = 32 * 1024;

    let data = serde_json::to_string(value).map_err(|e| HostToolError::Invalid {
        message: format!("host tool response could not be serialized: {e}"),
    })?;
    let prefix = format!("{summary}\n{key}: ");
    let suffix = "\n[data truncated: structured details remain available in `details`]";
    let budget = MAX_DATA_CONTENT_BYTES.saturating_sub(prefix.len() + suffix.len());
    if data.len() <= budget {
        return Ok(format!("{prefix}{data}"));
    }

    let mut end = budget.min(data.len());
    while !data.is_char_boundary(end) {
        end -= 1;
    }
    Ok(format!("{prefix}{}{suffix}", &data[..end]))
}

// ── Parameter reading (0.7.0's `task_tools.rs` helpers, carried over verbatim) ──

/// A missing or wrongly-typed string parameter, naming the KEY (a model that gets
/// `spacePath` back can fix it; one that gets `invalid params` cannot).
fn missing(key: &str) -> HostToolError {
    HostToolError::Invalid {
        message: format!("missing or invalid `{key}` string"),
    }
}

/// Read a REQUIRED string parameter.
pub(super) fn req_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, HostToolError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| missing(key))
}

/// Read an OPTIONAL string parameter. `Ok(None)` covers BOTH "absent" and
/// "explicit `null`" — the two spellings the wire can carry for "no value", which
/// the verbs below treat identically.
///
/// A present-but-wrong-typed value is an ERROR naming the key, not a silent `None`:
/// `body: 42` means the model meant to send something and sent the wrong thing, and
/// quietly dropping it would write a task without the body it was asked for.
pub(super) fn opt_str<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>, HostToolError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| missing(key)),
    }
}

// ── Shared caller-identity resolution ────────────────────────────────────────

/// The tenant evidence available to the session-context host tools.
///
/// `SpaceScratchpad` requires a marker whose stored Space path is outside the
/// Chat workspace. An `UnknownScratchpad` marker is deliberately not treated as
/// a Space Scratchpad: without the app-data workspace context, a Chat
/// Scratchpad and a Space Scratchpad cannot be distinguished safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallerTenant {
    Ordinary,
    SpaceScratchpad,
    UnknownScratchpad,
    Chat,
    ChatScratchpad,
    TaskAssistant,
    Mail,
}

pub(super) fn classify_caller(
    db: &crate::storage::Db,
    session_id: &str,
    caller_cwd: &std::path::Path,
    app_data_dir: Option<&std::path::Path>,
    mail_workspace_cwd_keys: Option<Vec<String>>,
) -> Result<CallerTenant, crate::storage::DbError> {
    if db.chat_session_ids()?.contains(session_id) {
        return Ok(CallerTenant::Chat);
    }
    if db.task_assistant_session_ids()?.contains(session_id) {
        return Ok(CallerTenant::TaskAssistant);
    }
    let matches_mail = mail_workspace_cwd_keys.is_some_and(|keys| {
        keys.iter()
            .any(|key| std::path::Path::new(key) == caller_cwd)
    });
    if matches_mail {
        return Ok(CallerTenant::Mail);
    }

    let chat_workspace_keys = app_data_dir.map(|app_data| {
        let raw = app_data.join("chat-workspace");
        let canonical = std::fs::canonicalize(&raw).unwrap_or_else(|_| raw.clone());
        [raw, canonical]
    });
    let is_chat_workspace = chat_workspace_keys.as_ref().is_some_and(|keys| {
        keys.iter()
            .any(|key| std::path::Path::new(key) == caller_cwd)
    });
    if is_chat_workspace {
        return Ok(CallerTenant::Chat);
    }

    let scratchpad_space = db.scratchpad_session_space(session_id)?;
    let Some(scratchpad_space) = scratchpad_space else {
        return Ok(CallerTenant::Ordinary);
    };

    // Chat Scratchpads claim the same marker table with the Chat workspace as
    // their Space path. The production facade carries the app-data root; without
    // it this marker is ambiguous, not evidence of a Space Scratchpad.
    let is_chat_scratchpad = chat_workspace_keys.as_ref().is_some_and(|keys| {
        keys.iter()
            .any(|key| std::path::Path::new(&scratchpad_space) == key)
    });
    if is_chat_scratchpad {
        return Ok(CallerTenant::ChatScratchpad);
    }
    if app_data_dir.is_none() {
        return Ok(CallerTenant::UnknownScratchpad);
    }
    Ok(CallerTenant::SpaceScratchpad)
}

/// Resolve the caller's Session identity cwd, or refuse.
///
/// This is the shared implementation for the session-context verbs
/// (`change_session_directory`, `create_session_worktree`,
/// `list_session_worktrees`, and `get_session_history`). It refuses subagent
/// frames, frames with no origin id, unknown sessions, subagent sessions, and
/// narrowed tenants other than a verified Space Scratchpad. A Space Scratchpad
/// runs in a real Space and has the full coding toolset, so its context and
/// worktree tools are meaningful; Chat Scratchpad, Chat, Task Assistant, Mail,
/// and ambiguous Scratchpad callers are still refused. The identity cwd is
/// `sessions.cwd` — the context directory is metadata only and never changes it.
///
/// The subject comes from the FRAME (`origin` / `is_subagent`), never from
/// `params` — a session id in model JSON is a session id the model chose. A
/// valid Space Scratchpad does not need a `spaces` row: Scratchpad startup
/// deliberately skips the Space upsert.
pub(super) async fn ordinary_identity(
    ctx: &HostToolContext,
    origin: Option<&str>,
    is_subagent: bool,
    verb: &'static str,
) -> Result<(String, std::path::PathBuf), HostToolError> {
    if is_subagent {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` is not available to a Subagent: its subject is the calling \
                 Session's own context, and a child's context is not the parent's fact. \
                 Use the Session that launched the work."
            ),
        });
    }
    let Some(session_id) = origin else {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` needs the calling Session's id from the frame, and this frame \
                 carried none — a delivery id is not a substitute. Nothing was written."
            ),
        });
    };
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let row = spawn_host_call::<_, HostToolError, _>(verb, move || Ok(db.session(&id)?)).await?;
    let Some(row) = row else {
        return Err(HostToolError::NotFound {
            message: format!("no Session row for `{session_id}` — nothing was written"),
        });
    };
    if row.is_subagent {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` is not available to a Subagent session: its subject is the \
                 calling Session's own context."
            ),
        });
    }
    let db = ctx.db.clone();
    let id = session_id.to_string();
    let app_data_dir = ctx
        .session
        .as_ref()
        .and_then(|facade| facade.app_data_dir.clone());
    let mail_workspace_cwd_keys = ctx
        .session
        .as_ref()
        .and_then(|facade| facade.mail_workspace_cwd_keys.clone());
    let caller_cwd = std::path::PathBuf::from(row.cwd.clone());
    let tenant = spawn_host_call::<_, HostToolError, _>(verb, move || {
        classify_caller(
            &db,
            &id,
            &caller_cwd,
            app_data_dir.as_deref(),
            mail_workspace_cwd_keys,
        )
        .map_err(HostToolError::from)
    })
    .await?;
    if !matches!(
        tenant,
        CallerTenant::Ordinary | CallerTenant::SpaceScratchpad
    ) {
        return Err(HostToolError::Invalid {
            message: format!(
                "`{verb}` is not available to this narrowed or unverifiable tenant Session (Chat, Chat \
                 Scratchpad, Task Assistant, Mail, or an ambiguous Scratchpad): those keep their \
                 identity execution directory. A verified Space Scratchpad may use context and \
                 worktree operations."
            ),
        });
    }
    Ok((session_id.to_string(), std::path::PathBuf::from(row.cwd)))
}

// ── The blocking-pool wrapper (moved from `router.rs` with its executors) ──────

/// One board verb, on the blocking pool, with its error mapped.
///
/// Generic over the error the closure returns, and that is not generality for its own
/// sake: it is what lets a future verb whose storage method yields a different
/// desktop error join this one helper through its own `From` impl instead of
/// hand-spelling a `map_err` and drifting from the sentence table.
///
/// Every arm runs the SYNC inherent `Db` method inside `spawn_blocking`. That is not
/// defensive style — `rusqlite` is a blocking driver and `Db`'s methods take the
/// connection mutex, so calling one directly from this `async` fn would hold a tokio
/// worker thread for the duration of a SQLite statement.
///
/// A panicked blocking task, or a runtime shutting down mid-call, becomes an `Io`
/// naming the verb, because the model shows that sentence to the user's Session and
/// "the Supervisor's `move_task` call failed" is the truth.
///
/// And a call that NEVER returns becomes one too, at [`HOST_CALL_TIMEOUT`] —
/// with its own sentence (`timed out`, not `failed`), because "the blocking task
/// died" and "the blocking task was still running after half a minute" are different
/// facts and the model reads both verbatim.
pub(super) async fn spawn_host_call<T, E, F>(verb: &'static str, f: F) -> Result<T, HostToolError>
where
    T: Send + 'static,
    E: Into<HostToolError> + Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    with_board_deadline(verb, async move {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| HostToolError::Io {
                message: format!("Supervisor `{verb}` host call failed: {e}"),
            })?
            .map_err(Into::into)
    })
    .await
}

/// How long one Supervisor-side board call may run before the Worker is answered
/// with an error. Every layer below this is already bounded or already fast:
/// `busy_timeout` is 5 s, a healthy board read is sub-millisecond, and the verbs
/// take one mutex. So this is the backstop for a WEDGED `Db` — the one thing under
/// this bound that can run forever — and NOT a policy about how long a board read
/// should take. Nor is it how a DELIVERY failure is seen. This future is awaited
/// INSIDE the router arm's `tokio::spawn` (via [`run`] → [`spawn_host_call`]), so it
/// covers exactly two shapes and nothing else: the verb is still running, or the
/// verb finished and something downstream failed. A frame that never reaches its
/// Worker is the second shape — the verb ran fine and fast, so this bound never
/// fires for it and the failure is made VISIBLE by the arm's `diagnostics::record`
/// sites instead. And a task that PANICS, or that never runs at all (a spawn on a
/// shutting-down runtime), never reaches this line either — those two are covered by
/// NEITHER this bound nor a `record` site, and are the residual the docs name.
const HOST_CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Run one board future under [`HOST_CALL_TIMEOUT`], mapping expiry to the `Io`
/// sentence the model reads. Factored out of [`spawn_host_call`] so the deadline is
/// provable with a `pending()` future and a paused clock.
pub(super) async fn with_board_deadline<T, E, F>(
    verb: &'static str,
    f: F,
) -> Result<T, HostToolError>
where
    T: Send + 'static,
    E: Into<HostToolError>,
    F: std::future::Future<Output = Result<T, E>>,
{
    tokio::time::timeout(HOST_CALL_TIMEOUT, f)
        .await
        .map_err(|_| HostToolError::Io {
            message: format!("Supervisor `{verb}` host call timed out after {HOST_CALL_TIMEOUT:?}"),
        })?
        .map_err(Into::into)
}
