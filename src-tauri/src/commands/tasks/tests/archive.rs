//! Task 2 — the **Archive cascade**: a card that arrives in the Archive flags every
//! Session linked to it and closes the live ones (ADR 0124, ADR 0016's mechanism).
//!
//! Storage reports the fact (`MoveOutcome::archives`, `Db::delete_stage`'s relocated
//! ids) and does nothing, because running the cascade needs the `SessionManager` and
//! `storage` never names `crate::agent`. So everything below exercises the COMMAND
//! half — `commands/tasks/archive_cascade.rs` — and the two doors that call it.
//!
//! The shape follows `commands/history/tests/triggers.rs`: a real `Db`, a real
//! `BatchingPersistence`, and an `is_live` predicate passed explicitly, because the
//! predicate is the one input the cascade cannot compute for itself (it is the
//! `WorkerManager`'s registry view, and ADR 0016's live-parent guard is exactly the
//! thing that makes it load-bearing).
//!
//! Module path spells `crate::commands::tasks::`, not `super::`: `super` here is
//! `tests`, not `tasks`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::agent::harness::{Model, ModelCatalog};
use crate::agent::worker::client::{WorkerError, WorkerHandle};
use crate::agent::worker::manager::{WorkerFactory, WorkerManager};
use crate::agent::{EventSink, SessionManager};
use crate::commands::tasks::archive_cascade::{
    archive_linked_sessions, archive_linked_sessions_core,
};
use crate::commands::tasks::{delete_stage_inner, move_task_inner};
use crate::storage::{BatchingPersistence, Db, TaskSessionRow};
use crate::types::SessionInfo;

// ── fixtures ────────────────────────────────────────────────────────────────

/// The native test catalog (one `fake/m1` model whose `base_url` does not resolve).
///
/// A COPY of `commands/tasks/tests/seed.rs::task_test_catalog`, because that module's
/// helpers are private to `seed.rs` and this file must not edit a sibling test module
/// to borrow one. The unreachable URL is deliberate: the best-effort metadata refresh
/// degrades to the static entry, so no test here can reach the network.
fn archive_test_catalog() -> ModelCatalog {
    ModelCatalog {
        models: vec![Model {
            id: "m1".to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake".to_string(),
            api_key: "k".to_string(),
            context_window: 128_000,
            max_output_tokens: None,
            cost_per_mtok_in: 0.0,
            cost_per_mtok_out: 0.0,
            supports_tools: true,
            supports_thinking: false,
            thinking_levels: Vec::new(),
            api: Some("openai-completions".to_string()),
        }],
        default_model: Some("fake/m1".to_string()),
        compaction: crate::agent::harness::catalog::CompactionConfig::default(),
    }
}

/// The `fake_worker` fixture factory — the same binary `seed.rs` launches, resolved
/// against the WORKSPACE ROOT's `target/debug` (`cargo build --all-targets` builds it).
struct ArchiveFixtureFactory;

impl WorkerFactory for ArchiveFixtureFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(&fixture_path())
    }
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the src-tauri package has a parent (the repo root)")
        .join("target/debug/fake_worker")
}

/// A no-op `EventSink` — nothing here asserts on emitted frames; the load-bearing
/// observations are the `sessions.archived` flag and the Worker registry.
struct DiscardingSink;

impl EventSink for DiscardingSink {
    fn emit(&self, _event: &str, _payload: Value) {}
}

/// A real `SessionManager` + `WorkerManager` pair over the same `Db`, built through
/// public API only (the `seed.rs` recipe — `agent::session` is a private module, so
/// none of its own test helpers is reachable from here).
fn build_managers(dir: &Path, db: Arc<Db>) -> (Arc<SessionManager>, Arc<WorkerManager>) {
    let sink: Arc<dyn EventSink> = Arc::new(DiscardingSink);
    let mut manager = SessionManager::new(dir.to_path_buf());
    manager.attach_db(db);
    manager.set_catalog(archive_test_catalog());
    manager.set_sink(sink);
    let manager = Arc::new(manager);
    let wm = {
        let m = manager.clone();
        let m2 = manager.clone();
        Arc::new(WorkerManager::new(
            Arc::new(ArchiveFixtureFactory),
            Arc::new(move |s: String, c: Option<i32>, p: Option<u32>| {
                m.on_worker_crash(&s, c, p);
            }),
            Arc::new(
                move |s: String, b: bool, e: crate::agent::worker::client::WorkerInboundEvent| {
                    m2.on_worker_event(&s, b, e);
                },
            ),
            Arc::new(|_s: &str| None),
        ))
    };
    manager.attach_worker_manager(wm.clone());
    (manager, wm)
}

