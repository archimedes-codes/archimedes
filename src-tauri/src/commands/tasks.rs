//! Tauri commands for the per-Space Task board (spec §2 — ADR 0090).
//!
//! Every command here is a `spawn_blocking` delegation to `impl Db` in
//! `storage/db/`, in the shape `commands/spaces.rs` sets: `State<'_, Arc<Db>>`
//! first, `state.inner().clone()` into the closure, `Result<_, TasksError>` out.
//! The one exception is [`start_task_session`], which returns the `SessionError`
//! family instead because it is a Session command wearing board clothing — see
//! its own doc.
//!
//! **This header states no command total, on purpose.** A prose total is correct
//! for exactly one commit: this header read TWENTY-SIX while the tree held
//! twenty-five, was corrected for it, and rotted again in the very next commit
//! that added a command — and the re-count it printed was itself the wrong
//! instrument, because the bracketed `#[tauri::command]` pattern also matches
//! doc-comment prose and disagrees with the real count in several files in this
//! directory. `docs/agents/test-counts-and-splits.md` states the rule this header
//! now follows: run the instrument, do not record the number.
//!
//! The delegations are the seven the board shipped with
//! ([`get_board`], [`create_task`], [`get_task`], [`edit_task`], [`move_task`],
//! [`reorder_tasks`], [`link_session`]) plus the eight issue #179 added: the six
//! Stage verbs ([`create_stage`], [`rename_stage`], [`set_stage_skill`],
//! [`set_stage_next`], [`reorder_stages`], [`delete_stage`]) and the
//! Strict-workflow pair ([`set_board_strict`], [`get_board_strict`]) — plus the
//! workflow pair the Stage editor grew ([`set_stage_auto`],
//! [`set_stage_prompt_prefix`]), which delegate in the same shape and refuse
//! nothing above the hop — plus [`set_stage_position`], the canvas's
//! hand-arranged node position, which delegates in the same shape but DOES refuse
//! one thing above the hop (a half-set coordinate pair — see
//! [`require_position_pair`]) — plus the
//! two issue #180 artifact commands ([`write_artifact`], [`get_artifact`]), which
//! delegate too but refuse three things BEFORE the storage layer is reached (see
//! the artifact section for why each refusal lives here) — plus [`task_numbers`],
//! the app-wide Session→Task badge read — plus the per-Space auto-chain guard pair
//! ([`get_auto_guards`], [`set_auto_guards`]), the two the auto-advance runtime
//! reads its bound through — plus the two
//! `workflow_runs` commands ([`workflow_run_step`],
//! [`workflow_run_close`]), the record that same runtime counts its steps and its
//! spend against. The plainest of these are the badge read, the guard
//! pair and those two: one `State<'_, Arc<Db>>` argument apiece (two for the
//! setter, three for the step verb), nothing
//! refused above the hop.
//!
//! Several commands do NOT go through [`board_call`], and it is not an
//! oversight: [`set_board_strict`], [`get_board_strict`], [`get_auto_guards`] and
//! [`set_auto_guards`] write and read the `spaces` table and the two
//! `workflow_runs` commands write and read their own table, so those storage layers
//! answer `DbError` rather than `BoardError`, and `board_call` is typed to
//! `BoardError`. They go through [`db_call`], its twin for that family — the same
//! two-layer flattening, mapping
//! every failure to `Other` because `DbError` has no absence cases to preserve.
//! `commands/spaces.rs` maps the same `DbError` by hand for the same reason, and no
//! `From<DbError> for TasksError` is added here. Two more are [`write_artifact`]
//! and [`edit_task`]: each composes command-layer refusals that only exist in the
//! wire family, so each goes through [`wire_call`] and maps its own `BoardError`
//! inside the core the closure calls — which is where `not_found` keeps its identity.
//! The ninth is [`start_task_session`], which goes through NONE of the three: it
//! speaks `SessionError`, not `TasksError`, because starting a Session can fail in
//! ways no board read can. Note that [`set_stage_position`], which does pre-flight
//! a refusal, is NOT in this nine: its refusal composes a `TasksError` BEFORE the
//! hop and then hands a plain `BoardError` over it, so `board_call` still describes
//! the whole error path after the spawn — the same reason [`create_task`] is not
//! here despite its own title pre-flight.
//!
//! The blocking rule is the file rule from `commands/files/mod.rs`, restated in
//! `spaces.rs`: SQLite work goes on a worker thread, and it is
//! `tauri::async_runtime::spawn_blocking`, not `tokio::task::spawn_blocking` —
//! both compile, one file speaking two dialects does not.
//!
//! What the storage layer does NOT do, and this layer therefore must: run a
//! stage's `on_enter` boost, and run the Archive cascade. Compacting needs the
//! `SessionManager`, and `Db` cannot name it — which is why `Db::move_task` returns the
//! destination's `on_enter` and the compaction happens HERE (spec §5). The cascade is the
//! same boundary with a second act on the other side of it: `Db::move_task` answers
//! `archives` and `Db::delete_stage` answers the ids it relocated, and
//! [`archive_cascade`] is what turns each of those facts into flagged Sessions, because
//! flagging and closing needs the `SessionManager` too.
//!
//! `start_task_session` (A4, spec §3) is the one command that needs BOTH managed
//! types: the `SessionManager` to start the Session and the `Db` to record the
//! `task_sessions` link. Its core is factored into
//! [`start_task_session_inner`] for the same reason `commands/settings.rs`
//! factors `save_settings_and_push` — `tauri::State` cannot be built in a unit
//! test, and "the start actually happens, then the link" is exactly the property
//! a green suite would otherwise fake.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::agent::worker::manager::WorkerManager;
use crate::agent::{debuglog, EventSink, SessionError, SessionInfo, SessionManager, TasksError};
use crate::storage::{
    AdvanceAdvice, AdvanceVerdict, Artifact, ArtifactMeta, AutoGuards, BatchingPersistence, Db,
    FieldPatch, MoveAuthor, StageRow, StageWithTasks, TaskNumberRow, TaskRow, TaskSessionRow,
};

mod archive_cascade;
use archive_cascade::{archive_linked_sessions, archive_relocated_cards};

/// What a `move_task` reports: the destination stage's `on_enter`, plus — only
/// when this layer owed the caller a boost it could not deliver — why.
///
/// The TWO boost fields are why this is a command-layer DTO and not a re-export
/// of the storage layer's `MoveOutcome`: the MOVE and the BOOST are two outcomes,
/// and folding them into one `Result` makes one of them lie. An `Err` would tell
/// the frontend that a drag which succeeded had failed; dropping the note would
/// be exactly the silent-green spec §5's caveat 2 calls out ("a stored
/// (non-live) Session is a silent no-op"). So the move's truth is `onEnter` and
/// the boost's truth is `boostNote` OR `boostError`.
///
/// TWO and not one, because the boost has two different failures and they are not
/// the same kind of fact. `boostNote` is a CAVEAT — the card moved and nothing is
/// pending. `boostError` is a FAILURE — the boost was owed and could not even be
/// REQUESTED. They were one `Option<String>` until this split, which put a dead
/// `WorkerManager` in the same ink as a benign caveat; see [`Boost`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveTaskOutcome {
    /// `'none' | 'compact' | 'fresh'` — the stage the card landed in.
    pub on_enter: String,
    /// `Some(..)` when `onEnter == "compact"`, a link WAS chosen, and its Session
    /// turned out to be stored rather than live — `compact_session`'s `Ok(false)`.
    /// `None` when nothing was owed, when the boost was requested, and — note —
    /// when the boost FAILED, which is [`boost_error`][Self::boost_error]'s arm. A
    /// NOTE, never a failure: the card moved either way and nothing is pending.
    pub boost_note: Option<String>,
    /// `Some(..)` when the boost was owed and could not even be REQUESTED — the
    /// [`Boost::Failed`] arm. A real failure, so it rides its own field and reaches
    /// an `IpcErrorLine` (`role="alert"`, `text-destructive`) rather than the neutral
    /// note: the note's whole claim is "the card moved and this is not a failure",
    /// and a dead Worker does not get to make it.
    ///
    /// MUTUALLY EXCLUSIVE with [`boost_note`][Self::boost_note] on every arm — the
    /// caller maps one `Boost` to one field, and the frontend relies on that to keep
    /// one `role="alert"` per surface. The text is `SessionError`'s own `Display`
    /// string, unaltered: ADR 0063 puts sentence ownership in Rust.
    pub boost_error: Option<String>,
    /// Did this move ARRIVE in the Archive — and so cascade, archiving every
    /// Session linked to the card and closing the live ones? A RECORD of an act
    /// this layer already performed ([`archive_cascade`]), never an offer: the
    /// cascade is not the caller's to opt out of, and `false` on a move that
    /// merely left the Archive is the arm that touches no Session at all.
    ///
    /// THE ARRIVAL FACT, and nothing else — `MoveOutcome::archives` copied through,
    /// which is `stage_slug == 'archive'` on the slug the write landed on. It is
    /// deliberately NOT read off the cascade: that answer counts the LINK ROWS the flag
    /// ran through, so it is `0` for a card that did arrive and has no linked Session
    /// (`task_sessions` has no FK on `task_id` and a card created without a Session is
    /// the ordinary case for the column), and `0` again if the flag step panicked. Both
    /// would have made this field deny a card that is sitting in the Archive, against
    /// its own name and against `src/lib/tauri/types.ts`'s mirror of it. The count is a
    /// diagnostic and reaches the debug log instead.
    ///
    /// The consequence the one TS reader sees: `taskMove.ts`'s
    /// `if (outcome.archived) refreshArchivedRows()` now also fires on a zero-link
    /// arrival, which is one extra history read of rows that are already correct —
    /// cheaper than a flag that means something other than its name.
    ///
    /// INDEPENDENT of `onEnter`, exactly as `MoveOutcome::archives` is independent
    /// of `MoveOutcome::on_enter`: a column can be `auto` and named `archive` by a
    /// person who drew the edge, and then both effects fire.
    pub archived: bool,
}

/// The sentence for a `compact` stage that had nothing to compact.
///
/// Spec §5's caveat 2, stated rather than implied: `Ok(false)` from
/// `compact_session` means the Session is stored rather than live, so the boost
/// the user configured simply did not happen. Surfacing it is the whole point —
/// this repo keeps documenting the shape where a configured effect silently
/// fails to fire.
const NO_LIVE_SESSION: &str = "no live session to compact";

/// The boost's OWN answer, distinct from the move's. Four arms, because the boost has
/// two different failures and only one of them is a success with a caveat:
/// [`Boost::NothingToCompact`] is the silent no-op spec §5's caveat 2 exists to surface
/// (the card moved, nothing is pending, nothing can be retried), while
/// [`Boost::Failed`] is the boost being OWED AND NOT EVEN REQUESTED — a dead Worker, an
/// unknown Session, an unattached `WorkerManager`. The first is a note, the second is an
/// error, and collapsing them into one `Option<String>` is what made a transport failure
/// render in the same ink as a benign caveat. [`Boost::NothingOwed`] is the no-target
/// case and is kept SEPARATE from [`Boost::Delivered`] on purpose: see the
/// `let Some(chosen) … else` in [`compact_linked_session`] and *Out of scope*.
///
/// Named `Boost` and not `BoostOutcome` deliberately: `storage/db/rows.rs` documents
/// that three move answers already exist (`MoveOutcome`, `MoveTaskOutcome`,
/// `MoveToolOutcome`) and calls conflating them the recorded lossy-twin trap
/// (ADR 0102 §"The lossy inherent twins"). This is not a fourth `*Outcome` — it is the
/// boost's private intermediate, and it never reaches the wire.
///
/// NEVER SERIALISED, so no `serde` derive: the DTO above carries the two flattened
/// `Option<String>` fields the frontend reads.
enum Boost {
    /// The compaction frame was sent. `Ok(true)`.
    Delivered,
    /// A link was chosen and its Session is stored, not live. `Ok(false)`.
    NothingToCompact,
    /// No link was chosen at all. Renders NOTHING today.
    NothingOwed,
    /// The boost was owed and could not be requested. `Err`.
    Failed(String),
}

