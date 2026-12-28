//! THE TRIGGER: the two passes a paired device runs, and the one thing they share.
//!
//! THIS IS A FILE BECAUSE THE BARREL IS AT ITS OWN SIZE, and the reason is the ratchet
//! rather than taste: `lever/sync.rs` measured ~230 code lines once the trigger landed
//! on it, and AGENTS.md's rule for that situation is to SPLIT on a subject boundary —
//! which is exactly what this barrel already does for `seal`, `batch`, `cursor`, `walk`,
//! `apply` and `engine`. The subject here is TRIGGERING: which pass runs, in what order,
//! and with which key. The engine keeps the passes themselves.
//!
//! ⚠ **AND THE TWO PASSES ARE NOT MERGED, on [`super::engine`]'s stated ground.** A seed
//! is the FIRST pass — the whole corpus, pushed, and it does NOT touch the cursor,
//! because the cursor is the PULL's position and a device that has pushed and never
//! pulled has no position to speak of. A cycle is everything after. A PULL is the
//! third pass — the park and every page applied, with NOTHING pushed — for a device
//! that wants to recover synced data without first uploading its local corpus.
//!
//! ⚠ **THE VAULT KEY IS AN ARGUMENT HERE AND NOWHERE IS IT STORED.** A key lives in this
//! process's memory and never on disk (ADR 0149; `SyncEngine::new`'s doc says why a key
//! is not a field of any store), so this module reads it from nowhere: the caller that
//! has one passes it, and the caller that does not must not call [`run_once`] at all. A
//! zero key would put records on the wire that no device can open, and lever has no
//! delete verb and no GC, so that is not a cost this module can absorb on a caller's
//! behalf.

use super::events::LeverSyncApplied;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::lever::client::http::LeverClient;
use crate::lever::crypto::VAULT_KEY_SIZE;
use crate::storage::Db;

use super::engine::SyncEngine;
use super::SyncError;

/// Which of the three passes a caller asked for.
///
/// TWO AND NOT ONE, because they are not the same operation and merging them is the
/// defect [`SyncEngine::seed`]'s own doc names.
///
/// The spelling is the wire's (`"seed"` / `"cycle"` / `"pull"`), because the renderer sends it and
/// `commands/lever::sync`'s `LeverSyncMode` is the vocabulary that parses out of a
/// `String` argument — two enums for one vocabulary would be a mapping to keep in step
/// for no gain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    /// The whole corpus, pushed. Idempotent (record_id is lever's primary key) but
    /// expensive on a corpus measured at 85,816 `messages` rows, which is why it is a
    /// named mode a user asks for and not the default.
    Seed,
    /// One cycle: the park, the dirty set, then every page.
    Cycle,
    /// One pull: the park, then every page APPLIED — and NOTHING pushed. Incremental,
    /// never remote-wins, and it leaves pre-existing dirty rows on the queue.
    Pull,
}

/// What ONE pass did — the counts a caller reports and the renderer shows.
///
/// ⚠ **NO VAULT KEY, NO PASSWORD AND NO BLOB IS A FIELD, and that absence is the
/// design.** A type with a field is a thing a logger can render, and there is no logger
/// in this tree that may hold a password or a key.
///
/// ⚠ **NO `Default` DERIVE, and the reason is [`Self::mode`].** A default's `Trigger`
/// would be an arbitrary arm, and the whole point of the field is that a caller can tell
/// which pass ran from the answer alone — so a `Default` here would be a footgun shaped
/// like a convenience, and [`run_once`] sets every field explicitly instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOutcome {
    /// Which pass ran.
    pub mode: Trigger,
    /// How many records the push sent.
    pub pushed: usize,
    /// The cursor the last page named — and on a SEED, the cursor the pass was LEFT AT,
    /// because a seed does not move it.
    pub cursor: i64,
    /// How many pull requests the pass spent.
    pub pages: usize,
    /// How many records the pull APPLIED.
    pub applied: usize,
    /// How many records the pull DELETED.
    #[serde(skip)]
    pub deleted: usize,
    /// The internal UI refresh payload. It is deliberately not serialized: the command's
    /// five-key outcome contract is pinned by `commands/lever/tests/sync.rs`.
    #[serde(skip)]
    pub applied_event: Option<LeverSyncApplied>,
}