/// The batching decorator, on an HOUR interval: `with_interval` is the documented
/// seam for "tests that must prove 'still buffered'", and a timer firing mid-test
/// would make a flush happen for a reason nothing here is measuring.
fn batched_for(db: &Arc<Db>) -> Arc<BatchingPersistence> {
    Arc::new(BatchingPersistence::with_interval(
        db.clone(),
        Duration::from_secs(3600),
    ))
}

/// A stored (non-subagent) `sessions` row — the FK source `task_sessions.session_id`
/// points at, and the row whose `archived` flag this feature writes.
fn stored_session(id: &str) -> SessionInfo {
    SessionInfo {
        session_id: id.to_string(),
        cwd: PathBuf::from("/tmp/archive-cascade"),
        capabilities: serde_json::json!({ "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    }
}

/// Read `sessions.archived` back through the `Db`'s own read (not a raw connection):
/// the flag this cascade writes is the flag `list_sessions` filters on, so the row the
/// app reads is the row worth asserting on.
fn archived(db: &Db, id: &str) -> bool {
    db.session(id)
        .expect("the session read")
        .unwrap_or_else(|| panic!("`{id}` has no `sessions` row to flag"))
        .archived
}

/// A `Db` on a scratch dir with its board seeded (the five defaults + ADR 0124's
/// Archive), a card in `doing`, and one stored Session per `ids` linked to it.
///
/// Returns the `Db` and the card's id. `space` is the caller's because each test
/// wants a distinct key of its own.
fn board_with_linked_card(db: &Arc<Db>, space: &str, ids: &[&str]) -> String {
    db.get_board(space).expect("seed the board (six columns)");
    let task = db
        .create_task(space, "Archive me", None, Some("doing"))
        .expect("create the card in `doing`");
    for id in ids {
        db.record_session(&stored_session(id))
            .expect("record the linked session");
        db.link_session(&task.id, id, Some("doing"))
            .expect("link it to the card");
    }
    task.id
}

/// Delete a `sessions` row through a SECOND raw connection, leaving its
/// `task_sessions` link behind.
///
/// This is how a link to a Session that no longer exists is built — and it works
/// because the `foreign_keys` pragma is a PER-CONNECTION setting (`Db::open` turns it
/// on, a bare `Connection::open` leaves it off), so the `ON DELETE CASCADE` does not
/// fire and the link row survives as the dangling thing the cascade has to survive
/// too. It is a real state, not a fiction: `task_sessions` has no FK on `task_id`
/// either (ADR 0090) and the board is documented to carry dangling ids.
fn delete_session_row(db_path: &Path, id: &str) {
    let conn = rusqlite::Connection::open(db_path).expect("raw open of the fixture db");
    // Enforcement is switched OFF on THIS connection before the delete, because the
    // bundled SQLite builds with foreign keys ON by default and the `ON DELETE CASCADE`
    // would otherwise remove the link row too — leaving nothing dangling for the cascade
    // to meet. A link whose Session is gone is reachable in a real database only through
    // a writer that did not enforce (the same class of foreign row
    // `lenient_next_slugs` exists for), and `task_sessions.task_id` carries NO FK at all
    // (ADR 0090), so dangling link rows are the documented ordinary case for this table.
    conn.execute("PRAGMA foreign_keys = OFF", [])
        .expect("disable FK enforcement on the fixture connection");
    conn.execute("DELETE FROM sessions WHERE id = ?1", [id])
        .expect("delete the fixture session row");
}

// ── the core ────────────────────────────────────────────────────────────────

/// (the two effects, and the answer the async half needs) two links, one of them
/// LIVE: BOTH rows end up `archived = 1`, and the returned `Vec` holds EXACTLY the
/// live id — that list is what the caller closes, so an extra id would close a stored
/// Session for nothing and a missing one would leave a running Worker attached to an
/// Archived card.
#[test]
fn archiving_a_task_flags_every_linked_session_and_closes_the_live_ones() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-core-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let task = board_with_linked_card(&db, "/cmd-archive/core", &["sess-live", "sess-stored"]);
    let links = db.task_sessions(&task).expect("the links read");
    assert_eq!(links.len(), 2, "the fixture: two links on one card");
    assert!(
        !archived(&db, "sess-live") && !archived(&db, "sess-stored"),
        "the premise: neither row starts flagged"
    );

    let live = archive_linked_sessions_core(&db, &batched, &links, &|id: &str| id == "sess-live");

    assert_eq!(
        live,
        vec!["sess-live".to_string()],
        "the answer is EXACTLY the live id — the close is the caller's async half and \
         this list is its whole input"
    );
    assert!(archived(&db, "sess-live"), "the LIVE one is flagged too — ADR 0016 flags a live row and closes it afterwards, never instead");
    assert!(archived(&db, "sess-stored"), "and the stored one");
}

/// (the empty answer) a card with NO links cascades to nothing: an empty `Vec` back,
/// nothing flagged, no panic — and, the non-vacuity, the card that DOES have a link
/// keeps its Session unflagged. Without that second half this test would pass for a
/// cascade that flagged every Session in the database.
#[test]
fn archiving_a_task_with_no_links_flags_nothing() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-empty-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let neighbour = board_with_linked_card(&db, "/cmd-archive/empty", &["sess-neighbour"]);
    // A second card in the SAME Space with nothing linked to it — the one being archived.
    let lonely = db
        .create_task("/cmd-archive/empty", "No sessions", None, Some("doing"))
        .expect("create the unlinked card")
        .id;
    let _ = neighbour;

    let links = db.task_sessions(&lonely).expect("the links read");
    assert!(links.is_empty(), "the premise: the card has no links");
    let live = archive_linked_sessions_core(&db, &batched, &links, &|_| true);

    assert!(
        live.is_empty(),
        "no links means nothing to flag and nothing to close"
    );
    assert!(
        !archived(&db, "sess-neighbour"),
        "the cascade scopes to THIS card's links — `is_live` says every id is live, so \
         a cascade that flagged by session rather than by link is caught here"
    );
}

/// (the flag is one-way) a Session that is ALREADY archived stays archived. The
/// cascade only ever writes `true`: `set_session_archived_core` is called with
/// `archived: true` for every link, and nothing here derives a flag from the card's
/// previous column — which is what makes the flag idempotent and keeps a re-archive
/// from quietly resurrecting a row.
#[test]
fn the_cascade_never_unarchives() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-oneway-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let task = board_with_linked_card(&db, "/cmd-archive/oneway", &["sess-old", "sess-new"]);
    db.set_session_archived("sess-old", true)
        .expect("pre-flag the archived one");

    let live = archive_linked_sessions_core(
        &db,
        &batched,
        &db.task_sessions(&task).expect("the links"),
        &|_| false,
    );

    assert!(
        live.is_empty(),
        "nothing was live, so there is nothing to close"
    );
    assert!(
        archived(&db, "sess-old"),
        "the already-archived row STAYS archived"
    );
    assert!(archived(&db, "sess-new"), "and the fresh one is flagged");
}