/// Refuse a Task title that is not a title. A PRE-FLIGHT ONLY — it no longer
/// produces the value that gets stored.
///
/// `Err(EmptyTitle)` means "do not write this card": the raw input is NOT a
/// fallback. A whitespace-only or bare-quote title would otherwise land in
/// `tasks.title` — NOT NULL — as a card whose label is nothing, and the session
/// path (`naming.rs`) already refuses exactly that input, so a raw fallback would
/// make the two title writers disagree about what a title is.
///
/// It reuses the shared `clean_title` (whitespace runs collapse, ONE layer of
/// matching quotes strips) rather than writing the chain a second time, and it
/// passes `max_chars: None` — a Task title is NOT capped. The namer's 80-char cut is
/// pi parity on a title a MODEL invented; a card's title is the user's own sentence
/// and `tasks.title` has nowhere to put the overflow, so a cut here would lose the
/// rest for good (measured on a real card: a 132-char draft stored as 80, mid-word,
/// `body` NULL). `None` is still worth stating explicitly at the call site: lifting
/// the cut for tasks must never lift it for session titles.
///
/// THE OK PAYLOAD IS GONE. This used to return the cleaned `String` and callers
/// stored it; the clean now happens in `Db::create_task` / `Db::edit_task`, because
/// `impl TaskStore for Db` is a second door to `tasks` and a rule with two doors
/// belongs on the single path both pass through. Cleaning in BOTH layers was the
/// trap: `clean_title` is not idempotent (the trim runs before the quote strip, so
/// `"  \" Foo \"  "` is `" Foo "` once and `"Foo"` twice), so a double clean
/// silently rewrites a human's quote-padded title and no test can see it. This
/// function refuses; storage cleans. `a_title_is_cleaned_once_not_twice` pins that.
///
/// Kept as a pre-flight anyway, on the same reasoning `require_artifact_key`
/// documents: it costs no `spawn_blocking` hop, and the envelope a caller gets from
/// here is identical to the one `From<BoardError> for TasksError` produces from
/// storage — so this is not defence, it is a refusal that spends no worker thread.
fn require_title(raw: &str) -> Result<(), TasksError> {
    crate::text::clean_title(raw, None)
        .map(|_| ())
        .ok_or(TasksError::EmptyTitle)
}

/// The JSON type of a body field, for a refusal sentence.
///
/// `serde_json` has no public name-for-a-`Value` in the version this crate pins
/// (measured: `Value::type_str` is absent from 1.0.154's sources), so the six arms
/// are spelled here. `null` and `string` are the two LEGAL non-absent readings and
/// never reach a refusal — they are named anyway because the `match` must be total
/// and because a caller of this helper must not have to remember which arms are
/// unreachable.
fn json_type_name(value: &serde_json::Value) -> &'static str {
    match value {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

/// Read one optional field out of an invoke body as a patch.
///
/// Absent key → `Keep`; explicit `null` → `Clear`; a string → `Set`. Any other JSON
/// type is REFUSED, not kept: silently ignoring a `spec_path: 42` is the
/// "reports success for a call that did something else" class ADR 0079 rejects.
///
/// THIS is why the command takes a [`tauri::ipc::Request`] and not three
/// `Option<String>` parameters: Tauri deserializes an absent key and an explicit
/// `null` into the SAME `None`, so the third state is invisible below this point —
/// storage grew `FieldPatch::Clear` (Task 1) and the UI still could not reach it.
/// Presence is only readable off the raw body, and the raw body is only reachable
/// through `Request`.
///
/// The refusal rides the EXISTING [`TasksError::Other`] (`other`), naming the key
/// AND the type it found. No new variant: `tasks_error_kinds_are_the_wire_strings`
/// pins the wire vocabulary, nothing on either side branches on a sixth kind, and
/// the harness's `editTask` deliberately does not exist to send one.
///
/// `""` is a `Set`, NOT a `Clear` — a patch that writes the empty string is a
/// different question from a patch that writes NULL, and folding them here would
/// reintroduce the collapse one layer up. (Task 2 is what makes `""` harmless on
/// the render side; this function is what keeps it distinct on the write side.)
///
/// The lifetime is named rather than `'_` because the signature has TWO input
/// borrows and the elision rules cannot guess which one the `&str` inside
/// [`FieldPatch::Set`] comes from — it is always `body`'s, never `key`'s, and
/// saying so is the one-line proof of that.
fn patch_field<'a>(
    body: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<FieldPatch<'a>, TasksError> {
    match body.get(key) {
        None => Ok(FieldPatch::Keep),
        Some(serde_json::Value::Null) => Ok(FieldPatch::Clear),
        Some(serde_json::Value::String(value)) => Ok(FieldPatch::Set(value)),
        Some(other) => Err(TasksError::Other(format!(
            "edit_task field `{key}` must be a string or null, found {}",
            json_type_name(other),
        ))),
    }
}

/// [`patch_field`] for `title`, with the title rules this layer still owns applied.
///
/// Answers `Ok(None)` for KEEP (the column is not touched) and `Ok(Some(raw))` for a
/// write — a `&str` BORROWED FROM `body`, not an owned `String`. It used to be owned
/// because this layer ran the cleaner and the cleaner's output had to outlive the
/// borrow; the clean moved to `Db::edit_task`, so the special case is gone and this
/// is now the same borrowed shape `patch_field` returns for every other field. The
/// borrow is sound because `patch_field` returns `FieldPatch<'a>` borrowed from
/// `body` and `body` is a parameter that outlives every use of the answer.
///
/// One refusal lives here, and it is a WIRE rule:
///
///  - `Clear` is refused. `tasks.title` is `NOT NULL`, so a card without a label is
///    not a thing, and the seam maps `None → Keep` — no wire value a model can send
///    expresses a `Clear` on title, so this state is only reachable from an IPC body.
///    `Db::edit_task` says it takes the refusal from the other side (a `Clear` that
///    slipped past would surface SQLite's constraint as a bare `database` error).
///
/// The EMPTY refusal is NOT this layer's decision any more: it happens in `Db`, on
/// the one path this door and the `TaskStore` seam both pass through. A `Set` whose
/// raw text cleans to nothing still gets `EmptyTitle` here — as a pre-flight, so a
/// bad title spends no worker thread — and it gets exactly the same answer from
/// storage if it arrives through the seam. `patch_title` and `require_title` cannot
/// drift because `require_title` is the same call in both.
///
/// A KEPT title never reaches the cleaner: omitting the field must not be the same
/// act as blanking it.
fn patch_title(
    body: &serde_json::Map<String, serde_json::Value>,
) -> Result<Option<&str>, TasksError> {
    match patch_field(body, "title")? {
        FieldPatch::Keep => Ok(None),
        FieldPatch::Clear => Err(TasksError::Other(
            "edit_task cannot clear `title`: tasks.title is NOT NULL — a card always has a label \
             (rename it, do not blank it)"
                .to_string(),
        )),
        FieldPatch::Set(raw) => {
            require_title(raw)?;
            Ok(Some(raw))
        }
    }
}

/// Read the `taskId` out of an invoke body, or refuse.
///
/// `task_id` used to be a typed parameter and Tauri produced "missing required
/// key `taskId`" natively. With no typed parameters the command produces that
/// answer itself — naming the key, because that is the string the caller greps
/// for. The camelCase spelling is what the macro's own default
/// (`ArgumentCase::Camel`) looks up, and what `editTask` sends.
///
/// A helper rather than an inline `match` because the core re-reads it: the
/// command checks it BEFORE the blocking hop so a refusal spends no worker
/// thread, and the core re-checks it so a caller that did not come through the
/// command cannot skip it — [`write_artifact_core`]'s re-check rule, and the
/// reason the sentence cannot be written twice.
fn task_id_from(body: &serde_json::Map<String, serde_json::Value>) -> Result<String, TasksError> {
    match body.get("taskId") {
        Some(serde_json::Value::String(id)) => Ok(id.clone()),
        Some(other) => Err(TasksError::Other(format!(
            "edit_task `taskId` must be a string, found {}",
            json_type_name(other),
        ))),
        None => Err(TasksError::Other(
            "edit_task missing required key `taskId`".to_string(),
        )),
    }
}

/// Derive a Stage slug from a label (spec §5): lowercase; every run of
/// whitespace and every non-`[a-z0-9-]` character collapses to a single `-`; a
/// label with no slug characters at all derives `""`, which `create_stage`
/// refuses.
///
/// A WIRE rule, so it lives here and not in `storage/db.rs`: a slug is derived from
/// a label the user typed, and only this layer sees the label and the slug together
/// (`rename_stage` changes one and freezes the other). Note that this is NOT the
/// argument [`require_title`] used to rest on — that one has moved. The title
/// CLEANER lives in `crate::text`, a neutral leaf module `storage/db.rs` may name,
/// and the title rule is enforced in `Db`, because `tasks` has two doors. A slug
/// derivation has one door and folds punctuation, which is a different rule with a
/// different shape. The rule is also why `rename_stage` does NOT call this: a rename
/// changes the LABEL only, and the slug is frozen (spec §5), so re-deriving it
/// would move the key that every `tasks.stage_slug` in the column points at.
///
/// Deliberately NOT a `clean_title` reuse: that cleaner collapses whitespace and
/// strips quotes for a title that is displayed raw, whereas a slug must also fold
/// punctuation (`"Deep Dives!"` → `deep-dives`, not `deep dives!`) because it is
/// the string `move_task`'s error and a card's `<task stage="…">` block report.
fn stage_slug_from_label(label: &str) -> String {
    label
        .chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                // Uppercase FOLDS to lowercase rather than becoming a separator.
                // Spec §5's first word is "lowercase", and its own example is
                // `"Deep Dives!"` → `deep-dives`: treating `D` as a non-`[a-z0-9-]`
                // character would spell that `eep-ives` and quietly drop the first
                // letter of every capitalised label a user types.
                c.to_ascii_lowercase()
            } else if c.is_ascii_digit() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// Flatten the TWO error layers a board command crosses: the join (the worker
/// thread died) and the storage error (the database refused, or the row is not
/// there).
///
/// `commands/spaces.rs` needs no such helper because its storage calls fail with
/// `DbError`, which every `SpacesError` arm already covers via a blanket
/// `Database(_)` mapping; here the storage layer speaks `BoardError` and two of
/// its three cases are ABSENCES that must not be flattened into a database error
/// (`not_found` is what tells the frontend to drop a card and tells a model its
/// slug was wrong — ADR 0090). Hence the `From<BoardError> for TasksError` in
/// `agent/board_error_map.rs` (the map was extracted from `agent/errors.rs`, whose
/// code-line count the size ratchet will not let grow by one), applied here once
/// instead of once per command.
///
/// `pub(super)` rather than private because `commands/task_tags.rs` — the card's
/// TAGS write, split out of this file because this file sits at its size baseline —
/// crosses exactly the same two layers and answers on exactly the same wire family.
/// Re-deriving it there would be the second spelling of one rule.
///
/// The `JoinError` arm is UNTESTABLE for the reason `spaces.rs` states: the
/// closure is pure against an `Arc<Db>` and owned arguments, so it panics only
/// on a genuine mutex poison. It is stated, not implied, and mapped rather than
/// left to a silent `unwrap_or`.
/// Generic over `E` (the join error) rather than naming it: `spawn_blocking`
/// hands back a `tauri::Error`, and `tauri::async_runtime` re-exports the tokio
/// handle types but NOT that error, so naming the concrete type here would mean
/// importing it past the module the file's own dialect says to speak. `Display`
/// is the only thing the arm needs.
pub(super) fn board_call<T, E: std::fmt::Display>(
    joined: Result<Result<T, crate::storage::BoardError>, E>,
) -> Result<T, TasksError> {
    match joined {
        Ok(inner) => inner.map_err(TasksError::from),
        Err(join) => Err(TasksError::Other(join.to_string())),
    }
}

/// [`board_call`]'s twin for the commands whose storage layer speaks `DbError`.
///
/// It was written for the two that speak to the `spaces` table and it now serves
/// six: those two, the two guard commands beside them, and the two
/// `workflow_runs` commands, which have a table of
/// their own and the same error family for the same reason (it served seven until
/// `workflow_run_open` was deleted as dead IPC).
///
/// The board's storage layer answers `BoardError`, whose two absence cases must
/// stay distinguishable from a database failure — hence the `From` impl
/// `board_call` applies. The Strict-workflow pair reads and writes
/// `spaces.board_strict`, so its storage layer answers `DbError`: a three-variant
/// type with NO absence cases at all (absence is a `false`/`Ok(false)` there, by
/// `set_space_trusted`'s precedent). Nothing may be flattened INTO `NotFound`
/// because there is nothing to flatten, and no `From<DbError> for TasksError` is
/// added for the same reason `tasks` has none for the rest of the family: a
/// blanket `Database(_)` mapping would be a second error-flattening path in this
/// file, and `commands/spaces.rs` already maps the same `DbError` by hand.
///
/// So every failure of either kind — a `DbError` from SQLite, or the join — is
/// `Other`, and the sentence is the storage layer's. Same generic-over-`E` shape
/// as `board_call` for the same stated reason: `spawn_blocking` hands back a
/// `tauri::Error` that this file's dialect does not name.
fn db_call<T, E: std::fmt::Display>(
    joined: Result<Result<T, crate::storage::DbError>, E>,
) -> Result<T, TasksError> {
    match joined {
        Ok(inner) => inner.map_err(|e| TasksError::Other(e.to_string())),
        Err(join) => Err(TasksError::Other(join.to_string())),
    }
}