/// Run ONE pass over `db`, talking to `client`, as `user_id`, sealing under
/// `vault_key`.
///
/// ⚠ THE KEY IS AN ARGUMENT — see this file's header for why nothing here looks for one.
///
/// THE THREE ARMS ARE THE ENGINE'S OWN METHODS AND NOTHING IS COMPOSED AROUND THEM:
/// [`SyncEngine::seed`] for [`Trigger::Seed`], [`SyncEngine::sync_once`] for
/// [`Trigger::Cycle`], and [`SyncEngine::pull_once`] for [`Trigger::Pull`]. ⚠
/// **`sync_once` READS THE DIRTY SET ITSELF** (Task 3's shape), so
/// a caller does NOT pass a dirty list and does NOT call `take_dirty` beside it: a
/// second path would push a row twice on lever's `(user_id, record_id)` primary key, or
/// worse acknowledge a queue it never drained. `pull_once` reads the dirty set only as a
/// SNAPSHOT for acknowledgement and never pushes. The pinned claims are in
/// `sync_trigger_tests` (`a_seed_pushes_the_corpus_and_leaves_the_cursor_alone`,
/// `a_cycle_pushes_the_dirty_set_and_applies_a_pulled_page`,
/// `a_pull_sends_zero_posts_and_leaves_dirty_rows_unpushed`).
pub async fn run_once(
    db: &Db,
    client: &LeverClient,
    user_id: &str,
    vault_key: [u8; VAULT_KEY_SIZE],
    mode: Trigger,
) -> Result<SyncOutcome, SyncError> {
    // ⚠ **THE SYNC-PASS GATE IS ACQUIRED HERE AND HELD FOR THE COMPLETE PASS.** Seed,
    // Cycle and Pull all run through this one gate on the shared managed `Arc<Db>`, and
    // Replace's separate command (Task 4) acquires the same gate before its complete
    // fetch/stage/apply sequence — so no two corpus passes can overlap through any
    // production caller. The guard is a `tokio::sync::MutexGuard` (which IS `Send`), so
    // it is safe to hold across the pass's network awaits; the SQLite connection mutex
    // is NEVER held across an await.
    let _pass_guard = db.sync_pass_gate().lock().await;
    let engine = SyncEngine::new(db, client, user_id, vault_key);
    // ⚠ `mode` IS SET EXPLICITLY RATHER THAN THROUGH `SyncOutcome::default()`: the
    // default's `Trigger` would be an arbitrary arm, and the whole point of the field is
    // that a caller can tell which pass ran from the answer alone.
    let mut outcome = SyncOutcome {
        mode,
        pushed: 0,
        cursor: 0,
        pages: 0,
        applied: 0,
        deleted: 0,
        applied_event: None,
    };
    match mode {
        // ⚠ THE SEED IS THE WHOLE CORPUS AND IT DOES NOT TOUCH THE CURSOR.
        Trigger::Seed => {
            outcome.pushed = engine.seed().await?;
        }
        // THE CYCLE: the park first, then the dirty set (read AND acknowledged inside
        // `sync_once`), then every page APPLIED as it lands.
        Trigger::Cycle => {
            let cycle = engine.sync_once().await?;
            outcome.pushed = cycle.pushed;
            outcome.cursor = cycle.cursor;
            outcome.pages = cycle.pages;
            outcome.applied = cycle.applied;
            outcome.deleted = cycle.deleted;
            let event = LeverSyncApplied {
                space_paths: cycle.affected_spaces,
                tasks: cycle.tasks_changed,
                workflows: cycle.workflows_changed,
            };
            // A park drain has its own counters: a deleted parked row can set the
            // domain flags without incrementing `applied` or `deleted`.
            let changed = outcome.applied > 0
                || outcome.deleted > 0
                || cycle.parked_drained > 0
                || cycle.tasks_changed
                || cycle.workflows_changed;
            outcome.applied_event = changed.then_some(event);
        }
        // THE PULL: the park first, then every page APPLIED — and NOTHING pushed. The
        // engine's `pull_once` captures a dirty snapshot before any writes (so pull
        // acknowledgement cannot clear a local edit that arrived after the pass began),
        // drains the park through `drain_park_tracked`, then pulls every page through
        // `apply_pulled_version_checked`. It contains no `take_dirty_entries`, no
        // seal/push and no `push_records` path: `pushed` stays 0 and the pre-existing
        // dirty queue is left untouched.
        Trigger::Pull => {
            let pull = engine.pull_once().await?;
            outcome.pushed = 0;
            outcome.cursor = pull.cursor;
            outcome.pages = pull.pages;
            outcome.applied = pull.applied;
            outcome.deleted = pull.deleted;
            let event = LeverSyncApplied {
                space_paths: pull.affected_spaces,
                tasks: pull.tasks_changed,
                workflows: pull.workflows_changed,
            };
            let changed = outcome.applied > 0
                || outcome.deleted > 0
                || pull.parked_drained > 0
                || pull.tasks_changed
                || pull.workflows_changed;
            outcome.applied_event = changed.then_some(event);
        }
    }
    Ok(outcome)
}

/// Build the client for a stored credential, or `None` when there is none.
///
/// THE SAME TWO LINES `super::sync_loop::SyncLoop::client_for` runs, and the reason they
/// are duplicated rather than shared is the module edge: `sync_loop` is a sibling of
/// `sync`, and reaching across for a two-line URL parse would make the trigger's own
/// tests need the loop to exist. A wrong URL answers `None` — the ordinary unpaired
/// state — on the ground `SyncLoop::client_for` states for a corrupt credential file:
/// the remedy for either is the same pairing flow.
pub fn client_for(stored: &crate::lever::store::LeverCredential) -> Option<LeverClient> {
    Url::parse(&stored.base_url)
        .ok()
        .map(|url| LeverClient::new(url, stored.token.clone()))
}

#[cfg(test)]
mod event_tests {
    use super::*;

    #[test]
    fn sync_outcome_keeps_its_five_serialized_keys() {
        let outcome = SyncOutcome {
            mode: Trigger::Cycle,
            pushed: 1,
            cursor: 2,
            pages: 3,
            applied: 4,
            deleted: 5,
            applied_event: Some(LeverSyncApplied {
                space_paths: vec!["/space".to_string()],
                tasks: true,
                workflows: true,
            }),
        };
        let value = serde_json::to_value(outcome).expect("the outcome serialises");
        let mut keys: Vec<&str> = value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["applied", "cursor", "mode", "pages", "pushed"]);
    }
}