/// (one bad link does not abandon the rest) a link row that points at a Session with
/// no row is flagged for nothing and returns nothing; the other two links still get
/// their flag.
///
/// `set_session_archived_core` answers `Ok(false)` for an id that matched no row, and
/// the core IGNORES that answer for the close decision — a Session with no row cannot
/// be live either, so it never reaches the `live_ids` list and the `Err`-free loop
/// keeps going. That is the whole reason one ghost cannot strand the rest of the card's
/// Sessions, and this test is the pin for it.
#[test]
fn a_linked_session_with_no_row_is_skipped_and_the_rest_still_flag() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-ghost-", "db");
    let path = dir.join("t.db");
    let db = Arc::new(Db::open(&path).expect("db opens"));
    let batched = batched_for(&db);
    let task = board_with_linked_card(
        &db,
        "/cmd-archive/ghost",
        &["sess-first", "sess-ghost", "sess-last"],
    );
    delete_session_row(&path, "sess-ghost");

    let links = db.task_sessions(&task).expect("the links read");
    let ids: Vec<&str> = links.iter().map(|l| l.session_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["sess-first", "sess-ghost", "sess-last"],
        "the premise: the ghost link row SURVIVES its session's deletion, oldest first"
    );

    let live = archive_linked_sessions_core(&db, &batched, &links, &|_| false);

    assert!(
        live.is_empty(),
        "the ghost is not live (it has no row) so it is not handed to the close — \
         `close_session` on it would answer `UnknownSession` for nothing"
    );
    assert!(
        archived(&db, "sess-first"),
        "the link BEFORE the ghost is flagged"
    );
    assert!(
        archived(&db, "sess-last"),
        "and the link AFTER it — the loop did not stop at the ghost"
    );
}