/// The third flattener in this file, for the two commands whose body already
/// answers [`TasksError`] rather than a storage family: [`write_artifact`] and
/// [`edit_task`].
///
/// Why a third and not a reuse: both bodies are a MIX — the key grammar and the
/// byte cap are command-layer verdicts that only exist in the wire family, while a
/// missing Task or a bad statement arrives from `BoardError`. So the core composes
/// both into `TasksError` (the type the command returns anyway) and this helper's
/// only job is the outer `JoinError` arm — the same mapping [`board_call`] and
/// [`db_call`] make, for the same stated reason (this file's dialect does not name
/// `tauri::Error`).
///
/// `edit_task` arrived here the same way: reading the patch off the raw body adds
/// three wire-only refusals (a wrong-typed field, a cleared `title`, a missing
/// `taskId`) that `BoardError` has no arm for, and forcing them through
/// `board_call` would mean inventing a `BoardError` variant whose only purpose is to
/// be flattened straight back into `Other` on the way out.
///
/// The distinction the other two helpers exist to protect is NOT lost: each core
/// maps its own `BoardError` through `TasksError::from`, which is exactly where
/// `MissingTask` → `NotFound` happens. Nothing is flattened into `Other` that had
/// a kind of its own.
fn wire_call<T, E: std::fmt::Display>(
    joined: Result<Result<T, TasksError>, E>,
) -> Result<T, TasksError> {
    match joined {
        Ok(inner) => inner,
        Err(join) => Err(TasksError::Other(join.to_string())),
    }
}

/// Which linked Session a `compact` boost should target.
///
/// The link made in the stage the card is LEAVING wins: `task_sessions.stage_slug`
/// exists precisely so "the stage it was in when linked" is what a later drag
/// compacts from (spec §2). With no such link, the NEWEST link is the honest
/// fallback (`Db::task_sessions` reads oldest-first, so `.last()` is newest).
/// `None` — no link at all — is what surfaces [`NO_LIVE_SESSION`].
///
/// A pure function over the rows, so the selection rule is testable without a
/// `SessionManager` and without a live Session.
fn pick_compact_target<'a>(
    from_stage: Option<&str>,
    links: &'a [TaskSessionRow],
) -> Option<&'a TaskSessionRow> {
    from_stage
        .and_then(|from| {
            links
                .iter()
                .rev()
                .find(|link| link.stage_slug.as_deref() == Some(from))
        })
        .or_else(|| links.last())
}

/// The handoff instruction text spec §5 suggests, with both stage names in it.
///
/// `None` from `from_stage` is the no-matching-link case, and the sentence says
/// "the previous stage" rather than inventing a name — the text is user-visible
/// in the transcript once the compaction runs.
fn handoff_instructions(from_stage: Option<&str>, to_stage: &str) -> String {
    format!(
        "Summarise the work completed while in stage **{from}**, for handoff into \
         **{to}**: decisions reached, files touched, and what remains.",
        from = from_stage.unwrap_or("the previous stage"),
        to = to_stage,
    )
}

/// The board for one Space: the five default stages and ADR 0124's Archive fixture
/// seed lazily on this read (spec §2), so opening a board is what creates a Space's
/// columns — and what heals the Archive into a Space that predates the fixture.
#[tauri::command]
pub async fn get_board(
    state: State<'_, Arc<Db>>,
    space_path: String,
) -> Result<Vec<StageWithTasks>, TasksError> {
    let db = state.inner().clone();
    board_call(tauri::async_runtime::spawn_blocking(move || db.get_board(&space_path)).await)
}

/// Create a card. `title` is REFUSED by [`require_title`] BEFORE the blocking hop if
/// it cleans to nothing, and the RAW string is what goes down to `Db`.
///
/// Storage is the enforcement point, not this layer. The rule used to be enforced
/// HERE and nowhere else, on the theory that a title is a wire rule and
/// `storage/db.rs` has no business importing the agent layer to enforce it. Both
/// halves of that reasoning are superseded: the cleaner now lives in `crate::text`,
/// a neutral crate-root leaf module storage may name, and `impl TaskStore for Db` is
/// a second door to `tasks` that reached `Db::create_task` with no title check at
/// all — so a model could write a card with no label that a human could not. A rule
/// with two doors belongs on the single path both pass through, and that is `Db`.
///
/// The pre-flight is KEPT for one reason only: a bad title costs no worker thread.
/// It is not the guard, and it deliberately does not clean — passing the raw string
/// down is what makes the title get cleaned exactly ONCE, which
/// `a_title_is_cleaned_once_not_twice` pins (the cleaner is not idempotent, so a
/// second pass would silently rewrite a person's quote-padded title).
///
/// `stageSlug: None` lands the card in the Space's first stage; `number` is
/// handed out per-Space, 1-based, never reused (ADR 0090).
#[tauri::command]
pub async fn create_task(
    state: State<'_, Arc<Db>>,
    space_path: String,
    title: String,
    body: Option<String>,
    stage_slug: Option<String>,
) -> Result<TaskRow, TasksError> {
    // A pre-flight, and NOT the enforcement point: `Db::create_task` refuses the
    // same input through the same chain, for both doors. Returning early here is
    // what makes a bad title cost no `spawn_blocking` hop; the envelope is identical
    // either way, because `From<BoardError> for TasksError` maps `EmptyTitle`
    // variant-to-variant. The RAW title goes down — storage cleans it once.
    require_title(&title)?;
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.create_task(&space_path, &title, body.as_deref(), stage_slug.as_deref())
        })
        .await,
    )
}

/// One card by its GLOBAL id (`tsk_<uuid>`). `Ok(None)` when it is not there —
/// the `find_space` shape: asking for a deleted card is an answer, not an error.
#[tauri::command]
pub async fn get_task(
    state: State<'_, Arc<Db>>,
    task_id: String,
) -> Result<Option<TaskRow>, TasksError> {
    let db = state.inner().clone();
    board_call(tauri::async_runtime::spawn_blocking(move || db.get_task(&task_id)).await)
}

/// Patch a card's text, one field at a time.
///
/// THREE readings per field, and the difference between the first two is the whole
/// reason this command takes a [`tauri::ipc::Request`] instead of three
/// `Option<String>` parameters:
///
///  - **absent** (the key is not in the body at all) → the column is left exactly
///    as it is;
///  - **explicit `null`** → the column is cleared to NULL;
///  - **a string** → the column is written with it, `""` included (an empty string
///    is a WRITE, not a clear — see [`patch_field`]).
///
/// Tauri deserializes an absent key and an explicit `null` into the SAME `None`, so
/// below this point the third state does not exist: presence is readable only off
/// the raw body, which is reachable only through `Request`. That is what makes this
/// the FIRST command in the repo to take one — not a style choice.
///
/// `title` is the exception: it is `NOT NULL`, so a `null` title is REFUSED rather
/// than written — and that refusal IS a wire rule, because the seam maps `None →
/// Keep` and no model can express a `Clear` on title. The EMPTY rule and the CLEAN
/// are not this layer's: a string title goes down RAW and `Db::edit_task` cleans it
/// once, the same refusal a create gets. See [`patch_title`].
///
/// **The model cannot do any of this.** The harness's `edit_task` tool reaches
/// `impl TaskStore for Db`, whose `Option<&str>` arguments are two-state: `None`
/// there means "leave it", so a model can write a field but never clear one. That is
/// deliberate, not an oversight — ADR 0102 deletes that whole trait and its
/// `TaskCall` frame, so widening them would freeze a shape that decision removes; the
/// third state becomes reachable from the tool at #183. ADR 0102's Consequences
/// carries the deferral.
///
/// The stage, the number and the position are not this verb's to write — the stage
/// is [`move_task`], the position is [`reorder_tasks`] (spec §3's two drag verbs),
/// and the number is never written at all (ADR 0090).
/// [`edit_task`]'s testable core (the [`write_artifact_core`] /
/// [`start_task_session_inner`] precedent — neither `tauri::State` nor
/// `tauri::ipc::Request` can be built in a unit test).
///
/// Everything the command does after pulling the owned map out of the body: read
/// `taskId`, apply the title rules, build the two borrowed patches, call storage,
/// and map storage's `BoardError` through `TasksError::from`. The command keeps
/// exactly two jobs — unwrap the `InvokeBody`, and cross `spawn_blocking` — so the
/// composition the wire runs is reachable from a plain `#[test]`.
///
/// That reachability is the point. The `not_found` identity now rides on the ONE
/// `.map_err(TasksError::from)` below; when the test that exists to guard it hand-
/// wrote its own copy of that line instead of calling this function, flattening the
/// real one left the suite green (review #189). Here there is no copy: the guard
/// runs the mapping the wire runs.
///
/// `body` is the ALREADY-OWNED map the command pulled out of the request, and the
/// `task_id` / title re-reads are deliberate — cheap, idempotent, and what makes
/// this core safe for a caller that skipped the command's pre-flight (the
/// `write_artifact_core` rule again).
fn edit_task_core(
    db: &Db,
    body: &serde_json::Map<String, serde_json::Value>,
) -> Result<TaskRow, TasksError> {
    let task_id = task_id_from(body)?;
    let title = patch_title(body)?;
    // `patch_field` borrows the map, so the patches are built HERE rather than
    // before the hop — a `FieldPatch` cannot cross a `'static` boundary.
    let body_patch = patch_field(body, "body")?;
    let spec_patch = patch_field(body, "specPath")?;
    let title_patch = match title {
        Some(raw) => FieldPatch::Set(raw),
        None => FieldPatch::Keep,
    };
    db.edit_task(&task_id, title_patch, body_patch, spec_patch)
        .map_err(TasksError::from)
}

#[tauri::command]
pub async fn edit_task(
    state: State<'_, Arc<Db>>,
    request: tauri::ipc::Request<'_>,
) -> Result<TaskRow, TasksError> {
    // Pull the OWNED map out of the borrowed body, HERE. Everything downstream
    // needs `'static`: `spawn_blocking` takes `FnOnce() + Send + 'static`, `Request`
    // borrows the `InvokeBody`, and `FieldPatch` borrows a `&str` — so neither can
    // cross the hop. The clone is a shallow one over the payload's own keys, and it
    // is the only way to move the presence information forward at all.
    let body = match request.body() {
        // Reachable only from a non-JS caller (`invoke` always sends an object),
        // but the match on `InvokeBody` must be total and a raw-bytes payload has no
        // fields to read.
        tauri::ipc::InvokeBody::Json(serde_json::Value::Object(map)) => map.clone(),
        _ => {
            return Err(TasksError::Other(
                "edit_task expects a JSON object body".to_string(),
            ))
        }
    };
    // Refused BEFORE the hop, so a bad `taskId` or a bad title spends no worker
    // thread and writes nothing — the `create_task` / `write_artifact` shape. Both
    // are re-checked inside [`edit_task_core`]; these two calls exist for the nicer
    // answer, not as the only guard.
    task_id_from(&body)?;
    patch_title(&body)?;
    let db = state.inner().clone();
    // `wire_call`, not `board_call`: this body now composes command-layer refusals
    // (`TasksError`, from [`patch_field`] / [`patch_title`]) with a storage call, and
    // `board_call` is typed to a `BoardError` that has no arm a wire refusal maps
    // onto honestly. `wire_call` is that mix's flattener, and the distinction
    // `board_call` exists to protect is preserved INSIDE the closure, where the
    // storage `BoardError` still goes through `TasksError::from` — so a missing card
    // stays `not_found` and never flattens into `other`.
    wire_call(tauri::async_runtime::spawn_blocking(move || edit_task_core(&db, &body)).await)
}

/// Move a card to another column, then run that column's `on_enter`.
///
/// The write happens first and alone (one lock, one read of the destination —
/// `Db::move_task`); the boost and the Archive cascade are this layer's job because both
/// need the `SessionManager`, which storage cannot name.
#[tauri::command]
pub async fn move_task(
    state: State<'_, Arc<Db>>,
    sm: State<'_, Arc<SessionManager>>,
    // The two the Archive cascade needs beside the manager: the batching decorator
    // `set_session_archived_core` flushes through, and the `WorkerManager` whose registry
    // answers "is this Session running?" — the same pair `commands/history.rs`'s own
    // Archive command takes, and both managed in `lib.rs`.
    batched: State<'_, Arc<BatchingPersistence>>,
    wm: State<'_, Arc<WorkerManager>>,
    space_path: String,
    task_id: String,
    to_stage: String,
) -> Result<MoveTaskOutcome, TasksError> {
    move_task_inner(
        state.inner(),
        sm.inner(),
        batched.inner(),
        wm.inner(),
        &space_path,
        &task_id,
        &to_stage,
    )
    .await
}

