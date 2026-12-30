//! Tauri commands for session history: list, load, archive, delete.
//!
//! History is owned by the client (this app): the frontend calls
//! `list_sessions` on boot to populate the session list, `load_history`
//! when a stored session is opened (or paged on scroll-up, ADR 0073),
//! `set_session_archived` to archive / unarchive a session (ADR 0016),
//! `delete_session` to remove a session (and, via `ON DELETE CASCADE`, its
//! messages), `session_recency` for recency as a FIELD now that list position
//! is not evidence (ADR 0075), and `reorder_sessions` when a drag rewrites the
//! manual order of one Space's visible slice.
//!
//! Both archive and delete are also the retention TRIGGERS: each drains the batch
//! buffer and then prunes the transcripts of the Session's closed Subagent children
//! (one row survives per child, the child's `sessions` row always survives).
//! `set_session_archived` does it on the way IN only, and NOT at all for a LIVE
//! Session — ADR 0016's 2026-10-20 amendment lets a live row be archived directly,
//! and pruning a mid-turn child would trim its transcript out from under it and
//! resurrect the rest out of order.

use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::agent::errors::HistoryError;
use crate::agent::worker::manager::WorkerManager;
use crate::agent::{SessionError, SessionInfo, SessionManager};
use crate::lever::remote::controller::ActiveTargetState;
use crate::storage::{
    apply_tenant_exclusions, fold_cwd_exclusions, BatchingPersistence, Db, DbError, MessageRow,
    SessionRecency, TenantFilter,
};

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedSessionInfo {
    #[serde(flatten)]
    pub info: SessionInfo,
    /// Whether this session currently has a live runtime (Worker or ACP) on its host.
    #[serde(default)]
    pub is_live: bool,
    /// Whether this live session currently has a turn in flight on its host.
    #[serde(default)]
    pub in_turn: bool,
}