// ── the async half: the close really happens ────────────────────────────────

/// (the wrapper, end to end) the cascade CLOSES the live Session and leaves the
/// stored one alone.
///
/// Every other test in this file asserts the flag or the returned id list, and both
/// stay green if the wrapper computes `live_ids` and then drops them on the floor.
/// This is the one test that proves the async half reaches `SessionManager::close_session`
/// — observed the way `seed.rs` observes a start, through the `WorkerManager`'s
/// registry: `close_session` `detach`es, which removes the entry synchronously, so
/// `test_is_attached` is false the moment the await returns.
#[tokio::test]
async fn the_cascade_closes_the_live_session_and_leaves_the_stored_one_alone() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-close-", "db");
    let db = Arc::new(Db::open(&dir.join("archimedes.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space_dir = dir.join("space");
    std::fs::create_dir_all(&space_dir).expect("the space dir");
    let space = std::fs::canonicalize(&space_dir)
        .expect("canonical")
        .display()
        .to_string();
    db.get_board(&space).expect("seed the board");
    let task = db
        .create_task(&space, "Finished for good", None, Some("doing"))
        .expect("create")
        .id;

    // One LIVE Session (a real Worker, started through the manager) and one STORED one.
    let sink: Arc<dyn EventSink> = Arc::new(DiscardingSink);
    let live = sm
        .start_session(space_dir.clone(), &sink)
        .await
        .expect("the live session starts");
    db.record_session(&stored_session("sess-stored"))
        .expect("record the stored session");
    db.link_session(&task, &live.session_id, Some("doing"))
        .expect("link the live one");
    db.link_session(&task, "sess-stored", Some("doing"))
        .expect("link the stored one");
    assert!(
        wm.test_is_attached(&live.session_id),
        "the premise: one of the two links is LIVE"
    );

    let links = db.task_sessions(&task).expect("the links read");
    let flagged = archive_linked_sessions(&db, &batched, &wm, &sm, &links).await;

    assert_eq!(flagged, 2, "both links were flagged");
    assert!(
        archived(&db, &live.session_id),
        "the live Session's row is flagged"
    );
    assert!(archived(&db, "sess-stored"), "and the stored one");
    assert!(
        !wm.test_is_attached(&live.session_id),
        "THE close: the live Session's Worker is detached — a cascade that only flagged \
         would leave a running Worker attached to an Archived card"
    );

    wm.reap_all().await;
}

// ── the two doors ───────────────────────────────────────────────────────────

/// (door 1, the `true` arm) a drag into the Archive reports `archived: true` on the
/// command AND flags the card's linked Session — through `move_task_inner`, the
/// command's own core, so the arm the wire runs is the arm under test (a test that
/// hand-wrote `MoveTaskOutcome { archived: outcome.archives, .. }` would stay green
/// while the command dropped the field).
///
/// The four wire keys are pinned at the same time, because the Archive PR added the
/// third (`archived`, mirrored into `src/lib/tauri/types.ts` by that card) and this
/// change adds the fourth (`boostError`).
#[tokio::test]
async fn moving_into_the_archive_reports_archived_true_on_the_command() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-drag-in-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space = "/cmd-archive/drag-in";
    let task = board_with_linked_card(&db, space, &["sess-drag-in"]);

    let outcome = move_task_inner(&db, &sm, &batched, &wm, space, &task, "archive")
        .await
        .expect("a person's drag into the Archive lands");

    assert!(
        outcome.archived,
        "the command reports the archive it just cascaded"
    );
    assert_eq!(
        outcome.on_enter, "none",
        "the Archive column ships with NO boost — the two facts are independent, and \
         this is the arm where `archives` is true and `on_enter` is not `compact`"
    );
    assert!(
        outcome.boost_note.is_none(),
        "and no boost was owed, so no note: {outcome:?}"
    );
    assert!(
        archived(&db, "sess-drag-in"),
        "the cascade ran through the command, not just through the helper"
    );

    let mut keys: Vec<String> = serde_json::to_value(&outcome)
        .expect("the DTO serialises")
        .as_object()
        .expect("to an object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        vec!["archived", "boostError", "boostNote", "onEnter"],
        "the wire shape the frontend mirror has to catch up with — camelCase, FOUR keys"
    );
}

/// (door 1, the ARRIVAL FACT itself) a card that arrives in the Archive with NO linked
/// Session still reports `archived: true`.
///
/// THE FIELD MEANS ITS NAME. It used to answer `archive_linked_sessions(…) > 0`, which
/// is "did the cascade touch anything" — `false` for a card that did arrive and had
/// nothing to cascade, and `false` again if the flag step panicked. Its own doc said
/// "Did this move ARRIVE in the Archive", and `src/lib/tauri/types.ts`'s mirror says the
/// same, so a reader who believed either was wrong about a card sitting in the Archive.
/// A zero-link card is not an edge case: `task_sessions` has no FK and a card created
/// without a Session is the ordinary case for the column.
///
/// The other half of the claim is that the cascade still RUNS on that arm — it answers
/// `0` because there is nothing to flag, and the flag is now a diagnostic in the debug
/// log rather than the definition of the field.
#[tokio::test]
async fn arriving_in_the_archive_with_no_links_reports_archived_true_on_the_command() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-no-links-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space = "/cmd-archive/no-links";
    // The SAME fixture, with an empty id list: a card in `doing` and no link rows.
    let task = board_with_linked_card(&db, space, &[]);

    let outcome = move_task_inner(&db, &sm, &batched, &wm, space, &task, "archive")
        .await
        .expect("a person's drag into the Archive lands");

    assert!(
        outcome.archived,
        "the card IS in the Archive — the field reports the arrival, not the cascade's \
         link count (the old `> 0` made this arm `false`)"
    );
    assert!(
        db.get_task(&task)
            .expect("get_task")
            .expect("the card")
            .archived,
        "and storage agrees the card is archived, so the two readings of the same fact \
         cannot disagree on the wire"
    );
}