/// [`move_task`]'s testable core (the [`start_task_session_inner`] /
/// [`edit_task_core`] precedent — `tauri::State` has no public constructor, so the
/// command is one call and everything the wire does is reachable from a `#[tokio::test]`).
///
/// THREE effects, in this order, and the order is load-bearing:
///
///  1. read the FROM stage and the card's links — BEFORE the write erases the first;
///  2. the move, one lock, one read of the destination;
///  3. the two INDEPENDENT post-acts: the `compact` boost when `onEnter` says so, and the
///     Archive cascade when the destination is the Archive.
///
/// Step 3's two arms are independent and neither is derived from the other — a column can
/// be `auto` and named `archive` by the person who drew the edge, and then both fire — and
/// BOTH run after step 2's `spawn_blocking` has returned, which is the module rule: the
/// move's storage guard is dropped by then, and the `&self` `Db` verbs the cascade calls
/// would otherwise HANG rather than fail.
pub(crate) async fn move_task_inner(
    db: &Arc<Db>,
    sm: &Arc<SessionManager>,
    batched: &Arc<BatchingPersistence>,
    wm: &Arc<WorkerManager>,
    space_path: &str,
    task_id: &str,
    to_stage: &str,
) -> Result<MoveTaskOutcome, TasksError> {
    // The FROM stage must be read BEFORE the write erases it, and the links with
    // it — that pair is what `pick_compact_target` chooses against. It is a
    // separate lock from the move's, and that is fine: the numbering invariant
    // in `Db::create_task` is the one ADR 0090 cares about, and a read that only
    // feeds a note cannot corrupt it.
    let (from_stage, links): (Option<String>, Vec<TaskSessionRow>) = {
        let db_read = db.clone();
        let task_id_read = task_id.to_string();
        board_call(
            tauri::async_runtime::spawn_blocking(move || {
                let from_stage = db_read.get_task(&task_id_read)?.map(|task| task.stage_slug);
                let links = db_read.task_sessions(&task_id_read)?;
                Ok::<_, crate::storage::BoardError>((from_stage, links))
            })
            .await,
        )?
    };
    let outcome = {
        let db_move = db.clone();
        let space_move = space_path.to_string();
        let task_move = task_id.to_string();
        // Cloned, not moved: `to_stage` is read again below for the handoff
        // sentence, and the sentence must name the stage the card actually
        // landed in — the same string, validated by the write.
        let stage_move = to_stage.to_string();
        board_call(
            tauri::async_runtime::spawn_blocking(move || {
                // `MoveAuthor::Person`, and it is the door that makes it that and
                // not a judgement about trust: this is the IPC command a human drag
                // arrives on, and D11 keeps a person unrestricted by the forward
                // gate. The Strict gate above this call still binds a drag.
                db_move.move_task(&space_move, &task_move, &stage_move, MoveAuthor::Person)
            })
            .await,
        )?
    };

    // The second effect, beside the first and NOT instead of it: arriving in the Archive
    // archives the card's Sessions. The cascade's ANSWER is now a diagnostic and not the
    // definition of the field below it — it counts the LINK ROWS the flag ran through, so
    // reading the field off it made a card that did arrive and had nothing linked report
    // the opposite of the truth, and a card whose flag step panicked report it too. The
    // field is the ARRIVAL FACT from storage; the count goes to the debug log, where a
    // support log is grepped by id, which is the same reason the cascade's own failures
    // are logged with the id in them.
    if outcome.archives {
        let flagged = archive_linked_sessions(db, batched, wm, sm, &links).await;
        debuglog::log(&format!("archive cascade: {flagged} link(s) for {task_id}"));
    }

    // The destination slug for the handoff sentence is the one the CALLER
    // supplied: `move_task` validated it against this Space's `stages` rows
    // before writing, so naming it is naming a stage that exists. A slug is what
    // a stage is addressed by below this layer, so the text is accurate whether
    // or not the row's `label` differs from it.
    // The boost's answer arrives as TWO mutually exclusive fields, and the
    // exclusivity is a contract and not a coincidence: `Boost` maps to exactly one
    // of them on every arm, and the frontend relies on it to keep one
    // `role="alert"` per surface. `Delivered` and `NothingOwed` both render nothing
    // today — see `Boost::NothingOwed` for why that silence is #54/#55's to settle.
    let (boost_note, boost_error) = if outcome.on_enter == "compact" {
        match compact_linked_session(sm, from_stage.as_deref(), to_stage, &links).await {
            Boost::Delivered | Boost::NothingOwed => (None, None),
            Boost::NothingToCompact => (Some(NO_LIVE_SESSION.to_string()), None),
            Boost::Failed(e) => (None, Some(e)),
        }
    } else {
        (None, None)
    };
    Ok(MoveTaskOutcome {
        on_enter: outcome.on_enter,
        boost_note,
        boost_error,
        // The ARRIVAL FACT, straight from storage, and NOT a reading of the cascade
        // above: `outcome.archives` is `is_archive_slug(to_stage)` evaluated on the
        // slug the write landed on, so the field answers the question its name asks
        // ("did this move arrive in the Archive?") on every arm — including the one
        // with no linked Session, and the one where the flag step panicked.
        archived: outcome.archives,
    })
}

/// Deliver (or decline to deliver) a `compact` stage's boost.
///
/// Returns the boost's own [`Boost`], never an `Err`: the card moved, and a failure to
/// boost is a fact about the boost. The CALLER flattens it into the DTO's two fields.
async fn compact_linked_session(
    sm: &Arc<SessionManager>,
    from_stage: Option<&str>,
    to_stage: &str,
    links: &[TaskSessionRow],
) -> Boost {
    // `None` is "no link at all", and this arm deliberately renders NOTHING.
    // `pick_compact_target`'s own doc says `None` is what SURFACES
    // `NO_LIVE_SESSION`, and `commands/tasks/tests/board.rs`'s
    // `pick_compact_target_prefers_the_link_at_the_stage_being_left` asserts the DOC's
    // reading while the code asserts the opposite. That disagreement is real, it is
    // unresolved, and cards #54/#55 own it. Do NOT "fix" it here: do not change
    // `pick_compact_target`, do not change that test, and do not turn this arm into
    // `Some(NO_LIVE_SESSION)`. `Boost::NothingOwed` keeps the disagreement visible in
    // the type instead of in a comment a later editor can delete.
    let Some(chosen) = pick_compact_target(from_stage, links) else {
        return Boost::NothingOwed;
    };
    let instructions = handoff_instructions(from_stage, to_stage);
    match sm
        .compact_session(&chosen.session_id, Some(instructions))
        .await
    {
        // `Ok(true)` means the frame was SENT, not that a summary exists — spec
        // §5's caveat 1. The outcome rides `compaction_start` / `compaction_end`,
        // so this command never reports a summary it does not have.
        Ok(true) => Boost::Delivered,
        Ok(false) => Boost::NothingToCompact,
        Err(e) => Boost::Failed(e.to_string()),
    }
}

/// Rewrite the within-column order of one Space's cards, in one pass.
///
/// THE OTHER DRAG VERB (spec §3): `move_task` is the CROSS-column drag (writes
/// `stage_slug`, runs `on_enter`), this is the WITHIN-column drag (writes
/// `sort_order` and nothing else). `task_ids` is the column's whole visible slice
/// in its new order and the slice index becomes each card's stored position — so
/// this layer must NOT sort, dedupe or otherwise tidy the list; the order it is
/// handed IS the order that lands.
///
/// `stage_slug` scopes the write: a card that is not in that column of that Space
/// is refused by name (`not_found`) rather than silently repositioned, because
/// `tasks.id` is a global key and a caller CAN hand back a card from another
/// column or another Space (ADR 0090 — no foreign key, by design).
///
/// Not mirrored by any harness tool, deliberately: within a column, position is
/// not evidence (ADR 0075), so the model has no reason to see it. That is an
/// absence of TOOL surface, not of persistence.
#[tauri::command]
pub async fn reorder_tasks(
    state: State<'_, Arc<Db>>,
    space_path: String,
    stage_slug: String,
    task_ids: Vec<String>,
) -> Result<(), TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.reorder_tasks(&space_path, &stage_slug, &task_ids)
        })
        .await,
    )
}

/// Link a Session to a card. `stageSlug: None` records the card's CURRENT stage.
///
/// Storage does an `INSERT OR IGNORE`, so the FIRST link wins: the stage it
/// recorded is the stage a later `compact` moves from, and overwriting it would
/// silently re-point the handoff.
#[tauri::command]
pub async fn link_session(
    state: State<'_, Arc<Db>>,
    task_id: String,
    session_id: String,
    stage_slug: Option<String>,
) -> Result<(), TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.link_session(&task_id, &session_id, stage_slug.as_deref())
        })
        .await,
    )
}

/// The **Task badge** for every **Session** that has one: the per-Space
/// `tasks.number` of the most recently LINKED Task that still resolves.
///
/// App-wide and NOT per-Space, and that is the whole design (spec D3): the badge
/// also renders on Settings → **Detached sessions**, whose Spaces have no tab and
/// therefore no loaded board. One row per Session, so the frontend holds one map
/// and pays ONE round trip at boot — never one per Space tab.
///
/// The shape is [`get_board`]'s: `State<'_, Arc<Db>>` alone, no
/// `Arc<SessionManager>` — this read touches no Session, starts nothing and
/// compacts nothing, so it goes through [`board_call`] like the read it is the
/// mirror of.
#[tauri::command]
pub async fn task_numbers(state: State<'_, Arc<Db>>) -> Result<Vec<TaskNumberRow>, TasksError> {
    let db = state.inner().clone();
    board_call(tauri::async_runtime::spawn_blocking(move || db.task_numbers()).await)
}

// ── issue #179 — the configurable Stage (spec §4/§4.1/§5, ADRs 0098 + 0099) ──
//
// The board's columns stop being frozen data. Six verbs edit a Stage row, and one
// per-Space flag decides whether the graph those rows describe is advice or a
// rule. SEVEN of the eight take ONLY `Arc<Db>` — none of them starts or compacts a
// Session, so none of them needs `Arc<SessionManager>`. The eighth is
// [`delete_stage`], which grew the `SessionManager`, the `BatchingPersistence` and the
// `WorkerManager` with ADR 0124's Archive cascade: relocating a column's cards INTO the
// Archive archives their Sessions, and that act needs all three. The file's "entries
// needing a second managed type" note is therefore true of `move_task`,
// `start_task_session` and `delete_stage` — three, not the two it originally named.

/// Add a column to one Space's board.
///
/// The slug is DERIVED HERE, before the blocking hop: label→slug is text mangling
/// and `storage/db.rs` has no business owning a display-string rule (the
/// `require_title` precedent, one file over). The derivation is the whole reason a
/// collision is possible at all, so the storage layer's refusal names the slugs
/// that ARE taken rather than suffixing — a silent `spike-2` is a slug nobody typed
/// (spec §5).
///
/// `skill` is the ADR 0098 launch Skill: the `$name` a Session started from this
/// column loads. `None` (or `null` from the wire) means the column launches
/// nothing, which is the state every pre-#179 column is in.
#[tauri::command]
pub async fn create_stage(
    state: State<'_, Arc<Db>>,
    space_path: String,
    label: String,
    skill: Option<String>,
) -> Result<StageRow, TasksError> {
    let slug = stage_slug_from_label(&label);
    if slug.is_empty() {
        // Refused HERE so the sentence is about the label the user typed rather
        // than about a slug they never saw. Storage refuses an empty slug too — it
        // is the last writer and cannot trust its caller to have mangled text —
        // so this early return is a nicer message, not the only guard.
        return Err(TasksError::Other(
            "cannot create a stage from this label".to_string(),
        ));
    }
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.create_stage(&space_path, &slug, &label, skill.as_deref())
        })
        .await,
    )
}

/// Rename a column's LABEL. The slug is FROZEN (spec §5) — see
/// `Db::rename_stage` for why writing the key would orphan every card in it.
#[tauri::command]
pub async fn rename_stage(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slug: String,
    label: String,
) -> Result<StageRow, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || db.rename_stage(&space_path, &slug, &label))
            .await,
    )
}