/// Annotate stored `SessionInfo` rows with their host's current liveness and
/// turn-in-flight state so a connecting remote controller (or reloaded webview)
/// does not render actively running sessions as stopped.
pub(crate) fn annotate_listed_sessions(
    sessions: &SessionManager,
    rows: Vec<SessionInfo>,
) -> Vec<ListedSessionInfo> {
    let live = sessions.live_session_states();
    rows.into_iter()
        .map(|info| {
            let live_state = live.get(&info.session_id).copied();
            ListedSessionInfo {
                is_live: live_state.is_some(),
                in_turn: live_state.unwrap_or(false),
                info,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage {
    pub rows: Vec<MessageRow>,
    pub has_more: bool,
    /// Task 2 fills this; Task 1 always `None`.
    pub todos: Option<serde_json::Value>,
}

/// All stored sessions, in the user's MANUAL ORDER (see `Db::list_sessions`),
/// as `SessionInfo` (camelCase over IPC). Position says nothing about recency
/// (ADR 0075, `docs/decisions/0075-list-position-is-not-evidence.md`).
///
/// `include_archived` (ADR 0016, `Option` → the frontend may omit the
/// argument): `false` (the default) hides archived sessions; `true`
/// returns them with the `archived` flag set (the frontend splits the
/// boot list client-side).
///
/// Each row carries `config_options` synthesized from the stored
/// `model` / `thinkingLevel` (the same resolution as the resume — the
/// frontend's `SessionConfigSelect` renders them in the stored session's
/// composer, disabled) and `context_usage` read from the row's
/// `context_usage_json` (the last known usage — the frontend's store
/// drops it on close, so the row is the source of truth for the stored
/// session's context bar). Delegates to `SessionManager::list_sessions`
/// (the manager's `effective_catalog` — the user's providers, not the
/// test-only static catalog).
#[tauri::command]
pub async fn list_sessions(
    state: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
    include_archived: Option<bool>,
) -> Result<Vec<ListedSessionInfo>, SessionError> {
    if let Some(controller) = active.controller() {
        let include = include_archived.unwrap_or(false);
        let path = if include {
            "/remote/v1/sessions?includeArchived=true"
        } else {
            "/remote/v1/sessions"
        };
        let value = controller.get_json(path).await.map_err(SessionError::Io)?;
        return serde_json::from_value(value).map_err(|e| SessionError::Io(e.to_string()));
    }
    // Zero-cost direct return: the manager already answers with `SessionError`,
    // so this command carries its own family's wire error and needs no mapping
    // and no wrapper type. The error type is chosen by the WIRE, not by the
    // file: the five `DbError`-backed commands below return `HistoryError`
    // because their wire is the history surface (ADR 0063, Finding 20).
    let rows = state
        .list_sessions(include_archived.unwrap_or(false))
        .await?;
    Ok(annotate_listed_sessions(&state, rows))
}

/// A stored session's transcript page, in insertion order (ADR 0073).
///
/// Bounded by `limit` (newest rows first) and `before_id` (cursor for
/// paging older rows). When omitted, returns all rows up to `before_id`
/// with `has_more = false`.
pub(crate) fn history_page(
    db: &Db,
    session_id: &str,
    limit: Option<u32>,
    before_id: Option<i64>,
) -> Result<HistoryPage, DbError> {
    let (rows, has_more) = db.messages_page(session_id, before_id, limit)?;
    let todos = if before_id.is_none() {
        db.session_todos(session_id)?
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
    } else {
        None
    };
    Ok(HistoryPage {
        rows,
        has_more,
        todos,
    })
}

/// Crosses the `spawn_blocking` join for the history reads (#155).
///
/// Two arms, and they mean different things: `Ok(Err(DbError))` is the database
/// refusing, and each `DbError` variant keeps its OWN `HistoryError` kind through
/// `From` — "SQLite refused" and "the disk failed" stay two answers on the wire
/// (ADR 0063, Finding 20). `Err(join)` is the blocking closure DIED, which before
/// this task was not reachable at all because the read ran inline on the async
/// worker.
///
/// The join lands on `HistoryError::Io`, the variant
/// `commands/files/mod.rs::read_file_bytes` maps its own `JoinError` to for the
/// same reason: `HistoryError` has no catch-all arm and adding one would widen
/// the wire vocabulary for a case the frontend cannot act on differently from an
/// i/o failure. The sentence is the join's own (`Display`), so a panic inside the
/// read is legible in the log rather than flattened to a bare kind.
///
/// Generic over `E` (the join error) rather than naming it, exactly as
/// `commands/tasks.rs::board_call` is: `spawn_blocking` hands back a
/// `tauri::Error`, and `tauri::async_runtime` re-exports the handle types but NOT
/// that error, so naming the concrete type would mean importing it past the
/// dialect this file speaks. `Display` is all the arm needs.
fn history_call<T, E: std::fmt::Display>(
    joined: Result<Result<T, DbError>, E>,
) -> Result<T, HistoryError> {
    match joined {
        Ok(inner) => inner.map_err(HistoryError::from),
        Err(join) => Err(HistoryError::Io(join.to_string())),
    }
}

/// [`load_history`]'s testable core (#155 Task 4) — the `save_settings_and_push`
/// / `write_artifact_core` shape, for the reason those record: `tauri::State` has
/// no public constructor, so the command wrapper cannot be called from a unit
/// test (`commands/settings.rs`, `commands/agents.rs`, `commands/tasks.rs`).
///
/// The body is the one the command ran inline before: [`history_page`] against
/// the same `Db`, the same arguments, the same order. What changes is WHERE it
/// runs. `db.messages_page` and `db.session_todos` take the `StdMutex<Connection>`
/// the per-token writer holds, and calling them inline blocked a **tokio worker**
/// on that mutex — head-of-line blocking on the same lock the transcript writer
/// is on, so a boot-time history read could stall an unrelated async task for the
/// length of the query. `Arc<Db>` is `Send + Sync` (`Db { conn: StdMutex<Connection> }`,
/// `Connection: Send`, the `Mutex` supplying `Sync`), so the read moves whole onto
/// a worker thread and the async worker only awaits the join.
///
/// No lock is held across the `.await` (the guard is function-local inside each
/// `Db` method), which is what makes the crossing safe at all.
pub(crate) async fn load_history_core(
    db: Arc<Db>,
    session_id: String,
    limit: Option<u32>,
    before_id: Option<i64>,
) -> Result<HistoryPage, HistoryError> {
    // The house precedent (`commands/spaces.rs::space_for_path`, stated as the
    // rule at `commands/files/mod.rs`): `tauri::async_runtime::spawn_blocking`,
    // NOT `tokio::task::spawn_blocking` — both compile, one file speaking two
    // dialects does not.
    history_call(
        tauri::async_runtime::spawn_blocking(move || {
            history_page(&db, &session_id, limit, before_id)
        })
        .await,
    )
}

#[tauri::command]
pub async fn load_history(
    state: State<'_, Arc<Db>>,
    active: State<'_, Arc<ActiveTargetState>>,
    session_id: String,
    limit: Option<u32>,
    before_id: Option<i64>,
) -> Result<HistoryPage, HistoryError> {
    if let Some(controller) = active.controller() {
        let mut path = format!("/remote/v1/sessions/{session_id}/history");
        let mut query = Vec::new();
        if let Some(l) = limit {
            query.push(format!("limit={l}"));
        }
        if let Some(b) = before_id {
            query.push(format!("before_id={b}"));
        }
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query.join("&"));
        }
        let value = controller.get_json(&path).await.map_err(HistoryError::Io)?;
        return serde_json::from_value(value).map_err(|e| HistoryError::Json(e.to_string()));
    }
    // A thin unwrap + delegate: everything the wire answers is decided by
    // `load_history_core`, which the in-file tests call directly.
    load_history_core(state.inner().clone(), session_id, limit, before_id).await
}

/// Archive (or unarchive) a stored session (ADR 0016), and on the way IN prune
/// the transcripts of its closed Subagent children.
///
/// `is_live` is the CALLER's answer to "is this Session running right now?" — see
/// [`set_session_archived_core`]. A live Session prunes NOTHING.
#[tauri::command]
pub async fn set_session_archived(
    state: State<'_, Arc<Db>>,
    batched: State<'_, Arc<BatchingPersistence>>,
    active: State<'_, Arc<ActiveTargetState>>,
    // The crate's `test_*`-named accessor, deliberately NOT `#[cfg(test)]`-gated
    // for exactly this kind of consumer. It is the only public per-session
    // liveness predicate that needs no edit inside `agent/session/`: `SessionState`'s
    // own `live` field is private to that module, and the file that could expose it
    // is frozen. A parent is always a MAIN session, so `workers` — the map this
    // reads — is the right one. `commands/spaces.rs`'s `set_space_trusted` is the
    // in-tree precedent for a command taking this `State`.
    wm: State<'_, Arc<WorkerManager>>,
    session_id: String,
    archived: bool,
) -> Result<bool, HistoryError> {
    if let Some(controller) = active.controller() {
        let body = serde_json::json!({
            "sessionId": session_id,
            "archived": archived,
        });
        let value = controller
            .post_json("/remote/v1/sessions/archive", &body)
            .await
            .map_err(HistoryError::Io)?;
        return Ok(value
            .get("archived")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false));
    }
    set_session_archived_core(
        state.inner().as_ref(),
        batched.inner().as_ref(),
        &session_id,
        archived,
        wm.test_is_attached(&session_id),
    )
    .map_err(HistoryError::from)
}

/// The archive trigger's testable core (the `history_page` / `load_history_core`
/// shape — `tauri::State` has no public constructor, so a wrapper is unreachable
/// from a unit test and the decision has to live where a test can reach it).
///
/// ORDER, and the guard, are the whole of this function's content:
///
///   1. the flag — the wire's promise, and the only step whose failure is returned;
///   2. drain the batch buffer, but ONLY if the prune is going to run;
///   3. prune this Session's children.
///
/// Steps 2 and 3 run only when `archived` is `true` AND the flag update matched a
/// row AND `!is_live`. Unarchiving prunes nothing (the prune is a way IN to
/// Archived, not a property of being archived), an unknown id prunes nothing, and
/// a LIVE Session prunes nothing — and when the prune is skipped the flush is
/// skipped too, because the flush exists only to make the prune safe. A live-parent
/// archive therefore touches no transcript at all, exactly as it did before this
/// trigger existed. That guard is load-bearing and not defensive: the sidebar offers
/// Archive on a live row and the frontend commits the flag BEFORE it closes the
/// Session (ADR 0016's 2026-10-20 amendment — "a live row offers Stop then
/// Archive"), while `Db::set_session_archived` is an id-only `UPDATE` with no
/// liveness condition, correct for the flag and useless as a guard. Prune a
/// mid-turn child and you flush its in-flight rows, delete all but the newest, and
/// then the still-emitting child re-INSERTs the rest at LARGER rowids at the END of
/// a transcript that reads `ORDER BY id` — a mis-ordered transcript, which is a
/// correctness defect the user caused by one click.
///
/// The flush comes BEFORE the prune, and not the other way round: the buffer holds
/// the newest rows of a transcript the prune is about to trim, so pruning first
/// deletes nothing and the later flush resurrects every row at a larger rowid.
/// `flush()` (the whole buffer) and NOT `flush_session(session_id)`, because the
/// buffer is keyed by session id and a Subagent's rows sit under the CHILD's own
/// id — the trigger holds the PARENT's, so a per-session flush would drain nothing
/// for the children while looking like it did.
///
/// A failed flush and a failed prune are both LOGGED AND SWALLOWED, exactly as
/// `lib.rs`'s `flush_batched` and the session layer's per-session flush treat a
/// failed flush ("a dropped batch must be loud in the debug log"). Returning `Err`
/// for either would tell a user their archive failed when the archive landed — the
/// asymmetry ADR 0016's amendment argues about ("the close is best-effort; the flag
/// is not"). The bytes are not lost either way: the age-bound sweep reaches the same
/// rows later.
///
/// The flush also may NOT happen inside a transaction: it writes through the same
/// `Db` whose connection this function's other steps hold, so flushing while a
/// transaction were open would deadlock. Hence three separate autocommit calls.
pub(crate) fn set_session_archived_core(
    db: &Db,
    batched: &BatchingPersistence,
    session_id: &str,
    archived: bool,
    is_live: bool,
) -> Result<bool, DbError> {
    let matched = db.set_session_archived(session_id, archived)?;
    if archived && matched && !is_live {
        if let Err(e) = batched.flush() {
            crate::agent::debuglog::log(&format!(
                "archive of {session_id}: batching flush FAILED — buffered rows this \
                 interval are lost and the child prune below may resurrect them: {e}"
            ));
        }
        if let Err(e) = db.prune_closed_subagent_transcripts_of_parent(session_id) {
            crate::agent::debuglog::log(&format!(
                "archive of {session_id}: child transcript prune FAILED — the age-bound \
                 sweep reaches these rows later: {e}"
            ));
        }
    }
    Ok(matched)
}

/// Delete a stored session, pruning its closed Subagent children FIRST.
#[tauri::command]
pub async fn delete_session(
    state: State<'_, Arc<Db>>,
    batched: State<'_, Arc<BatchingPersistence>>,
    active: State<'_, Arc<ActiveTargetState>>,
    session_id: String,
) -> Result<(), HistoryError> {
    active
        .ensure_local("delete_session")
        .map_err(HistoryError::Io)?;
    delete_session_core(
        state.inner().as_ref(),
        batched.inner().as_ref(),
        &session_id,
    )
    .map_err(HistoryError::from)
}

/// The delete trigger's testable core. Same drain, same prune, same swallow
/// policy as [`set_session_archived_core`], and no `is_live` guard: delete is
/// confined to STORED sessions (the Archived section, or Settings → Detached), so
/// no live-parent path exists to guard HERE — the asymmetry ADR 0016 draws between
/// the two verbs, and the reason only archive carries the parameter.
///
/// The prune runs BEFORE the parent row is deleted, so the selector executes while
/// the parent still exists. There is no foreign key on `parent_session_id`, so a
/// crash between the prune and the delete cannot strand the children in a state the
/// selector cannot reach — it leaves them untrimmed with a dangling
/// `parent_session_id`, which is a storable, expected state and one the age-bound
/// sweep reaches again within 24 hours. Wrapping both in one transaction is not
/// available: it would have to span the flush, and the flush writes through this
/// same connection.
///
/// Deleting the parent is NOT enough on its own, which is the reason this verb
/// exists at all: `ON DELETE CASCADE` destroys the PARENT's rows — including the
/// ones that name its children — while the children themselves survive. In the
/// measured database 1,325 of 2,643 children are already orphaned exactly that way,
/// their transcripts unreachable by any parent-scoped query.
pub(crate) fn delete_session_core(
    db: &Db,
    batched: &BatchingPersistence,
    session_id: &str,
) -> Result<(), DbError> {
    if let Err(e) = batched.flush() {
        crate::agent::debuglog::log(&format!(
            "delete of {session_id}: batching flush FAILED — buffered rows this \
             interval are lost and the child prune below may resurrect them: {e}"
        ));
    }
    if let Err(e) = db.prune_closed_subagent_transcripts_of_parent(session_id) {
        crate::agent::debuglog::log(&format!(
            "delete of {session_id}: child transcript prune FAILED — the age-bound \
             sweep reaches these rows later: {e}"
        ));
    }
    db.delete_session(session_id)
}

/// Every non-subagent, non-narrowed-tenant session's recency as an explicit FIELD
/// (ADR 0075, ADR 0132, ADR 0135).
#[tauri::command]
pub async fn session_recency(
    state: State<'_, Arc<Db>>,
    sessions: State<'_, Arc<SessionManager>>,
    active: State<'_, Arc<ActiveTargetState>>,
) -> Result<Vec<SessionRecency>, HistoryError> {
    if let Some(controller) = active.controller() {
        let value = controller
            .get_json("/remote/v1/sessions/recency")
            .await
            .map_err(HistoryError::Io)?;
        return serde_json::from_value(value).map_err(|e| HistoryError::Json(e.to_string()));
    }
    // The two private workspaces' locations live on the `SessionManager`, which is
    // the one object the app hands the data directory to (`lib.rs` passes the SAME
    // `app_data_dir` to `with_chat_workspace` it passes to `Db::open`'s parent, and
    // the deleted Mail start path joined `mail-workspace/` onto that same value).
    // ONE call returns both tenants' `cwd` keys in the order
    // `list_sessions`' filter block pushes them, so this command reads the
    // manager once instead of once per tenant. A `State` parameter is injected by
    // Tauri, never read from the invoke body, so this command's WIRE is unchanged:
    // the frontend still calls it with no payload.
    let [chat_cwd_keys, mail_cwd_keys] = sessions.tenant_workspace_cwd_keys();
    session_recency_core(state.inner().clone(), chat_cwd_keys, mail_cwd_keys).await
}

/// [`session_recency`]'s testable core (the `load_history_core` shape —
/// `tauri::State` has no public constructor).
///
/// THREE things change over the version this replaces, and they are independent:
///
///   * **Where it runs.** The reads take a `StdMutex<Connection>` and calling them
///     inline blocked a **tokio worker** on that lock, so this command was the one
///     history read doing that. The house dialect is
///     `tauri::async_runtime::spawn_blocking`
///     (`commands/spaces.rs::space_for_path`, stated at `commands/files/mod.rs`).
///   * **What it excludes.** Every narrowed tenant's id set is the primary marker,
///     and each tenant with a private workspace carries that workspace's `cwd` as the
///     backstop for the window in which the marker was never written — a crash
///     between `establish_worker_session` (which has already written the `sessions`
///     row) and `record_chat_session`. The Mail tenant is the same shape with the
///     marker already gone: its leg is the `cwd` alone (ADR 0132), for the rows the
///     email strip left in `archimedes.db`. `list_sessions`
///     applies the same tests for the same reason, and the two must agree: the
///     frontend keys the sidebar off one and recency off the other.
///   * **How it excludes.** One [`crate::storage::TenantFilter`] per tenant through
///     [`fold_cwd_exclusions`] + [`apply_tenant_exclusions`], replacing the
///     hand-copied `retain` blocks. Because every id set is now DERIVED here — the
///     Task Assistant's and the Chat one from this `Db` — the asymmetry this function
///     used to have (one tenant read from the `Db` inside, another handed in as a
///     parameter by its caller) is gone, and with it the risk that a caller hands in a
///     stale id set and the parity with `list_sessions` quietly breaks.
pub(crate) async fn session_recency_core(
    db: Arc<Db>,
    chat_cwd_keys: Option<Vec<String>>,
    mail_cwd_keys: Option<Vec<String>>,
) -> Result<Vec<SessionRecency>, HistoryError> {
    history_call(
        tauri::async_runtime::spawn_blocking(move || {
            // Every read happens ON the pool.
            session_recency_rows_filtered(&db, chat_cwd_keys.as_deref(), mail_cwd_keys.as_deref())
        })
        .await,
    )
}

/// Unfiltered recency read used as the unit-test oracle against
/// [`session_recency_rows_filtered`].
#[cfg(test)]
pub(crate) fn session_recency_rows(db: &Db) -> Result<Vec<SessionRecency>, DbError> {
    db.session_recency()
}

/// The tenant-filtered recency read, and the shape every test of the exclusion calls
/// directly.
///
/// One [`TenantFilter`] per narrowed tenant, then [`fold_cwd_exclusions`] resolves
/// each tenant's private-workspace `cwd_keys` into ids through this `Db`, then
/// [`apply_tenant_exclusions`] is the whole filter. The fold is the step this row
/// type NEEDS and `list_sessions` does not: `SessionRecency` carries `session_id`,
/// `last_active_at` and `sort_order` and NO `cwd`, so a cwd test cannot be applied to
/// it inline — see `storage/db/tenant_filter.rs` for why the two call sites take
/// different functions, and for the `session_cwds()` `is_subagent = 0` asymmetry this
/// path inherits from the shipped Mail code rather than introduces. The Mail leg's
/// fold is also what makes its absence legible in a read that carries no `cwd`:
/// `SessionRecency` cannot test a `cwd` inline, so the mail rows are resolved to ids
/// here by the same `session_cwds()` walk the Chat backstop uses.
///
/// Every id set is DERIVED here. That is what makes the parity with `list_sessions`
/// structural rather than remembered: both sites now read the same TWO marker tables
/// — `hidden_space_session_ids()` (the Task Assistant and the Scratchpad, both
/// Space-scoped) and `chat_session_ids()` — and the same TWO private workspaces, the
/// Chat one and the mail one. The Mail tenant's own marker table (`mail_sessions`)
/// left with the email surface, so its leg is `cwd`-only and that asymmetry is the
/// tenant's whole shape rather than a read somebody forgot. Neither site can be left
/// behind when a tenant is added, and the asymmetry this function used to carry (the
/// Task Assistant read from the `Db` inside, the Mail set handed in as a parameter by
/// the caller, who could hand in a stale one) is gone.
///
/// The two `cwd_keys` parameters are the Chat workspace's and the mail workspace's
/// two spellings each. They live on the `SessionManager` (the app resolves the data
/// directory exactly once and hands it to that manager), so the command reads them
/// there — `tenant_workspace_cwd_keys()` answers both at once — and passes them down.
/// `None` in either slot means that tenant's workspace does not resolve here, so the
/// tenant excludes NOBODY — never everyone. For Chat that is "no Chat Session was ever
/// started here"; for Mail it is "no Mail Session ever ran here, or the manager was
/// never handed a data dir at all".
///
/// THE TWO PARAMETERS ARE SYMMETRIC ON PURPOSE, and not only because the two tenants
/// are: a caller that passes `None` for one leg silently widens this read against
/// `list_sessions`, which derives both legs itself. That is the exact class of drift
/// `a_mail_workspace_row_is_hidden_from_the_recency_read_too`
/// (`commands/history/tests/mod.rs`) reddens on, so the parity is a tested property
/// of the two signatures rather than a promise in this paragraph.
pub(crate) fn session_recency_rows_filtered(
    db: &Db,
    chat_cwd_keys: Option<&[String]>,
    mail_cwd_keys: Option<&[String]>,
) -> Result<Vec<SessionRecency>, DbError> {
    let mut rows = db.session_recency()?;
    // THE READS BELOW ARE THE RULE, AND THEY ARE NOT `unwrap_or_default()` ANY MORE.
    // A wired tenant whose marker table refuses to be read is not the UNWIRED tenant
    // `tenant_filter.rs:72-74` and `:168-169` describe — "an unwired tenant fails open
    // on its own filter and excludes nobody" is about a tenant that was NEVER wired
    // (an unwired manager answers `None` for that workspace's `cwd` keys), not one
    // whose evidence exists and could not be fetched. An empty set cannot tell the two
    // apart, and the difference is not academic: a swallowed failure leaves every row
    // that tenant's markers claim in the recency list, where the frontend files it as
    // the user's own. The two propagators this function already had —
    // `session_recency()` above and `fold_cwd_exclusions` below — are what these now
    // agree with.
    let mut filters = vec![
        // Space-scoped: it runs IN a real Space, so it has no private `cwd` to fall
        // back on and its marker table is the whole evidence — which is exactly why a
        // refused read cannot be answered with "no marker".
        TenantFilter {
            session_ids: db.hidden_space_session_ids()?,
            cwd_keys: None,
        },
        TenantFilter {
            session_ids: db.chat_session_ids()?,
            cwd_keys: chat_cwd_keys.map(<[String]>::to_vec),
        },
        // THE MAIL LEG (ADR 0132), and it has NO MARKER TABLE ANY MORE: the
        // `mail_sessions` table and the `MailService` that owned the directory left
        // with the email surface, so this tenant's ENTIRE evidence is the `cwd`, and
        // an empty id set here is not a placeholder for a read that was forgotten — it
        // is the tenant's whole shape. What it protects is not a live tenant but the
        // ROWS IT LEFT BEHIND: every machine that ever used Mail Mode holds `sessions`
        // rows whose `cwd` is `<app_data_dir>/archimedes/mail-workspace/`, and this is
        // the second of the two surfaces that has to hide them — the frontend orders
        // the sidebar off this read and files the rows off the other, so a leg that
        // stopped here would put Mail's transcripts back into Detached sessions (where
        // "Reopen Space" opens `mail-workspace` as a tab and "Clear all" wipes them)
        // while `list_sessions` kept them out. `agent/session/mail_workspace.rs`
        // states the rule and its two constraints; the two spellings have ONE owner
        // there and are read through the manager, never re-derived here.
        TenantFilter {
            session_ids: Default::default(),
            cwd_keys: mail_cwd_keys.map(<[String]>::to_vec),
        },
    ];
    fold_cwd_exclusions(db, &mut filters)?;
    apply_tenant_exclusions(&mut rows, &filters, |row| row.session_id.as_str());
    Ok(rows)
}

/// Rewrite the manual order of the given session ids in ONE transaction.
/// Only a drag calls this (ADR 0075); the ids are the visible slice of ONE Space.
#[tauri::command]
pub async fn reorder_sessions(
    state: State<'_, Arc<Db>>,
    active: State<'_, Arc<ActiveTargetState>>,
    ids: Vec<String>,
) -> Result<(), HistoryError> {
    active
        .ensure_local("reorder_sessions")
        .map_err(HistoryError::Io)?;
    reorder_session_rows(&state, &ids).map_err(HistoryError::from)
}

pub(crate) fn reorder_session_rows(db: &Db, ids: &[String]) -> Result<(), DbError> {
    db.reorder_sessions(ids)
}

#[cfg(test)]
mod tests;