/// (door 1, the `false` twin, and the acceptance rule "un-archiving a card does not
/// touch any Session's flag") a drag OUT of the Archive reports `archived: false` and
/// leaves every linked Session exactly as it was — the already-archived one stays
/// archived, because the cascade never runs on that arm at all.
#[tokio::test]
async fn moving_out_of_the_archive_reports_archived_false_on_the_command() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-drag-out-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space = "/cmd-archive/drag-out";
    let task = board_with_linked_card(&db, space, &["sess-already-archived"]);
    db.set_session_archived("sess-already-archived", true)
        .expect("pre-flag the session (the card is in the Archive, so it was cascaded once)");
    // The literal `"archive"` and not `storage::db::archive::ARCHIVE_SLUG`: that
    // module is private two hops down (`mod archive;` in a private `mod db;`), so the
    // path is not nameable from here — which is exactly what Task 1 reported when it
    // found its re-export un-buildable. `storage/db/tests/archive.rs` pins the const
    // against the SQL literal; this file pins the same literal from the command side.
    let into = db
        .move_task(space, &task, "archive", crate::storage::MoveAuthor::Person)
        .expect("put the card in the Archive first");
    assert!(
        into.archives,
        "Task 1's fact: the Archive destination reports `archives`"
    );

    let outcome = move_task_inner(&db, &sm, &batched, &wm, space, &task, "doing")
        .await
        .expect("the card comes back out");

    assert!(
        !outcome.archived,
        "a move OUT of the Archive is not an arrival in it"
    );
    assert!(
        archived(&db, "sess-already-archived"),
        "un-archiving a card does not touch any Session's flag — the Sessions stay \
         archived, and the person who wants them back un-archives them themselves"
    );
}