/// Set or clear the Skill a Session started from this column loads (ADR 0098).
///
/// `skill: None` clears it to NULL. This is the write that replaces
/// `lib/taskPrompt.ts`'s `TASK_LAUNCH_MODES` switch — the reason that constant was
/// deleted rather than kept as a fallback is ADR 0098's, and in short: two
/// authorities deciding one question, and the database was already winning.
#[tauri::command]
pub async fn set_stage_skill(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slug: String,
    skill: Option<String>,
) -> Result<StageRow, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.set_stage_skill(&space_path, &slug, skill.as_deref())
        })
        .await,
    )
}

/// Set one column's outgoing transitions (ADR 0099) AND their edge labels.
/// `slugs` is the button-render order and arrives verbatim — this layer does not
/// sort, dedupe or filter it, because a dropped destination is a workflow that
/// shrank; `Db::set_stage_next` refuses an unknown slug or a self-loop by name.
///
/// An EMPTY `slugs` is a meaningful write, not a no-op: it stores `[]`, which means
/// "this column leads nowhere" — distinct from NULL's "unconfigured, unconstrained".
///
/// `outcomes` is POSITIONAL to `slugs` — `outcomes[i]` is the NAME of the edge
/// `slugs[i]`, and a `null` element means that edge carries no label — and it must
/// be the SAME LENGTH, which `Db::set_stage_next` refuses as
/// `BoardError::EdgeOutcomeCount` before it writes either column. The two lists are
/// written in ONE statement precisely so they cannot be observed disagreeing.
///
/// The argument is REQUIRED at this layer (no `#[serde(default)]`, no `Option`) even
/// though every caller today passes all-`null`: a Tauri argument that is absent
/// because a caller forgot it is indistinguishable from one that was deliberately
/// left out, and the difference is "the labels are cleared" versus "the labels are
/// unchanged" — a half-set, which is the state this feature refuses everywhere
/// (see [`require_position_pair`]). The OPTIONALITY lives one layer up, in
/// `store/tasks.ts`'s `outcomes = []` default, where a caller that has no labels to
/// write is a caller that can say so.
#[tauri::command]
pub async fn set_stage_next(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slug: String,
    slugs: Vec<String>,
    outcomes: Vec<Option<String>>,
) -> Result<StageRow, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.set_stage_next(&space_path, &slug, &slugs, &outcomes)
        })
        .await,
    )
}

/// Turn one column's auto-advance flag on or off (the workflow-graph work).
///
/// ON means a card launched on this column advances itself when its Session
/// settles; the editor's per-node switch writes it and nothing else does. The
/// flag is stored and read back — the runtime that acts on it is
/// `advanceWorkflowChainOnSettle` in `src/store/workflowChain.ts`, which reads the
/// flag off the board slice and drives the hop, so
/// this command is deliberately the only side effect.
///
/// A `bool` and not an `Option`: the column is `NOT NULL DEFAULT 0`, so the wire
/// has exactly two states and `false` is one of them. Compare
/// [`set_stage_prompt_prefix`] below, which is optional precisely because absence
/// is a distinct state there.
#[tauri::command]
pub async fn set_stage_auto(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slug: String,
    auto: bool,
) -> Result<StageRow, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || db.set_stage_auto(&space_path, &slug, auto))
            .await,
    )
}

/// Set or clear one column's extra prompt, prepended before its Skill launch.
///
/// `prompt_prefix: None` clears it to NULL, and that is why the parameter is
/// optional rather than a plain `String`: a prefix a person typed by mistake has
/// to be removable, which is `set_stage_skill`'s reason for the same shape and
/// the gap `set_stage_next`'s plain `Vec` left behind (a configured graph cannot
/// be un-configured). An EMPTY string is a stored value, not a clear — it
/// round-trips as `""` while NULL stays the only "no extra prompt" state.
///
/// The text goes to storage verbatim; this layer does not trim, template or
/// interpret it.
#[tauri::command]
pub async fn set_stage_prompt_prefix(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slug: String,
    prompt_prefix: Option<String>,
) -> Result<StageRow, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.set_stage_prompt_prefix(&space_path, &slug, prompt_prefix.as_deref())
        })
        .await,
    )
}

/// The half-set refusal, split out so it is testable without `State` (the
/// [`require_artifact_key`] / [`patch_field`] precedent: a wire-only verdict lives
/// where the wire's shape is visible, and it is re-runnable from the core).
///
/// The two coordinates arrive as two `Option<f64>`s because JSON has no tuple
/// type — that is the ONE place the half-set is expressible in this feature, and
/// it is refused HERE, before a worker thread is spent and before a connection is
/// opened. `Some(x), None` is not a position: a node is a BOX, and a renderer
/// handed half a coordinate has to invent the other half, which is the
/// invented-state move `stages.prompt_prefix`'s and `spaces.auto_max_steps`'s
/// missing SQL `DEFAULT`s each refuse. `None, None` is a real answer — "not
/// hand-arranged, dagre owns this node" — so the two `None`s are accepted and the
/// two mixed spellings are not.
///
/// Storage does not need this check and does not have it: `Db::set_stage_position`
/// takes ONE `Option<(f64, f64)>`, so a half-pair has no spelling at that layer.
/// The refusal is here because this is the only door where the shape can arrive.
///
/// Rides `TasksError::Other`, and that is the considered choice rather than the
/// cheap one. `agent/errors.rs` is baselined at exactly its current code-line
/// count and the size ratchet refuses it growing by ONE line, so a dedicated kind
/// would need a `--update` diff against a ledger this change has no business
/// touching — and `kind()` exists to be BRANCHED on, which nothing does here:
/// `store/tasks.ts` reverts an optimistic paint on ANY rejection kind. The
/// sentence names both values, which is the whole answer a caller needs.
fn require_position_pair(x: Option<f64>, y: Option<f64>) -> Result<Option<(f64, f64)>, TasksError> {
    match (x, y) {
        (Some(x), Some(y)) => Ok(Some((x, y))),
        (None, None) => Ok(None),
        (x, y) => Err(TasksError::Other(format!(
            "a stage position must set BOTH coordinates or NEITHER — \
             got x={x:?} and y={y:?}"
        ))),
    }
}

/// Set or clear one column's **position on the Workflows canvas** — the
/// hand-arranged layout, so a node a person dragged stays where they put it.
///
/// `x`/`y` are canvas coordinates and `NaN`-free `f64`s; `None` for BOTH clears
/// the pair to NULL, which is the ONLY spelling of "not hand-arranged" and hands
/// the node back to dagre. `0.0` is NOT that: it is a node someone pinned to the
/// origin, and the two are distinct stored states the canvas must not collapse
/// (the `null` ≠ `0` rule every nullable column in this file stands on).
///
/// ONE command for the PAIR, and that is the design rather than a convenience:
/// two setters would make a half-positioned node reachable by a caller that
/// painted one coordinate mid-drag, and a half-positioned node is a lie about
/// where a box is. See [`require_position_pair`] for the refusal and
/// `Db::set_stage_position` for the type-level half of the same rule.
///
/// Answers the stored `StageRow` like the Stage verbs beside it, so the canvas
/// updates the node from this call rather than from a second round trip. A slug
/// the Space does not have is refused BEFORE the write, naming the valid slugs.
#[tauri::command]
pub async fn set_stage_position(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slug: String,
    x: Option<f64>,
    y: Option<f64>,
) -> Result<StageRow, TasksError> {
    // Refused BEFORE the hop, so a half-set pair spends no worker thread and
    // opens no connection — the `write_artifact` / `create_task` pre-flight shape.
    let position = require_position_pair(x, y)?;
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.set_stage_position(&space_path, &slug, position)
        })
        .await,
    )
}

/// Rewrite the board's column order in one pass.
///
/// `slugs` is the board's whole visible slice in its new order and the index
/// becomes each column's stored `sort_order`, so this layer must NOT sort, dedupe
/// or tidy it — the order it is handed IS the order that lands. The fourth instance
/// of the verb (`reorder_spaces` / `reorder_sessions` / `reorder_tasks` / this) and
/// it follows `reorder_spaces`: an unknown slug is a silent no-op, because the
/// editor passes every column it shows.
///
/// Writes `sort_order` ONLY. ADR 0099 splits the two questions on purpose —
/// `sort_order` is "where does this render", `next_slugs` is "what may a Task go to
/// next" — and neither is derived from the other, so a drag that reorders columns
/// cannot quietly change which drags are legal.
#[tauri::command]
pub async fn reorder_stages(
    state: State<'_, Arc<Db>>,
    space_path: String,
    slugs: Vec<String>,
) -> Result<(), TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || db.reorder_stages(&space_path, &slugs)).await,
    )
}

/// Delete a column, optionally relocating its cards first.
///
/// `relocate_to` is the parameter that makes the editor's "where do these cards
/// go?" step answerable in one round trip: `None` with cards inside is the
/// refusal (naming the count and the slugs available), `Some(slug)` is the bulk
/// relocation. The relocation is ONE `UPDATE` inside the delete's transaction and
/// NEVER a `move_task` per card — `move_task` reads the destination's `on_enter`
/// and the boost happens in THIS layer, so reusing it here would fire one
/// compaction per card as a side effect of deleting a column (spec §4.1 spells the
/// asymmetry out because reusing the verb reads like good deduplication).
///
/// THE VERB STILL RETURNS `()` TO THE WIRE, AND THAT IS NOT WHAT IT DOES. It returns
/// `()` because there is no `MoveOutcome` to report — the relocation deliberately never
/// runs a destination's `on_enter`, so the payload a `move_task` would answer with does
/// not exist here, and `store/tasks.ts` has one shape for a delete and one for a drag.
/// What it does internally is the Archive cascade: storage answers the ids the bulk
/// `UPDATE` moved (only its own `WHERE` knows the set), and when those cards landed in
/// the Archive every Session linked to any of them is flagged archived and the live ones
/// are closed ([`archive_relocated_cards`]). An act with nothing to report is still an
/// act, and a `()` that hid it would be the silent-green shape this repo keeps
/// documenting — so the ids are consumed here rather than mapped away.
///
/// The cascade is NOT a per-card `move_task` and cannot become one: it flags and closes,
/// it never reads an `on_enter`. That reasoning rests on the SHAPE, not on a test — the
/// cascade reaches the cards through `Db::task_sessions`, not through the move verb — and
/// the shape has two guards, neither of which establishes it on its own.
/// `the_relocation_cannot_return_a_boost_outcome` pins that this command answers
/// `Result<(), TasksError>`, so a `MoveTaskOutcome` (and the boost note it carries) is
/// UNREPRESENTABLE on the signature.
/// `a_relocation_into_a_compact_column_owes_no_compaction` is the behavioural one, and
/// what it pins is the DB FINGERPRINT of the shape: a per-card `move_task` re-runs the
/// whole storage verb per card and so STAMPS each card's `updated_at`
/// (`storage/db/tasks.rs::move_task`'s single `UPDATE tasks SET stage_slug, updated_at`
/// is the ONE thing that verb writes; `task_sessions`'s ONE statement is
/// `storage/db/board.rs::link_session`'s `INSERT OR IGNORE`, and its `session_id`
/// `ON DELETE CASCADE` can drop a row when a Session is deleted — a path
/// `commands/tasks.rs` never takes), while the bulk `UPDATE` a
/// delete is deliberately does not — under the planted per-card loop that test reddens on
/// `updated_at` and only there. It RECORDS, with its measurements, that the compaction
/// frame itself is an UNPINNED GAP at this layer (nothing a command-layer test can build
/// makes a Worker both live and past its `start` read), so no test in this repo proves the
/// compaction is never FIRED — not even the storage twin whose `task_sessions(card).len()`
/// reads link rows and so cannot see a compaction that wrote none — and no test here proves
/// more than that nothing would have owed one.
#[tauri::command]
pub async fn delete_stage(
    state: State<'_, Arc<Db>>,
    sm: State<'_, Arc<SessionManager>>,
    batched: State<'_, Arc<BatchingPersistence>>,
    wm: State<'_, Arc<WorkerManager>>,
    space_path: String,
    slug: String,
    relocate_to: Option<String>,
) -> Result<(), TasksError> {
    delete_stage_inner(
        state.inner(),
        sm.inner(),
        batched.inner(),
        wm.inner(),
        &space_path,
        &slug,
        relocate_to.as_deref(),
    )
    .await
}