/// (door 2) `delete_stage` relocating a column's cards INTO the Archive cascades for
/// ALL of them, and the relocation is still the bulk `UPDATE` storage writes.
///
/// Each half of that shape claim now has its own owner in `commands/tasks/tests/stages.rs`,
/// and NEITHER owns the compaction not being owed. (Both are cited by path rather than as
/// intra-doc links, on purpose and by measurement: `tests` is a private module, so a
/// rustdoc link into it does not resolve in the default `cargo doc` run — it surfaces only
/// as an informational "resolves only because you passed `--document-private-items`" note —
/// and the crate's own convention for a cross-file TEST citation is the `file.rs::symbol`
/// backtick path, not `[...]`. The two tests' own doc comments link each other with
/// `[...]` because they are siblings in ONE module, where the link does resolve.)
/// `the_relocation_cannot_return_a_boost_outcome` pins the TYPE only — this command answers
/// `Result<(), TasksError>`, so no `MoveTaskOutcome` exists for a boost note to ride out on
/// — re-delimited on its own closing brace so the slice is `delete_stage`'s body and not a
/// neighbour's window.
/// `a_relocation_into_a_compact_column_owes_no_compaction` is the behavioural one, and it
/// pins the never-per-card-move HALF of the shape as a DATABASE FINGERPRINT: a per-card
/// `move_task` re-runs the whole storage verb per card, so it STAMPS each card's
/// `updated_at` — `storage/db/tasks.rs::move_task`'s single `UPDATE tasks SET stage_slug,
/// updated_at` is the ONE thing that verb writes, and `task_sessions`'s ONE statement is
/// `storage/db/board.rs::link_session`'s `INSERT OR IGNORE` (its `session_id`
/// `ON DELETE CASCADE` can drop a row when a Session is deleted — a path
/// `commands/tasks.rs` never takes) — where the bulk
/// `UPDATE` deliberately does not. That test records —
/// with its measurements — that the compaction FRAME itself is an UNPINNED GAP at this
/// layer, so no test here proves a compaction is never FIRED, and neither half may be read
/// as the other.
/// What this test owns is the EFFECT, and it runs [`delete_stage_inner`] — the command's
/// own core — rather than the two calls by hand, because the composition IS the thing
/// that can go wrong here: a core that answered `Ok(())` after dropping the relocated ids
/// would keep every storage test and both of the tests named above green while archiving
/// nothing. Catching THAT is this test's own job, not theirs: both named tests pass on a
/// core that archives nothing, because neither one asserts a Session got flagged.
#[tokio::test]
async fn delete_stage_relocating_into_the_archive_flags_the_moved_cards_sessions() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-delstage-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space = "/cmd-archive/delstage";
    db.get_board(space).expect("seed the board");
    let mut moved = Vec::new();
    for (title, session) in [
        ("First card", "sess-moved-1"),
        ("Second card", "sess-moved-2"),
    ] {
        let card = db
            .create_task(space, title, None, Some("doing"))
            .expect("create a card in `doing`");
        db.record_session(&stored_session(session))
            .expect("record the session");
        db.link_session(&card.id, session, Some("doing"))
            .expect("link it");
        moved.push(card.id);
    }
    // The card that STAYS: same Space, a different column, its own Session.
    let staying = db
        .create_task(space, "Stays put", None, Some("backlog"))
        .expect("create the staying card");
    db.record_session(&stored_session("sess-staying"))
        .expect("record the staying session");
    db.link_session(&staying.id, "sess-staying", Some("backlog"))
        .expect("link it");

    delete_stage_inner(&db, &sm, &batched, &wm, space, "doing", Some("archive"))
        .await
        .expect("the delete relocates the column into the Archive");

    assert_eq!(
        db.get_task(&moved[0])
            .expect("read the moved card")
            .expect("it still exists")
            .stage_slug,
        "archive",
        "the relocation happened (the bulk `UPDATE` moved the card)"
    );
    assert!(archived(&db, "sess-moved-1"), "the first moved card");
    assert!(archived(&db, "sess-moved-2"), "the second moved card");
    assert!(
        !archived(&db, "sess-staying"),
        "and the card that did not move keeps its Session unflagged — the cascade runs \
         on the relocated ids and nothing else"
    );
}

/// (door 2, the empty arm) a relocation that lands somewhere OTHER than the Archive
/// flags nothing. Together with the test above this is the pair that says the delete's
/// cascade is driven by the Archive and not by "a delete happened".
#[tokio::test]
async fn delete_stage_relocating_elsewhere_flags_no_sessions() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-delother-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let (sm, wm) = build_managers(&dir, db.clone());
    let space = "/cmd-archive/delother";
    let task = board_with_linked_card(&db, space, &["sess-not-archived"]);
    // Out of the column being deleted, so the delete has nothing to relocate: the arm
    // storage answers with an EMPTY list, which is "nothing moved into the Archive" and
    // not "I did not look" (Task 1's doc on the return value).
    db.move_task(space, &task, "backlog", crate::storage::MoveAuthor::Person)
        .expect("move the card out of `doing` first");

    delete_stage_inner(&db, &sm, &batched, &wm, space, "doing", Some("approved"))
        .await
        .expect("the delete relocates an empty column to a NON-archive destination");

    assert!(
        !archived(&db, "sess-not-archived"),
        "the Session whose card is in `backlog` is untouched — a delete is not an \
         archive unless the destination says so"
    );
}

/// (the link row is the scope, not the Space) two cards in DIFFERENT Spaces, both
/// with links: archiving one card's links flags only that card's Sessions.
///
/// The reason this is worth a test is the shape of the two doors: `move_task` reads
/// `db.task_sessions(task_id)` and `delete_stage` reads it once per relocated id, so
/// BOTH doors pass link rows in and neither ever asks "what Sessions exist". Pinning
/// the scope once, at the core, covers both.
#[test]
fn the_cascade_flags_the_links_it_is_handed_and_nothing_else() {
    let dir = crate::test_support::ScratchDir::in_env_temp("cmd-archive-scope-", "db");
    let db = Arc::new(Db::open(&dir.join("t.db")).expect("db opens"));
    let batched = batched_for(&db);
    let in_one = board_with_linked_card(&db, "/cmd-archive/scope-a", &["sess-in-one"]);
    let in_two = board_with_linked_card(&db, "/cmd-archive/scope-b", &["sess-in-two"]);

    let links: Vec<TaskSessionRow> = db.task_sessions(&in_one).expect("the first card's links");
    assert_eq!(
        db.task_sessions(&in_two)
            .expect("the second card's links")
            .len(),
        1,
        "the non-vacuity: the OTHER card really does have a link that could be flagged"
    );
    let live = archive_linked_sessions_core(&db, &batched, &links, &|_| false);

    assert!(live.is_empty(), "nothing was live");
    assert!(archived(&db, "sess-in-one"), "the handed link is flagged");
    assert!(
        !archived(&db, "sess-in-two"),
        "the other card's Session is not — one card's links, one card's cascade"
    );
}