/// [`delete_stage`]'s testable core (the [`start_task_session_inner`] /
/// [`move_task_inner`] precedent — `tauri::State` has no public constructor, so the two
/// statements the wire runs are reachable from a `#[tokio::test]` only if they live here:
/// the storage verb, and the cascade its relocated ids feed.
///
/// The CASCADE is what makes this worth a core rather than a bare delegation: an
/// implementation that answered `Ok(())` and dropped `relocated` on the floor would keep
/// every storage test green and archive nothing.
/// Do NOT cite the two guards in `commands/tasks/tests/stages.rs` as the reason that
/// mutation is caught — that claim was measured FALSE, in the direction that matters, and
/// it is why this sentence no longer names them. `the_relocation_cannot_return_a_boost_outcome`
/// is green under it (the signature never changes), and
/// `a_relocation_into_a_compact_column_owes_no_compaction` is green under it too, because
/// that test drives the very core this one is: with nothing to cascade it asserts nothing
/// about the cascade, so it passes vacuously on a core that archives nothing. What catches
/// the dropped `relocated` is the archive cascade test itself,
/// `tests/archive.rs::delete_stage_relocating_into_the_archive_flags_the_moved_cards_sessions`.
/// A guard that is green under the mutation it names is worse than no guard, so the
/// ownership here is named test by test rather than summed up as "the guards".
pub(crate) async fn delete_stage_inner(
    db: &Arc<Db>,
    sm: &Arc<SessionManager>,
    batched: &Arc<BatchingPersistence>,
    wm: &Arc<WorkerManager>,
    space_path: &str,
    slug: &str,
    relocate_to: Option<&str>,
) -> Result<(), TasksError> {
    // Cloned TWICE rather than moved: the cascade below needs an `Arc<Db>` of its own, and
    // it must run AFTER this closure returns — the delete's storage lock has to be
    // released before the cascade's `&self` reads, because the mutex is not reentrant.
    let db_cascade = db.clone();
    let db_delete = db_cascade.clone();
    let space_move = space_path.to_string();
    let slug_move = slug.to_string();
    let relocate_move = relocate_to.map(str::to_string);
    let relocated = board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db_delete.delete_stage(&space_move, &slug_move, relocate_move.as_deref())
        })
        .await,
    )?;
    // AFTER the hop, so the delete's storage lock is released — the cascade's link read
    // calls `&self` `Db` verbs and the connection mutex is not reentrant. Empty unless
    // the destination was the Archive, which is what makes this call free on every other
    // relocation.
    archive_relocated_cards(&db_cascade, batched, wm, sm, relocated).await;
    Ok(())
}

/// The Strict-workflow opt-in (ADR 0099): does this Space's transition graph BIND
/// its drags, or only describe them?
///
/// Lands in THIS file rather than `commands/spaces.rs` even though it writes the
/// `spaces` table, because it is the board's toggle: it gates `move_task`, it
/// co-terminates with the Stage commands it configures (the #179 set), and spec §4 spells its
/// signature in the board's command list. Which table a command writes is not what
/// groups commands — what the caller is doing with them is.
///
/// Not `board_call`: the storage call answers `DbError`, not `BoardError`, and
/// `board_call` is typed to the latter. The `Result<bool, DbError>` maps by hand,
/// exactly as `commands/spaces.rs` maps the same `Result` from
/// `set_space_trusted`; no `From<DbError> for TasksError` is added, since `tasks`
/// has no blanket `Database(_)` mapping to lean on and inventing one here would put
/// a second error-flattening path in the file. Whether a row matched is a fact the
/// board does not need (a Space with no row is Strict OFF, and the read says so),
/// so the `bool` is dropped on the way out.
#[tauri::command]
pub async fn set_board_strict(
    state: State<'_, Arc<Db>>,
    space_path: String,
    strict: bool,
) -> Result<(), TasksError> {
    let db = state.inner().clone();
    // The `bool` (did a `spaces` row match?) is dropped on the way out: a Space
    // with no row is Strict OFF, and `get_board_strict` says so, so the board has
    // nothing to do with the distinction. Spec §4's signature is `→ ()`.
    db_call(
        tauri::async_runtime::spawn_blocking(move || db.set_board_strict(&space_path, strict))
            .await,
    )
    .map(|_matched| ())
}

/// Read the Strict-workflow flag back (ADR 0099).
///
/// The write alone would leave the flag invisible: the Stage editor's
/// `Strict workflow` Switch has to be SEEDED from the stored value, and a board
/// header's Strict marker reads the same thing. So the read and the enforcement are
/// one contract — `Db::board_strict` keys `spaces` by `space_key` exactly as
/// `move_task`'s gate does, and both answer `false` for a Space with no `spaces`
/// row. The failure that contract prevents is the interesting one: a Switch showing
/// Strict ON over a board whose drags are all accepted.
///
/// The `bool` crosses the wire as a primitive — no board payload changes shape, so
/// no board reader, optimistic write, or reversion moves.
#[tauri::command]
pub async fn get_board_strict(
    state: State<'_, Arc<Db>>,
    space_path: String,
) -> Result<bool, TasksError> {
    let db = state.inner().clone();
    db_call(tauri::async_runtime::spawn_blocking(move || db.board_strict(&space_path)).await)
}

// ── The per-Space auto-chain guards ─────────────────────────────────────────
//
// TWO commands, and they are the wire half of `Db::auto_guards` /
// `Db::set_auto_guards` — the same `db_call` family as the Strict pair above,
// because the storage calls answer `DbError` (they read and write `spaces`) and
// `board_call` is typed to `BoardError`.
//
// They exist BEFORE the runtime that acts on them, and that ordering is the point:
// a column flagged `auto` advances its own card when its Session settles, which is
// an unattended chain of LLM Sessions, which is an unbounded spend risk. The guards
// ship first so the runtime has a bound to read the day it is written. Neither
// command here interprets a guard — the numbers store and read back, and the
// auto-advance task compares them against its own chain.
//
// THE RUN RECORD IS A COMMAND NOW, and the two below are why this paragraph used
// to say the opposite. `Db::workflow_run_step` / `_close` shipped as
// `Db` verbs with NO command layer, on the argument that the auto-advance runtime
// would reach them in-process through `Arc<Db>` like every other verb. That
// argument had one false premise: the runtime is TypeScript, so it reaches the
// table over IPC or not at all — and a step bound and a USD ceiling written
// through a table nothing can write are a guard that cannot be enforced. See the
// section under [`workflow_run_step`] for what that reversal costs.

/// Read one Space's auto-chain guards (the step bound and the cost ceiling).
///
/// The guard editor's mount fetch, and it has to be a fetch and not a board field
/// for the same reason `get_board_strict` is one: the editor must be SEEDED from the
/// value the enforcement will read, or a Space can display a bound the runtime never
/// sees. Both go through `Db`'s one key rule (`space_key`, raw fallback), so the two
/// cannot disagree.
///
/// THREE states arrive and all three are meaningful, which is why the return is a
/// struct of two `Option`s and not two plain numbers: `None` is "not configured", so
/// the shipped fallback governs; `Some(0)` / `Some(0.0)` is "configured, and the
/// answer is no chaining / no spend"; and a Space with no `spaces` row answers the
/// first, not an error (the `board_strict` shape — absence is an answer in this
/// family). Collapsing the first into the second would render every Space in the app
/// as having auto-chaining switched off.
#[tauri::command]
pub async fn get_auto_guards(
    state: State<'_, Arc<Db>>,
    space_path: String,
) -> Result<AutoGuards, TasksError> {
    let db = state.inner().clone();
    db_call(tauri::async_runtime::spawn_blocking(move || db.auto_guards(&space_path)).await)
}

/// Set or clear one Space's auto-chain guards.
///
/// Both parameters are optional so each guard is CLEARABLE as well as settable, and
/// that is the deliberate difference from [`set_stage_next`], whose plain `Vec` is
/// the recorded known gap (a configured value can never be un-configured, because
/// `[]` and NULL are unrecoverable from each other). `None` writes NULL, i.e. "fall
/// back to the shipped default" — which is NOT the same as `Some(0)`, i.e. "this
/// Space's bound is zero". An editor's Clear button reaches the first and its
/// "switch it off" reaches the second, and the two must not meet in this layer.
///
/// Not `board_call`: the storage call answers `DbError`, not `BoardError`, exactly as
/// [`set_board_strict`] above, and for the identical stated reason — the guards ride
/// the `spaces` table. `DbError` has no absence cases to preserve, so `db_call`'s
/// two-layer flattening to `Other` is the whole mapping; no `From<DbError> for
/// TasksError` is added here.
///
/// The `Ok(())` return drops nothing worth dropping: a Space with no `spaces` row is
/// a silent no-op at the verb (a settings edit must not fabricate a bookkeeping row),
/// and the read answers the only follow-up question for either case.
#[tauri::command]
pub async fn set_auto_guards(
    state: State<'_, Arc<Db>>,
    space_path: String,
    max_steps: Option<i64>,
    ceiling_usd: Option<f64>,
) -> Result<(), TasksError> {
    let db = state.inner().clone();
    db_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.set_auto_guards(&space_path, max_steps, ceiling_usd)
        })
        .await,
    )
}

// ── The `workflow_runs` record: what a chain counts itself against ──────────
//
// TWO commands, the wire half of `Db::workflow_run_step` / `_close`, and the third
// `db_call` family in this file for the same stated reason: the
// storage verbs answer `DbError` (a table of their own, no `BoardError` anywhere)
// and `board_call` is typed to the latter.
//
// WHY THEY ARE COMMANDS AND WHY THAT REVERSES A DECISION. This section did not
// exist one commit ago — the verbs shipped with no command layer and a test pinned
// the absence, on the argument that the auto-advance runtime would reach them
// in-process. The runtime is TypeScript. It reaches the database through this file
// or not at all, so the guard the earlier task built (a step bound, a USD ceiling)
// was a number in a table no caller could reach. A guard nothing can write is not a
// guard, so the wire exists now and the absence pin is gone.
//
// WHAT THAT COSTS, stated rather than glossed: two more commands to keep honest,
// and one of them (`workflow_run_step`) is called once per auto-advance. They are
// also the ONLY commands here whose caller is not a person. The board's other
// commands answer a click; these answer a
// settle-handler, which is why none of them refuses anything on the record's own
// account — a bookkeeping
// failure must never fail a Session, and every absence in this family is an `Ok`
// with a `None` or a silent no-op inside it. That leniency is `Db`'s, inherited
// verbatim, and it is the reason a caller must not read `Ok(())` from the close as
// "a chain was closed". (`workflow_run_step` now DOES refuse — a `space_path` that
// is not the card's, and a card that does not exist. Those are not absences, they
// are arguments that lied; see the command.)
//
// WHY THERE IS NO `workflow_run_open` ANY MORE. The family used to have a third
// command and a `Db` verb behind it, both DEAD: the runtime asks no "is this card
// mid-chain" question, because `workflow_run_step` IS the upsert — opening a chain
// when none is open is what the step verb does — so the read had nothing to decide.
// It survived the consumer gate because that gate counts a wrapper's own
// `invoke("workflow_run_open")` literal as the consumer, i.e. a command could pay
// for its own registration by exporting a function nobody called. That is the gate's
// own failure mode one layer up, and the fix here is the deletion, not an allowlist
// entry. `scripts/check-commands.sh` is green with BOTH counts down, and the `Db`
// verb went with it rather than staying as an unread read.
//
// NO UI READS EITHER OF THESE and that is deliberate in the other direction: the
// wrappers
// in `src/lib/tauri/commands/tasks.ts` are the runtime's, and
// `scripts/check-commands.sh` — which refuses a registered command with no
// consumer — is green because those wrappers are literal `invoke` call sites. There
// is no store action for either of them, and the wrapper module's section header says
// why: this is per-run bookkeeping, not board-slice state.

/// Record ONE auto-advance, opening a chain if none is open (the upsert), and
/// answer with the VERDICT: the row after the write, plus whether the chain may
/// take another step.
///
/// The return type is [`AdvanceVerdict`] and not the bare row, and that is a
/// deliberate correction rather than an enrichment. The verdict's two bounds come
/// from `spaces.auto_max_steps` / `spaces.auto_ceiling_usd` and from two shipped
/// fallbacks, and the fallbacks are Rust-only ON PURPOSE — they are deliberately not
/// copied into the TypeScript mirror, because a policy number duplicated across the
/// wire is a policy number that drifts. So the caller cannot answer "is this chain
/// over budget?" for itself, and a command that returned only the row asked it to.
/// The decision is made in `storage/db/workflow_runs.rs`, beside the constants it
/// reads, and this layer forwards it. `Db::workflow_run_step`'s own doc gives the
/// rules (`NULL` ≠ `0`, `>` on the post-increment step count, `>=` on
/// `cost_usd` with `NULL` never tripping); none is restated here, because a second
/// copy of a guard rule is the thing this change exists to stop producing.
///
/// What the caller gets, in one sentence: `advance` is the only field it must
/// obey, and `stop` / `maxSteps` / `ceilingUsd` are what let it say WHY in words a
/// person can act on — the settle-handler has no other way to know that the bound
/// it hit was 20 rather than the 1 the Space configured, or that the ceiling it is
/// citing is one the chain's own cost reports cannot reach.
///
/// `cost_delta_usd` is optional and the two arms are NOT interchangeable — this is
/// ADR 0082's `NULL` ≠ `0.0` discipline on the column a spend ceiling is compared
/// against:
///   - `None` → `cost_usd` is not mentioned at all. A step whose Session reported
///     no figure neither sets nor erases the stored figure;
///   - `Some(x)` → `COALESCE(cost_usd, 0.0) + x`, which SETS the column on the
///     first figure and ADDS to every later one.
///
/// A plain `f64` here would have been the bug: the runtime would have to send
/// `0.0` for "unknown", the column would never be NULL, and a chain that never
/// reported a cost would read as a genuinely free one — under the ceiling forever.
///
/// Takes `space_path` where [`workflow_run_close`] does not, on two counts. The
/// INSERT arm needs a Space to mint a row (the table stores the Space so a run is
/// readable without joining through a `tasks` row), and since the verdict landed it
/// is ALSO the key the guard read looks the Space's bounds up by — so a caller that
/// passed something other than the card's real Space would get a verdict computed
/// from another Space's budget, or from the fallbacks.
///
/// WHICH IS WHY THIS LAYER NO LONGER DECIDES WHAT TO DO WITH IT. The verb refuses a
/// `space_path` that is not the card's own (both sides canonicalised through
/// `space_key`, so two spellings of one folder are not a mismatch) and stores the
/// canonicalised form, so the audit column and the bound the verdict cites cannot
/// disagree about which Space the run belongs to. `Db::workflow_run_step` gives the
/// reasoning and the three tests that pin it; the point for this layer is that the
/// argument is CHECKED rather than believed, so the wire cannot be used to shop for
/// a cheaper budget. A refusal arrives as an `other` — `DbError`'s `Io` arm maps
/// there, and the settle-handler already survives a rejected step (it records no
/// step and stops).
#[tauri::command]
pub async fn workflow_run_step(
    state: State<'_, Arc<Db>>,
    space_path: String,
    task_id: String,
    cost_delta_usd: Option<f64>,
) -> Result<AdvanceVerdict, TasksError> {
    let db = state.inner().clone();
    db_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.workflow_run_step(&space_path, &task_id, cost_delta_usd)
        })
        .await,
    )
}

/// Ask what one Session's `mark_done` claim does to its card - the settle fallback's door.
///
/// The SAME function the model's `mark_done` call runs inside
/// (`agent/host_tools/exec/session.rs`), so the claim and the fallback cannot disagree
/// about the same card. The frontend needs this second door because the instruction that
/// rides the tool result is consumed once, by the turn that produced it: a model that
/// ignores its own tool result leaves nobody to act, and at settle time the renderer
/// cannot answer "did this Session claim?" at all - `beginTurn` withdraws the claimant,
/// the ready-mark feed drops anything older than the last clear, and `ready` is not in
/// `SESSION_COLUMNS` with `SessionRow` crates.io-pinned. Rust can answer it, because
/// `sessions.ready` is its own column.
///
/// `session_id` is the ONLY subject argument, and that is the whole security property,
/// carried over from the host verb: the caller names a Session and nothing else, and the
/// card, the Space, the launching column, the edge and both budgets are all resolved from
/// it in the database. There is no `task_id` to forge and no `space_path` to shop for a
/// cheaper budget - the same hole [`workflow_run_step`] closed when it stopped believing
/// its own `space_path`.
///
/// `cost_delta_usd` is optional and, as in [`workflow_run_step`], the two arms are NOT
/// interchangeable: `None` means the fold adds nothing (the ceiling still runs against
/// spend already banked on the open run), while a `0.0` sent for "unknown" would arm a
/// ceiling permanently that was written to stay unarmed until money appears. The settle
/// handler passes the REAL delta - this is where the ceiling is evaluated, and once this
/// command replaces `workflowRunStep` on that path it is the only ceiling evaluation left.
///
/// `outcome` is deliberately NOT a parameter. It is the name of an edge the model typed
/// into its own `mark_done` call; a settle has no such thing to report, and `None` takes
/// the head edge - which is exactly what the claim did when the model named nothing, so
/// the two doors resolve the same destination for the same card.
///
/// Answers [`AdvanceAdvice`] and not a bare slug, for the reason `AdvanceVerdict`'s doc
/// gives plus one more: the destination is a whole `StageRow` so the launch needs no
/// board slice (`slug`, `label`, `onEnterSkill`, `promptPrefix` from one row - ADR 0098),
/// and the card identity rides because `launchTaskSession` needs a card and a Space and a
/// caller that starts from a `sessionId` has neither.
///
/// Errors ride [`board_call`], because the decider answers `BoardError` - the family the
/// six board verbs answer, which is why no new wire kind appears and no
/// `From<DbError> for TasksError` was invented. The ceiling and the step bound are not
/// errors here; they are fields of a successful answer.
#[tauri::command]
pub async fn workflow_advance_advice(
    state: State<'_, Arc<Db>>,
    session_id: String,
    cost_delta_usd: Option<f64>,
) -> Result<AdvanceAdvice, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || {
            db.workflow_advance_advice(&session_id, None, cost_delta_usd)
        })
        .await,
    )
}

/// Close one card's open chain, recording WHY it stopped.
///
/// `stop_reason` is the caller's word, stored verbatim and never rewritten by a
/// later close (the verb's
/// `WHERE finished_at IS NULL` arm is what makes a repeated close a no-op rather
/// than an edit to the record's only narrative field).
///
/// THE VOCABULARY, CITED RATHER THAN RETYPED. Everything the column legitimately
/// holds comes from four places: [`ChainStop::as_str`] (the four bound/edge
/// spellings — `max_steps`, `cost_ceiling`, `no_next_stage`, `launch_refused`), the
/// literal `"manual"` (a person's column took the card over), the literal
/// `"interrupted"` (a chain a process restart orphaned, written by `Db::open` and by
/// nothing on the wire), and a verbatim `StopReason` from the settle edge
/// (`"cancelled"`, `"max_tokens"`, …) for a turn that never finished. The
/// enumeration that used to sit here named `"steps"` and `"ceiling"`, and NOTHING has
/// ever emitted either — which is exactly why ADR 0119 §3 insists this is ONE
/// vocabulary: a list retyped into prose is a list that drifts, and this one had.
/// `the_chain_stop_spellings_are_frozen` owns the spellings; cite it, do not re-spell
/// it.
///
/// Returns `()` and means it. NOTHING about the outcome is reported, because a
/// chain with nothing to open is ordinary: a card that never auto-advanced and a
/// chain already closed both answer `Ok(())` (the `record_session_cost` shape, and
/// its documented trap — it is the CALLER's job to have opened the run it means to
/// close). That silence is a feature for the settle-handler, which must not fail a
/// Session because the bookkeeping had nothing to do. A caller that needs to know
/// whether its close landed cannot ask this family — the read that used to answer
/// that (`workflow_run_open`, and the `Db` verb behind it) was deleted as dead IPC,
/// because the runtime that would have asked it never does: `workflow_run_step` is
/// the upsert, so a chain either steps or it does not. The record is still readable,
/// just not through a command — read `workflow_runs` where an audit needs it.
#[tauri::command]
pub async fn workflow_run_close(
    state: State<'_, Arc<Db>>,
    task_id: String,
    stop_reason: String,
) -> Result<(), TasksError> {
    let db = state.inner().clone();
    db_call(
        tauri::async_runtime::spawn_blocking(move || db.workflow_run_close(&task_id, &stop_reason))
            .await,
    )
}

// ── Task artifacts (issue #180 D1, spec §1/§2, ADR 0100) ────────────────────
//
// TWO commands, and D1 ships them as a HUMAN surface only: nothing here advertises
// a verb to a model. At the time this was written the missing model-facing half was
// `trait TaskStore`, a `tool_specs()` entry, an `execute_tool` arm and an
// `<artifacts>` launch block, and the block was deferred to the commit that shipped
// the verbs behind it.
//
// ADR 0102 / issue #183 D1 has since taken three of those four away by DELETION and
// supplied the fourth from elsewhere: the trait, the crate's `tool_specs()` entry and
// the crate's `execute_tool` arm are gone from `archimedes-codes-harness` 0.8.0, and the seven
// model-facing verbs are now the DESKTOP's host tools (`agent/host_tools/`), answered
// over one generic `HostToolCall` frame. The `<artifacts>` LAUNCH BLOCK is still not
// shipped and D2 owns it. What is unchanged by all of that is the sentence above:
// THESE TWO COMMANDS advertise nothing to a model. They are the human door, and the
// host tools are a separate door onto the same storage rules.
// `commands/tasks/tests/artifacts.rs::d1_ships_no_model_facing_artifact_verb`
// pins the boundary from the source text, so an early D2 leak is a red test.

/// The artifact markdown ceiling: 256 KB (spec §1).
///
/// A CONST ALIAS of [`Db::MAX_ARTIFACT_MARKDOWN_BYTES`], not a second number.
/// Rust cannot `use` an associated const by path, so this spells it as an alias —
/// the VALUE still comes from storage, so editing storage's cap moves this one and
/// a divergent pair is not constructible. There is ONE cap and it lives in storage,
/// because storage is the single path BOTH doors to `task_artifacts` pass through:
/// this command, and D2's `impl TaskStore for Db`, which the `write_artifact` TOOL
/// reaches through. D1 owned the constant HERE and storage checked nothing, so the
/// tool path had no bound at all — and the bound is not decorative: the document
/// crosses a JSONL pipe on the way to the Worker (the Worker has no `Db`; the
/// Supervisor is the sole SQLite writer, ADR 0025), F1's grounding measured that the
/// crate's stdio JSONL readers carry NO line cap (the 1 MiB guard is the daemon
/// socket, a different transport), so an uncapped `TEXT` is an uncapped FRAME, and
/// the alternative to refusing is a truncated spec that reads as a complete one.
///
/// Modelled on `MAX_IMAGE_BYTES` in `agent/session/mod.rs`. It stays spelled
/// `MAX_ARTIFACT_MARKDOWN_BYTES` in this module so this file's tests and every
/// existing reader keep their name.
pub(crate) const MAX_ARTIFACT_MARKDOWN_BYTES: usize = Db::MAX_ARTIFACT_MARKDOWN_BYTES;

/// Validate an artifact key, or refuse it — never clean it.
///
/// The grammar is `[a-z0-9][a-z0-9-]{0,39}`, and the predicate that decides it is
/// [`Db::artifact_key_is_well_formed`] in storage. This function deliberately does
/// NOT re-spell the character classes: two spellings of one grammar is how a rule
/// with two entry points grows two different answers, and entry points are exactly
/// what it now has. What this wrapper owns is the WIRE TYPE — the same refusal as
/// [`TasksError::BadArtifactKey`], naming the key and the grammar.
///
/// LOAD-BEARING, NOT COSMETIC: a key is interpolated into the `<task>` launch block
/// (ADR 0100). Stated honestly: `src/lib/taskPrompt.ts` runs every key through
/// `escapeAttr`, so an ill-formed key is NOT a live injection hole in that block
/// today. What this rule protects is the INVARIANT the ADR states — keys are
/// grammar-shaped — which the tool's door was not holding, so a model could persist
/// `My Spec` that a person could not, and the next surface that interpolates a key
/// WITHOUT escaping inherits the bug from a row this grammar exists to make
/// impossible. That is also why this rule is a pure PREDICATE where the title rule
/// is a CLEAN-then-refuse — a mangled key is a different key, and silently renaming a
/// document the caller asked for is the same class of lie as writing a title nobody
/// typed. (Both now REFUSE at storage; only one of them also rewrites, and only the
/// title ever did.)
pub(crate) fn require_artifact_key(raw: &str) -> Result<String, TasksError> {
    if Db::artifact_key_is_well_formed(raw) {
        // Rejects, never cleans: the caller's spelling comes back UNCHANGED, which
        // `require_artifact_key_validates_the_grammar` pins for every accepted key.
        Ok(raw.to_string())
    } else {
        Err(TasksError::BadArtifactKey(raw.to_string()))
    }
}

/// The byte-cap check, split out so the refusal is testable without `State`.
///
/// Refused and NEVER truncated. A truncation would read as a complete spec —
/// a document that ends mid-sentence carries no signal that it is incomplete,
/// which is the confident-well-formed-lie shape this repo keeps documenting.
///
/// The NUMBER comes from storage (see [`MAX_ARTIFACT_MARKDOWN_BYTES`]); what lives
/// here is the `TasksError` shape, which carries `size`/`max` a second time as
/// envelope keys so a frontend need not parse prose (ADR 0063).
fn require_artifact_size(markdown: &str) -> Result<(), TasksError> {
    if markdown.len() > MAX_ARTIFACT_MARKDOWN_BYTES {
        return Err(TasksError::ArtifactTooLarge {
            size: markdown.len(),
            max: MAX_ARTIFACT_MARKDOWN_BYTES,
        });
    }
    Ok(())
}

/// [`write_artifact`]'s testable core (the `start_task_session_inner` precedent —
/// `tauri::State` cannot be built in a unit test).
///
/// THREE refusals, in this order, and each one writes NOTHING:
///
///  1. the key grammar ([`require_artifact_key`]) — a key outside the ADR 0100
///     grammar, which the launch block escapes today but must not come to depend on;
///  2. the byte cap ([`require_artifact_size`]) — refused, never truncated;
///  3. a missing Task — the gate below.
///
/// ALL THREE are re-checked by `Db::write_artifact`, and that is now the rule's
/// home rather than a courtesy: D2's `impl TaskStore for Db` is a second door to
/// `task_artifacts` — the one the `write_artifact` TOOL reaches through — and it
/// skipped this function entirely, so for a while the model could persist what the
/// human could not. These pre-checks stay because they answer `TasksError` with the
/// friendlier envelope (the `artifact_too_large` `size`/`max` keys) and because a
/// rejection here never spends a connection; `From<BoardError> for TasksError` maps
/// the storage arms onto the SAME variants and sentences, so the two doors are
/// indistinguishable on the wire.
/// `the_storage_artifact_refusals_keep_the_command_envelope_exactly` pins that
/// equivalence, and `tests/fulcrum_seams.rs` pins the storage half.
///
/// The `get_task` gate is NOT redundant with `Db::write_artifact`'s own refusal,
/// and it is worth saying so because it looks redundant: `task_artifacts.task_id`
/// carries NO foreign key (ADR 0100, for ADR 0090's reason — the board must
/// survive a tab close, so nothing here cascades), so SQLite will not catch a
/// dangling Task id. A missing Task is therefore a deterministic error HERE, at the
/// seam that knows the difference, and ALSO one at the storage layer. Both refuse
/// on purpose: this refusal is what a caller sees, the storage one is what makes
/// the hole impossible to reach through any caller that skips this command. That
/// is `write_task_session_link`'s gate and its reasoning, copied.
///
/// Returns [`ArtifactMeta`] — identity, the fresh `updatedAt`, the byte count —
/// and NEVER the markdown: the caller just sent it.
pub(crate) fn write_artifact_core(
    db: &Db,
    task_id: &str,
    key: &str,
    markdown: &str,
) -> Result<ArtifactMeta, TasksError> {
    let key = require_artifact_key(key)?;
    require_artifact_size(markdown)?;
    if db
        .get_task(task_id)
        .map_err(|e| TasksError::Database(format!("task read {task_id}: {e}")))?
        .is_none()
    {
        // Rides the EXISTING `NotFound` kind — `From<BoardError>` already maps a
        // missing Task there, so no new wire string was invented for a case the
        // wire already means.
        return Err(TasksError::NotFound(format!("no task with id {task_id}")));
    }
    db.write_artifact(task_id, &key, markdown)
        .map_err(TasksError::from)
}

/// [`get_artifact`]'s testable core. One delegation, no gate.
///
/// The command deliberately does NOT check `get_task` first: absence is an
/// ANSWER on the read path, not an error, and a missing Task and a missing key are
/// the same reply (`Ok(None)`) — the [`get_task`] command's own shape. Gating here
/// would make the dialog's ordinary question "does this card have a spec?" a
/// failure mode.
///
/// Answers `BoardError` (not the wire family) because it composes NO command-layer
/// refusal — there is nothing here to add to the wire vocabulary — so the command
/// reuses [`board_call`] like every other delegation whose storage layer answers
/// `BoardError` and whose body adds no verdict of its own, and no extra flattener
/// is invented for a read that has no opinions. (The count this sentence used to
/// carry was stale the moment [`edit_task`] grew wire-only refusals; a helper's
/// user-count is not something a doc comment can keep true, so the RULE is stated
/// instead — which is the thing that actually decides which flattener a command
/// belongs to.)
pub(crate) fn get_artifact_core(
    db: &Db,
    task_id: &str,
    key: &str,
) -> Result<Option<Artifact>, crate::storage::BoardError> {
    db.get_artifact(task_id, key)
}

/// Write (UPSERT) one Task artifact; answers `{ key, updatedAt, bytes }` and
/// NEVER the markdown (the caller has it — spec §2).
///
/// One row per `(task_id, key)`, ever: the second write wins and `createdAt`
/// survives. Refuses (writing NOTHING) a key outside `[a-z0-9][a-z0-9-]{0,39}`
/// (`bad_artifact_key`, naming the key and the grammar), a markdown over 256 KB
/// (`artifact_too_large`, naming the limit AND the size), or a Task that does not
/// exist (`not_found`). See [`write_artifact_core`] for why each refusal is where
/// it is.
///
/// Both artifact commands take ONLY the `Db` — no `SessionManager`, no `EventSink`
/// — because they are pure database writes, unlike [`start_task_session`].
#[tauri::command]
pub async fn write_artifact(
    state: State<'_, Arc<Db>>,
    task_id: String,
    key: String,
    markdown: String,
) -> Result<ArtifactMeta, TasksError> {
    // The two PURE refusals run before this hop, so a rejection never even spends
    // a worker thread — the `create_task` title rule, in the same building. They
    // are re-checked inside [`write_artifact_core`] (cheap, and what makes the core
    // safe for a caller that did not come through here); neither can write, because
    // both run before any statement does.
    let key = require_artifact_key(&key)?;
    require_artifact_size(&markdown)?;
    let db = state.inner().clone();
    wire_call(
        tauri::async_runtime::spawn_blocking(move || {
            write_artifact_core(&db, &task_id, &key, &markdown)
        })
        .await,
    )
}

/// Read one Task artifact; `null` when the artifact OR the Task is absent —
/// asking for something that is not there is an answer, not an error (the
/// [`get_task`] shape).
///
/// This is the ONE place artifact content crosses the wire. The board payload
/// carries `artifactKeys` alone, so a document travels only when a person opens a
/// card and picks a key.
#[tauri::command]
pub async fn get_artifact(
    state: State<'_, Arc<Db>>,
    task_id: String,
    key: String,
) -> Result<Option<Artifact>, TasksError> {
    let db = state.inner().clone();
    board_call(
        tauri::async_runtime::spawn_blocking(move || get_artifact_core(&db, &task_id, &key)).await,
    )
}

// ── A4 — start a Task's Session (spec §3, the board's New-Task flow) ─────────

/// Write the `task_sessions` link row for a Session that has just been started.
///
/// `stage_slug: None` → the Task's CURRENT stage (the stage it was in when
/// linked — which is what a later drag into a `compact` column compacts FROM,
/// spec §2's reason the join carries a stage at all).
///
/// The `get_task` gate is NOT redundant with `Db::link_session`'s own refusal,
/// and that is worth stating because it looks redundant: `link_session` resolves
/// a `None` stage by reading the Task's row and errors only when BOTH the row and
/// the explicit stage are missing. Hand it an EXPLICIT stage for a Task that does
/// not exist and it inserts happily — `task_sessions.task_id` carries NO foreign
/// key (ADR 0090: the board must survive a tab close, so nothing here cascades),
/// so SQLite will not catch a dangling Task id. A missing Task is therefore a
/// deterministic error HERE, at the seam that knows the difference.
///
/// A Task's Session context is deliberately NOT seeded into
/// `StartEnv.system_prompt` (spec §3, SPEC FIX 2: a seed REPLACES the Worker's
/// main prompt and drops `<tools>`, the skills list, `cwd` and `AGENTS.md`); the
/// context arrives as the first USER message, `expandMentions`-style, and that is
/// the modal's job (A5), not this command's. Nor does this layer touch titles —
/// the naming pass owns those.
pub(crate) fn write_task_session_link(
    db: &Db,
    task_id: &str,
    session_id: &str,
    stage_slug: Option<&str>,
) -> Result<(), SessionError> {
    if db
        .get_task(task_id)
        .map_err(|e| SessionError::Io(format!("task read {task_id}: {e}")))?
        .is_none()
    {
        // `Command` rather than a new variant: the Session is ALREADY live and
        // already an ordinary sidebar row by the time this can fire, so the
        // honest sentence is about the link, and the caller can retry it.
        return Err(SessionError::Command {
            error: format!("task {task_id} not found"),
        });
    }
    db.link_session(task_id, session_id, stage_slug)
        .map_err(|e| SessionError::Io(format!("task link {task_id} → {session_id}: {e}")))
}

/// The command's testable core (the `save_settings_and_push` precedent at
/// `commands/settings.rs:62`: `tauri::State` cannot be constructed in a unit
/// test, so the body takes the pieces).
///
/// Create-then-link, and the link is the ONLY addition over what the plain
/// `start_session` command does — the start is the SAME
/// `SessionManager::start_session`, whose signature is untouched and whose chain
/// passes `system_prompt: None` so the Worker builds the real main prompt at seq
/// 0. The `?` on the start aborts BEFORE any link is attempted, so a failed
/// start leaves no stray row (pinned by `a_failed_start_writes_no_link_row`).
///
/// The sync `Db` write goes on `spawn_blocking` — the file rule from
/// `commands/files/mod.rs`, restated in `spaces.rs` and in this file's header:
/// SQLite work never runs on the async executor's thread.
pub(crate) async fn start_task_session_inner(
    manager: &SessionManager,
    db: Arc<Db>,
    sink: &Arc<dyn EventSink>,
    cwd: PathBuf,
    task_id: String,
    stage_slug: Option<String>,
) -> Result<SessionInfo, SessionError> {
    let info = manager.start_session(cwd, sink).await?;
    let session_id = info.session_id.clone();
    let link = tauri::async_runtime::spawn_blocking(move || {
        write_task_session_link(&db, &task_id, &session_id, stage_slug.as_deref())
    })
    .await;
    // Two layers, two meanings: the JOIN failing is a bug in this file (the
    // closure is pure against owned arguments and one `Arc<Db>`), the inner
    // `Err` is the database or the missing Task. Both map into `SessionError`;
    // neither is swallowed.
    match link {
        Ok(inner) => inner,
        Err(join) => Err(SessionError::Io(format!(
            "task-link write thread failed: {join}"
        ))),
    }?;
    Ok(info)
}

/// Start a real Session for a Task card, and record the `task_sessions` link.
///
/// The Session is ORDINARY: an ordinary `sessions` row with `is_subagent = 0`,
/// nothing hidden, nothing newly flagged — it appears in the sidebar exactly like
/// a Session started from the `+` button, which is the point (spec §3: "a card on
/// the board AND a row in the sidebar's Sessions list. Nothing is lost to a
/// dismissed dialog").
///
/// `stage_slug: None` records the Task's CURRENT stage. The return value is the
/// started Session's `SessionInfo`, so the frontend can drive it immediately
/// (`sendPrompt`, then the task-context first message A5 composes).
#[tauri::command]
pub async fn start_task_session(
    sink: State<'_, Arc<dyn EventSink>>,
    state: State<'_, Arc<SessionManager>>,
    db: State<'_, Arc<Db>>,
    cwd: String,
    task_id: String,
    stage_slug: Option<String>,
) -> Result<SessionInfo, SessionError> {
    let result = start_task_session_inner(
        state.inner(),
        db.inner().clone(),
        sink.inner(),
        PathBuf::from(cwd),
        task_id,
        stage_slug,
    )
    .await;
    if let Err(e) = &result {
        // The same sentence the command returns, at the same log the session
        // commands use, and the command NAME is the part a support log is
        // grepped by. `commands/sessions.rs`'s `logged` / `logged_line` helpers
        // are PRIVATE to that module and this task must not widen them (that
        // file stays byte-identical), so the line is inlined here — one
        // statement, no shared helper, no second flag to drift: `debuglog::log`
        // owns the enablement check.
        debuglog::log(&format!("ipc start_task_session FAILED: {e}"));
    }
    result
}

#[cfg(test)]
mod tests;
