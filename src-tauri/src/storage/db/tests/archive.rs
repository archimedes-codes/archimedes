//! Tests for `db/archive.rs`: the one **Stage** slug a slug may name (ADR 0124), the fixture
//! column the seed inserts on EVERY board read, the derived `archived` fact, and the two
//! storage-side refusals that keep the fixture standing.
//!
//! THE SUBJECT, and what is deliberately NOT here. This child owns the Archive as a ROW and as a
//! READ: the slug const, the seed's insert-if-missing, the refusal to delete it, the
//! `(stage_slug = 'archive') AS archived` expression, and `MoveOutcome::archives` as the fact a
//! move into that column reports. What it does NOT own is the CASCADE — flagging and closing the
//! Sessions a move into the Archive archives — because that needs the `SessionManager`, which
//! `storage` cannot name, and it is not this change's to test.
//!
//! WHY THIS CHILD EXISTS RATHER THAN A SECTION IN [`super::stage_lifecycle`]. ADR 0113 mirrors the
//! production split: `db/archive.rs` is its own production sibling, so its tests get their own
//! same-named child. The subject boundary is also the one the ADR draws — every other board
//! concept reads its behaviour from its row (`on_enter_skill`, `next_slugs`, `sort_order`, `auto`)
//! and this is the single column whose meaning is keyed off a NAME, which is exactly why it is a
//! file of three items and not a fourth entry in `DEFAULT_STAGES`.
//!
//! WHY THIS FILE PANICS ON A POISONED MUTEX (AGENTS.md's poisoned-mutex rule): the
//! `.expect("db mutex poisoned")` sites below reach past `Db`'s own verbs to HAND-INSERT a row no
//! verb can produce (a Space's own `archive` column) and to read raw counts, so they guard `Db`'s
//! ONE shared `rusqlite::Connection` — a single, shared resource a panic mid-transaction can leave
//! genuinely unusable — and panic rather than recover, the same discriminator
//! [`super::stage_lifecycle`]'s header records for its own sites.

use rusqlite::params;

use crate::storage::db::archive::{is_archive_slug, ARCHIVE_SLUG};
use crate::storage::db::*;

use crate::storage::db::rows::TASK_COLUMNS;

use super::support::*;

/// (ADR 0124's rule, stated narrow) `archive` is the ONE slug a slug may name, and the predicate
/// is the fact's only owner.
///
/// The TS mirror is `ARCHIVE_STAGE_SLUG` in `src/lib/archiveStage.ts`. There is deliberately NO
/// cross-language source-text pin between the two — `src/lib/ipc/events.test.ts:16-24` records that
/// shape as retired — so each side pins its own literal against the same string instead, and this
/// is the Rust half. A rename on either side reddens its own side naming the literal.
#[test]
fn the_archive_slug_constant_is_the_one_slug_a_slug_may_name() {
    assert_eq!(
        ARCHIVE_SLUG, "archive",
        "the one slug a slug may name (ADR 0124) — the TS mirror `ARCHIVE_STAGE_SLUG` in \
         `src/lib/archiveStage.ts` pins the same string"
    );
    assert!(
        is_archive_slug(ARCHIVE_SLUG),
        "the predicate agrees with the const it is built from"
    );
    assert!(
        !is_archive_slug("Archive"),
        "the match is the SLUG and not the LABEL — a column labelled `Archive` under a different \
         slug is user data, not the fixture"
    );
    assert!(
        !is_archive_slug("done"),
        "no other board concept is keyed off a slug: `backlog` / `research` / `approved` / `doing` \
         / `done` are only the SEED, and adding a second load-bearing slug is a new ADR"
    );
}

/// (the duplication that IS real, pinned) the SQL expression hardcodes the slug and the `const`
/// holds it again, so a VALUE comparison — not a source-text grep — is what keeps the two honest.
#[test]
fn the_derived_archived_expression_and_the_slug_const_agree() {
    assert_eq!(
        TASK_COLUMNS[10],
        format!("(stage_slug = '{ARCHIVE_SLUG}') AS archived"),
        "the derived `archived` expression and ARCHIVE_SLUG have drifted apart"
    );
    assert_eq!(
        TASK_COLUMNS.len(),
        12,
        "the expression is the ELEVENTH entry — `tags` appended as the TWELFTH and LAST — \
         so no positional index in `create_task`'s `INSERT`, `move_task`'s `UPDATE` or \
         `delete_stage`'s bulk relocation moves, the same convention `next_outcomes` and \
         `ready` each followed"
    );
}

/// (the seed, every read) a fresh Space's first board read gets SIX columns, the Archive last, and
/// a second read still gets six — the insert is idempotent because `stages` is keyed
/// `(space_path, slug)`.
#[test]
fn every_board_read_seeds_the_archive_column() {
    let (_dir, db, space) = seeded("archive-seed");

    let board = db.get_board(&space).expect("get_board seeds the Archive");
    let slugs: Vec<&str> = board.iter().map(|c| c.stage.slug.as_str()).collect();
    assert_eq!(
        slugs,
        vec!["backlog", "research", "approved", "doing", "done", "archive"],
        "the five defaults AND the fixture column, the Archive last"
    );
    let archive = board
        .iter()
        .find(|c| c.stage.slug == ARCHIVE_SLUG)
        .expect("the Archive row is on the board");
    assert_eq!(archive.stage.label, "Archive");
    assert_eq!(
        archive.stage.sort_order, 5,
        "the bottom-join idiom `create_stage` uses, so the Archive lands AFTER every column the \
         Space already has"
    );
    assert_eq!(archive.stage.on_enter, "none");
    assert_eq!(
        archive.stage.on_enter_skill, None,
        "`on_enter_skill` is absent from the INSERT's column list, so the DDL's NULL governs"
    );
    assert!(
        !archive.stage.auto,
        "the Archive ships UNCONNECTED and not auto-advancing — an upgrade must not archive a \
         card nobody asked to archive"
    );
    assert!(
        archive.stage.next_slugs.is_none(),
        "the seed seeds NO graph for the Archive either (ADR 0099: NULL is unconfigured)"
    );

    let again = db.get_board(&space).expect("second get_board");
    assert_eq!(
        again.len(),
        6,
        "a second read re-runs the seed and gains NOTHING — `INSERT OR IGNORE` against the \
         `PRIMARY KEY (space_path, slug)`"
    );
    assert_eq!(
        raw_i64s(
            &db,
            &format!(
                "SELECT COUNT(*) FROM stages WHERE space_path = '{space}' AND slug = '{ARCHIVE_SLUG}'"
            )
        )
        .first(),
        Some(&1),
        "exactly one Archive row after two reads — a re-seed that duplicated the column would \
         duplicate every board column's rendering"
    );
}

/// (the seed heals an EXISTING Space — the first time it ever has) a Space that already has the
/// five columns keeps them exactly as they were and gains the Archive on its next board read, with
/// no migration.
#[test]
fn an_existing_five_column_board_gains_the_archive_on_next_read() {
    let (_dir, db, space) = seeded("archive-heal");
    // Five columns WITHOUT `get_board`: `create_stage` does not seed, so the board really is the
    // pre-ADR-0124 five-column board a person has been using.
    for (slug, label) in [
        ("backlog", "Backlog"),
        ("research", "Research"),
        ("approved", "Approved"),
        ("doing", "Doing"),
        ("done", "Done"),
    ] {
        db.create_stage(&space, slug, label, None)
            .expect("create the pre-0124 column");
    }
    assert_eq!(
        db.list_stages(&space).expect("list_stages").len(),
        5,
        "the fixture really is a five-column board before the read"
    );

    let board = db
        .get_board(&space)
        .expect("the next board read heals the fixture in");
    let shaped: Vec<(&str, i64)> = board
        .iter()
        .map(|c| (c.stage.slug.as_str(), c.stage.sort_order))
        .collect();
    assert_eq!(
        shaped,
        vec![
            ("backlog", 0),
            ("research", 1),
            ("approved", 2),
            ("doing", 3),
            ("done", 4),
            ("archive", 5),
        ],
        "the five kept the `sort_order` their owner arranged and the Archive joined at the END — \
         ADR 0124's \"Existing Spaces gain the column on their next board read, with no migration\""
    );

    // `create_task` is the seed's OTHER caller, and it must heal too (it is reachable without the
    // board ever having been opened).
    let other = format!("{space}/create-task-path");
    for (slug, label) in [("inbox", "Inbox"), ("later", "Later")] {
        db.create_stage(&other, slug, label, None)
            .expect("a hand-made column");
    }
    let card = db
        .create_task(&other, "heals too", None, None)
        .expect("create_task seeds");
    assert_eq!(
        card.stage_slug, "inbox",
        "a new card still files into the FIRST column — the Archive lands last by `sort_order`, \
         so `ORDER BY sort_order ASC, slug ASC LIMIT 1` is untouched"
    );
    let healed_rows = db.list_stages(&other).expect("list_stages");
    let healed: Vec<&str> = healed_rows.iter().map(|s| s.slug.as_str()).collect();
    assert_eq!(
        healed,
        vec!["inbox", "later", "archive"],
        "`create_task`'s seed call runs the Archive insert too, and it lands last"
    );
}

/// (a Space that made its own Archive keeps it) the seed is insert-if-missing, not insert-or-clobber:
/// a person's own `archive` column is user data, and its `label` is what the board shows.
#[test]
fn a_space_that_made_its_own_archive_column_is_left_alone() {
    let (_dir, db, space) = seeded("archive-own");
    // Hand-INSERT the row a person would have made by hand: the slug the fixture wants, a label
    // they chose, and a `sort_order` of their own. `create_stage` cannot produce this AFTER a board
    // read (the slug would be taken), which is exactly why it goes in through raw SQL.
    db.conn
        .lock()
        .expect("db mutex poisoned")
        .execute(
            "INSERT INTO stages (space_path, slug, label, sort_order) VALUES (?1, ?2, ?3, ?4)",
            params![space, ARCHIVE_SLUG, "Graveyard", 9],
        )
        .expect("hand-insert the person's own archive column");

    let board = db
        .get_board(&space)
        .expect("the board read runs the seed against an existing archive row");
    let archives: Vec<&str> = board
        .iter()
        .filter(|c| c.stage.slug == ARCHIVE_SLUG)
        .map(|c| c.stage.label.as_str())
        .collect();
    assert_eq!(
        archives,
        vec!["Graveyard"],
        "the person's label survives and there is EXACTLY ONE archive row — `INSERT OR IGNORE` \
         discards the seeded one rather than clobbering theirs"
    );
    assert_eq!(
        board
            .iter()
            .map(|c| c.stage.slug.as_str())
            .collect::<Vec<_>>(),
        vec!["archive"],
        "a Space that hand-made ONLY the Archive still has one column, not two"
    );
}

/// (ADR 0124's forced refusal) the seed re-inserts on every board read, so a permitted delete would
/// revive the column silently on the next read. `delete_stage` refuses the slug by NAME, first, and
/// writes nothing — not a relocation, not a delete.
#[test]
fn delete_stage_refuses_the_archive_and_writes_nothing() {
    let (_dir, db, space) = seeded("archive-undelete");
    db.get_board(&space).expect("seed the fixture in");
    let card = db
        .create_task(&space, "parked", None, Some(ARCHIVE_SLUG))
        .expect("a card sitting in the Archive");

    // A destination is supplied, so a permissive verb would have relocated the card AND deleted the
    // column before anyone noticed.
    let err = db
        .delete_stage(&space, ARCHIVE_SLUG, Some("done"))
        .expect_err("the Archive is not deletable");
    match &err {
        BoardError::ArchiveUndeletable { slug } => {
            assert_eq!(slug, ARCHIVE_SLUG, "the refusal names what it refused");
        }
        other => panic!("expected ArchiveUndeletable, got {other:?}"),
    }
    assert_eq!(
        err.to_string(),
        "stage archive is the Archive and cannot be deleted — it is a fixture column (ADR 0124)",
        "the sentence the person reads verbatim"
    );

    let board = db.get_board(&space).expect("get_board after the refusal");
    assert_eq!(board.len(), 6, "the refusal deleted nothing");
    assert_eq!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .stage_slug,
        ARCHIVE_SLUG,
        "and relocated nothing — the refusal runs before the destination check, so a refused \
         Archive delete neither moves a card nor removes a column"
    );
}

/// (the derived fact, on the way IN) a move into the Archive reports `archives: true`, and the card
/// reads `archived == true` out of the SELECT — no stored flag anywhere.
#[test]
fn a_card_moved_into_the_archive_reports_archives_true() {
    let (_dir, db, space) = seeded("archive-in");
    db.get_board(&space).expect("seed the fixture in");
    let card = db
        .create_task(&space, "finished for good", None, None)
        .expect("create_task");
    assert!(
        !card.archived,
        "a brand-new card in `backlog` is not archived"
    );

    let outcome = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Person)
        .expect("move_task into the Archive (a Person's drag)");
    assert!(
        outcome.archives,
        "the destination ARCHIVES the card — and with it every Session linked to it"
    );
    assert_eq!(
        outcome.on_enter, "none",
        "the Archive ships with the DDL's `on_enter` default: the archive is a column, not a boost"
    );
    let read = db.get_task(&card.id).expect("get_task").expect(
        "the card is still findable — ADR 0124: an archived Task is found by the \
                 existing tools, it is just archived",
    );
    assert!(
        read.archived,
        "`archived` is DERIVED in the SELECT (`(stage_slug = 'archive') AS archived`), so a card \
         the row says is in the Archive reads archived on every read path"
    );
}

/// (the derived fact, on the way OUT) a move out of the Archive reports `archives: false` and the
/// card stops reading archived — the derivation has no memory, which is the whole point of not
/// storing it.
#[test]
fn a_card_moved_out_of_the_archive_reports_archives_false() {
    let (_dir, db, space) = seeded("archive-out");
    db.get_board(&space).expect("seed the fixture in");
    let card = db
        .create_task(&space, "unarchived", None, Some(ARCHIVE_SLUG))
        .expect("a card that starts archived");
    assert!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .archived,
        "the fixture needs the card to START archived, or the move out proves nothing"
    );

    let back = db
        .move_task(&space, &card.id, "doing", MoveAuthor::Person)
        .expect("move out of the Archive");
    assert!(
        !back.archives,
        "every destination but the Archive answers `false` — the fact is the destination's slug, \
         not the card's history"
    );
    assert!(
        !db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .archived,
        "and the read follows the row: no stored flag to clear, so nothing can be left stale"
    );

    let onward = db
        .move_task(&space, &card.id, "done", MoveAuthor::Person)
        .expect("and a later move anywhere else");
    assert!(
        !onward.archives,
        "a move between two ordinary columns archives nothing"
    );
}

/// (the ids the command layer needs) a relocation INTO the Archive returns the cards that moved, so
/// the cascade Task 2 hangs off this has a list without re-reading the board. One bulk `UPDATE`
/// still, `updated_at` still untouched.
#[test]
fn delete_stage_relocating_into_the_archive_returns_the_moved_ids() {
    let (_dir, db, space) = seeded("archive-relocate");
    db.get_board(&space).expect("seed the fixture in");
    let first = db
        .create_task(&space, "doomed one", None, Some("doing"))
        .expect("create");
    let second = db
        .create_task(&space, "doomed two", None, Some("doing"))
        .expect("create");
    let bystander = db
        .create_task(&space, "stays put", None, Some("backlog"))
        .expect("create");
    // Plant a DISTINCTLY old `updated_at` rather than trusting the one `create_task` stamped: a
    // relocation landing in the same millisecond would otherwise leave "untouched" green by
    // accident (the `stage_lifecycle` relocation pin's argument, one file over).
    const PLANTED: i64 = 1000;
    for id in [&first.id, &second.id] {
        db.conn
            .lock()
            .expect("db mutex poisoned")
            .execute(
                "UPDATE tasks SET updated_at = 1000 WHERE id = ?1",
                params![id],
            )
            .expect("plant the old timestamp");
    }

    let moved = db
        .delete_stage(&space, "doing", Some(ARCHIVE_SLUG))
        .expect("delete a column, relocating into the Archive");
    let mut got = moved.clone();
    got.sort();
    let mut wanted = vec![first.id.clone(), second.id.clone()];
    wanted.sort();
    assert_eq!(
        got, wanted,
        "the returned ids are EXACTLY the cards that were in the doomed column — the command \
         cannot know which cards moved, and the per-card `move_task` route is the \
         five-compactions bug"
    );
    assert!(
        !moved.contains(&bystander.id),
        "a card the caller never touched is not in the list"
    );

    for id in [&first.id, &second.id] {
        let card = db.get_task(id).expect("get_task").expect("the card");
        assert_eq!(card.stage_slug, ARCHIVE_SLUG, "the card moved in");
        assert!(card.archived, "and the read agrees it is archived");
        assert_eq!(card.updated_at, PLANTED, "`updated_at` is UNTOUCHED");
    }
    assert_eq!(
        db.list_stages(&space).expect("list_stages").len(),
        5,
        "the doomed column is gone and the Archive survived — the refusal above is what keeps \
         the surviving count at five and not four"
    );
}

// ── the model's door into the Archive (the plan's "no tool verb can move a card into
//    the Archive") ────────────────────────────────────────────────────────────────

/// Is `to` forward-reachable from `from`, asked the way `move_task` asks it — from
/// `Db`'s own guard.
///
/// The test needs to say "the walk says NO and the door still refuses", so it needs
/// the walk's answer as a fact of its own and not as an absence behind a refusal. The
/// guard is scoped and DROPPED before the caller touches a `Db` verb, because the
/// connection mutex is not reentrant (ADR 0119 §2) and holding it across `move_task`
/// would hang rather than fail.
fn reachable(db: &Db, space: &str, from: &str, to: &str) -> bool {
    let guard = db.conn.lock().expect("db mutex poisoned");
    super::super::edges::forward_reachable(&guard, space, from, to).expect("the BFS only reads")
}

/// (the plan's done-when, on a CONFIGURED graph) a model's move into the Archive is
/// refused on a board where `forward_reachable` says the Archive is NOT reachable, and
/// the SAME call from a person lands.
///
/// WHY THE DEFAULT BOARD CANNOT PROVE THIS AND WHY THIS TEST EXISTS. On a seeded board
/// the Archive is inserted at `MAX(sort_order) + 1`, so it sits right of `done` and the
/// `sort_order + 1` fallback chain walks into it — `ForwardMoveRefused` fires and every
/// archive-refusal test written against that board is green. That is a green that
/// belongs to the board's SHAPE and not to the door: `forward_reachable` applies the
/// fallback per row and never over a configured `Some(vec)`, so a Space whose owner
/// drew its own edges gets an edge set that says exactly what it says. Configuring
/// `backlog → doing` and `doing → []` ends the walk at `doing` and `archive` is never
/// visited — and the pre-assertion below says so out loud, so this test cannot be
/// quietly rewritten into the default-board case it exists to replace.
#[test]
fn a_model_cannot_move_a_card_into_the_archive_on_a_configured_graph_and_a_person_can() {
    let (_dir, db, space) = seeded("archive-model-configured");
    db.get_board(&space).expect("seed the six columns");
    let card = db
        .create_task(&space, "filed away", None, Some("backlog"))
        .expect("create_task in `backlog`");
    // A graph the owner drew, that terminates and never names the Archive. Both rows
    // are CONFIGURED (`Some`), so the `sort_order + 1` fallback contributes nothing to
    // either and the walk has no way to walk past the edge the person drew.
    db.set_stage_next(&space, "backlog", &["doing".to_string()], &[None])
        .expect("configure `backlog → doing`");
    db.set_stage_next(&space, "doing", &[], &[])
        .expect("configure `doing →` nothing");

    assert!(
        !reachable(&db, &space, "backlog", ARCHIVE_SLUG),
        "the fixture is the whole test: if the walk reaches the Archive here, this is \
         the default-board case again and the pin proves nothing"
    );

    let err = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Model)
        .expect_err("no tool verb may move a card into the Archive, reachability or not");
    match &err {
        BoardError::ArchiveMoveRefused { task_id, to } => {
            assert_eq!(task_id, &card.id, "the refusal names the card it refused");
            assert_eq!(to, ARCHIVE_SLUG, "and the column it refused to enter");
        }
        other => panic!(
            "expected ArchiveMoveRefused, got {other:?} — a `ForwardMoveRefused` here \
             means the board shape was reached by the walk after all"
        ),
    }
    assert_eq!(
        err.to_string(),
        format!(
            "cannot move {} to archive: only a person may move a card into the Archive",
            card.id
        ),
        "the sentence the model reads verbatim, spelled as a literal so a rewording \
         reddens HERE and the `agent/board_error_map.rs` copy beside it"
    );
    assert_eq!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .stage_slug,
        "backlog",
        "a refused move writes NOTHING — the refusal is before the `UPDATE`"
    );
    assert!(
        !db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .archived,
        "and the derived flag agrees: the card is not archived"
    );

    // The person's door, SAME arguments — a drag to the Archive is the feature, and
    // the auto-chain moves through this same door (`MoveAuthor::Person`).
    let landed = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Person)
        .expect("a person's drag into the Archive still lands");
    assert!(
        landed.archives,
        "and it still reports the arrival fact the cascade hangs off"
    );
    assert!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .archived,
        "the card is archived, exactly as it was before the gate existed"
    );
}

/// (the plan's done-when, on a REORDERED board) `reorder_stages` writes any
/// `sort_order` it is handed and checks nothing about the Archive, so a board can put
/// the Archive FIRST. The forward gate is a gate on FORWARDNESS and not on the
/// Archive, so a move that is now sideways-or-backward walks straight through it — and
/// the Archive refusal is what closes that.
#[test]
fn a_model_cannot_move_a_card_into_the_archive_after_the_board_is_reordered() {
    let (_dir, db, space) = seeded("archive-model-reordered");
    db.get_board(&space).expect("seed the six columns");
    let card = db
        .create_task(&space, "filed away", None, Some("backlog"))
        .expect("create_task in `backlog`");
    // The Archive dragged to the LEFT-hand end. Every remaining column keeps the order
    // it had, so `backlog`'s `sort_order + 1` neighbour is `research` and the chain
    // runs rightwards off the board without ever stepping on `archive`.
    let reordered: Vec<String> = [
        "archive", "backlog", "research", "approved", "doing", "done",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    db.reorder_stages(&space, &reordered)
        .expect("reorder the board, Archive first");
    assert_eq!(
        db.list_stages(&space)
            .expect("list_stages")
            .first()
            .expect("a board has a first column")
            .slug,
        ARCHIVE_SLUG,
        "the fixture is the whole test: the Archive is now the LEFT-MOST column"
    );

    assert!(
        !reachable(&db, &space, "backlog", ARCHIVE_SLUG),
        "and the walk agrees it is unreachable — the fallback walks rightwards, away \
         from it"
    );

    let err = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Model)
        .expect_err("the Archive is refused on a reordered board too, not just a fresh one");
    assert!(
        matches!(&err, BoardError::ArchiveMoveRefused { .. }),
        "expected ArchiveMoveRefused, got {err:?}"
    );
    assert_eq!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .stage_slug,
        "backlog",
        "the card did not move"
    );

    db.move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Person)
        .expect("and the person's drag still lands on a reordered board");
}

/// (the refusal's ORDER is the policy, on the one board shape that can tell) a model's
/// move into the Archive answers `ArchiveMoveRefused` and NOT `ForwardMoveRefused` on a
/// SEEDED board — the only board where the two answers differ.
///
/// WHY THIS TEST EXISTS WHEN THE TWO ABOVE IT DO NOT. Those two build a board where
/// `forward_reachable` says `false` — a configured graph that never names the Archive,
/// and a board dragged with the Archive first. On both of those a walk-first
/// implementation refuses with `ForwardMoveRefused` too, because the destination is
/// unreachable and the fallback below the walk never fires. So all three existing
/// tests stay GREEN with the `is_archive_slug` check moved BELOW the walk, and the
/// ordering the doc comments call load-bearing — `db/mod.rs`'s variant doc ("This arm
/// is checked BEFORE the walk"), the inline comment here ("THE ARCHIVE IS REFUSED
/// BEFORE THE WALK"), `CONTEXT.md`, and ADR 0124's amendment — had NO test
/// behind it. That is a pin that passes on the broken thing, and this is the missing
/// shape: on a seeded board the Archive IS forward-reachable (the seed inserts it at
/// `MAX(sort_order) + 1` and `done`'s `sort_order + 1` fallback walks into it), so a
/// relocated check answers the WRONG variant. The refusal is the same refusal either
/// way — nothing lands — which is exactly why only the variant's IDENTITY distinguishes
/// them, and why this test asserts the identity and not the outcome.
///
/// THE PRE-ASSERTION IS THE TEST'S OWN PREMISE. `reachable` says `true` here, the exact
/// opposite of the other two tests' `!reachable`, so this cannot be quietly edited into
/// one of them: if the seeded board ever stops reaching the Archive, this test reddens
/// on its premise instead of silently becoming a duplicate.
#[test]
fn a_model_moving_into_the_archive_on_a_seeded_board_is_refused_as_the_archive_and_not_as_the_walk()
{
    let (_dir, db, space) = seeded("archive-model-seeded-order");
    db.get_board(&space).expect("seed the six columns");
    let card = db
        .create_task(&space, "finished, filing away", None, Some("done"))
        .expect("create_task in `done` — the column the Archive sits right of");

    assert!(
        reachable(&db, &space, "done", ARCHIVE_SLUG),
        "the fixture is the whole test: on a seeded board the Archive MUST be \
         forward-reachable via the `sort_order + 1` fallback, or this is the \
         unreachable-board case again and the ordering pin proves nothing"
    );

    let err = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Model)
        .expect_err("no tool verb may move a card into the Archive");
    assert!(
        matches!(&err, BoardError::ArchiveMoveRefused { .. }),
        "expected ArchiveMoveRefused, got {err:?} — the walk's variant must NOT be what \
         this door answers, even though on this board the walk's own answer is `true`: a \
         `ForwardMoveRefused` here means the archive check ran AFTER the walk, so the \
         answer is the board's SHAPE and not the door, and it would flip to a landing on \
         any board the owner reordered or drew their own edges on"
    );

    assert_eq!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .stage_slug,
        "done",
        "and whichever variant it is, the refusal is before the `UPDATE` — the card did \
         not move"
    );

    // The person's door, SAME arguments: this board shape is the one a real drag
    // happens on, so the refusal must not have leaked onto it.
    let landed = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Person)
        .expect("a person's drag into the Archive lands on the seeded board");
    assert!(
        landed.archives
            && db
                .get_task(&card.id)
                .expect("get_task")
                .expect("the card")
                .archived,
        "the card arrives and reads archived — the gate binds the model's door alone"
    );
}

/// (the refusal's ORDER is the policy, on the FOURTH board shape) a model's move into the
/// Archive on a `board_strict = 1` Space whose graph does not name the Archive answers
/// `StrictMoveRefused` and NOT `ArchiveMoveRefused`.
///
/// WHY ASSERTING THE STRICT VARIANT IS THE POINT. The three tests above this one all run
/// with `board_strict = 0`, so between them they cannot see the Strict gate at all — and
/// the Strict gate sits ABOVE the `match author` whose `Model` arm holds the Archive
/// check (`db/tasks.rs`). On a strict Space it reads the card's row and the FROM stage's
/// `next_slugs` and answers first, so the archive check is SECOND IN THE CHAIN, not first.
/// This test pins that: it records which variant answers, and therefore that the prose in
/// `db/tasks.rs`, `db/mod.rs`, `commands/tasks/archive_cascade.rs`, `CONTEXT.md` and ADR
/// 0124's amendment is right that the archive check runs before the reachability WALK and
/// may be pre-empted by the gate above it. Before this test the set could not tell those
/// two orders apart, which is exactly how the "FIRST, before any read of the card's own
/// row" claim survived a review.
///
/// NOTHING LANDS EITHER WAY, and that is why this is a prose fix and not a data bug. Both
/// refusals are refuse-before-write, so the card stays put whichever arm fires; what the
/// model is TOLD differs, and a sentence claiming the archive check is unconditional would
/// read as "moving to `archive` is legal once it is an allowed edge". Hoisting the archive
/// check above the Strict gate would change what a strict board says, so the claim moved to
/// match the code and not the other way round.
///
/// THE FIXTURE IS THE TEST. `board_strict = 1` plus a CONFIGURED `backlog → done` that
/// never names the Archive is the pair that puts the Strict arm in front: unconfigured
/// `NULL` passes the gate (ADR 0099) and would let the archive check answer instead, and
/// flag 0 skips the gate entirely — so both of those collapse this to a test above it.
///
/// AND THIS TEST DOES NOT COVER THE OTHER HALF. Every test here that reaches the archive
/// check runs at `board_strict = 0` — the three above it never set the flag at all — and this
/// one runs on a graph that does NOT name the Archive, so between them they only ever show the
/// Strict gate ANSWERING. They cannot show it PASSING an edge into the Archive and the archive
/// check refusing behind it, which is the case that keeps a model from filing a card there with
/// its Sessions still live; `a_model_moving_into_the_archive_on_a_strict_board_is_refused_as_the_archive_when_the_edge_allows_it`
/// (immediately below) is that case, and it exists because guarding the check with
/// `strict != 1` — "the Strict gate already handles this" — leaves every test above it GREEN
/// and is wrong.
#[test]
fn a_model_moving_into_the_archive_on_a_strict_board_is_refused_by_the_strict_gate_first() {
    let (_dir, db, space) = seeded("archive-model-strict-order");
    db.upsert_space(&space, false).expect("upsert_space");
    db.set_board_strict(&space, true).expect("strict ON");
    db.get_board(&space).expect("seed the six columns");
    let card = db
        .create_task(
            &space,
            "filed away on a strict board",
            None,
            Some("backlog"),
        )
        .expect("create_task in `backlog`");
    // A graph the owner drew that never names the Archive, so the Strict gate has an
    // answer to give — `archive` is not one of `backlog`'s outgoing edges.
    db.set_stage_next(&space, "backlog", &["done".to_string()], &[None])
        .expect("configure `backlog → done`");

    let err = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Model)
        .expect_err(
            "no tool verb may move a card into the Archive, and a strict board \
                     refuses it before the door beside the walk is even consulted",
        );
    match &err {
        BoardError::StrictMoveRefused { from, to, allowed } => {
            assert_eq!(from, "backlog", "the FROM stage is named");
            assert_eq!(to, ARCHIVE_SLUG, "and the destination it refused");
            assert_eq!(
                allowed, "done",
                "and the edge the graph does allow — the sentence a model on a strict \
                 board reads, and NOT the Archive sentence"
            );
        }
        other => panic!(
            "expected StrictMoveRefused, got {other:?} — an `ArchiveMoveRefused` here \
             means the archive check runs ABOVE the Strict gate, which is the ordering \
             the prose in `db/tasks.rs`, `db/mod.rs`, `archive_cascade.rs`, `CONTEXT.md` \
             and ADR 0124's amendment now says it does NOT"
        ),
    }
    assert_eq!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .stage_slug,
        "backlog",
        "and the refusal still writes NOTHING — the variant differs, the outcome does not"
    );
    assert!(
        !db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .archived,
        "the derived flag agrees: the card is not archived"
    );
}

/// (the FIFTH board shape, and the one the four tests above it cannot see) a model's move
/// into the Archive on a `board_strict = 1` Space whose graph DOES name the Archive answers
/// `ArchiveMoveRefused` — the Strict gate PASSES here, so this door is the only thing left
/// between a model and a card filed in the Archive with its Sessions still live.
///
/// WHY THE STRICT TEST ABOVE IT DOES NOT COVER THIS, AND WHY A MUTATION IS THE PROOF. Guard
/// the archive check with `strict != 1` — the plausible reading being "the Strict gate already
/// handles this" — and every other test in the suite stays GREEN. That reading is wrong, and
/// the test above cannot catch it: its `backlog → done` never names the Archive, so the Strict
/// gate legitimately answers first and the door below it is never consulted. Here the edge DOES
/// name the Archive, so the Strict gate passes it (it refuses only what the graph does not
/// declare, and `NULL`/declared are the only states it knows: ADR 0099) and the walk says
/// `true` — both pre-asserted below, because that pair IS the fixture. Remove the check and
/// nothing on this board refuses on the Archive's BEHALF.
///
/// WHY THE VARIANT'S IDENTITY IS THE ASSERTION AND NOT THE OUTCOME. What a model landing a
/// card here costs is the CASCADE: arriving in the Archive flags every linked Session and
/// closes the live ones, and that lives in `commands/tasks/archive_cascade.rs`, above a
/// `storage` door that cannot reach it — `agent/host_tools/exec/board.rs` holds an `Arc<Db>`
/// and nothing else. So a model that got `Ok` would read `archived: true` off the derived
/// column with every linked Session still running. Measured against the `strict != 1` guard,
/// THIS fixture answers `ForwardMoveRefused` rather than landing — the walk does say `true`
/// here, so the board's shape happens to catch what the door let through — which means an
/// assertion that only the card stayed put would pass on the broken implementation. That is
/// AGENTS.md's "a pin that passes on the broken thing", and it is why this asserts the NAME
/// and not the landing. The landing is real and it was measured, on the strict board this
/// check is the only guard of: `board_strict = 1` with `next_slugs` left `NULL` (the gate
/// passes unconditionally, ADR 0099) and the Archive dragged to the left-hand end (the walk
/// says `false`), where the guarded check answers `Ok(MoveOutcome { archives: true })` and the
/// card reads `stage_slug = "archive"`, `archived = true` with every linked Session still live.
/// No test above this one can see that board either — the two that build a walk-says-`false`
/// board both run at `board_strict = 0`, so the Strict gate never enters the picture.
///
/// THE PERSON'S CONTROL IS THE NON-VACUITY CHECK. The same call on the same graph from
/// `MoveAuthor::Person` lands, so a GREEN here is not a board the Archive was unreachable on:
/// the refusal belongs to the model's door and to nothing else about this fixture.
#[test]
fn a_model_moving_into_the_archive_on_a_strict_board_is_refused_as_the_archive_when_the_edge_allows_it(
) {
    let (_dir, db, space) = seeded("archive-model-strict-edge");
    db.upsert_space(&space, false).expect("upsert_space");
    db.set_board_strict(&space, true).expect("strict ON");
    db.get_board(&space).expect("seed the six columns");
    let card = db
        .create_task(
            &space,
            "filed away on a strict board that draws the edge",
            None,
            Some("backlog"),
        )
        .expect("create_task in `backlog`");
    // THE ONE LINE THAT SEPARATES THIS TEST FROM THE ONE ABOVE IT. The owner drew an edge
    // INTO the Archive, so the Strict gate has an allowed answer for `archive` and steps
    // aside instead of answering.
    db.set_stage_next(&space, "backlog", &[ARCHIVE_SLUG.to_string()], &[None])
        .expect("configure `backlog → archive`");

    assert!(
        db.board_strict(&space).expect("board_strict"),
        "the fixture is the whole test: the Strict gate must be ON, or this is the \
         `board_strict = 0` case the three tests above the strict one already run"
    );
    assert!(
        reachable(&db, &space, "backlog", ARCHIVE_SLUG),
        "and the walk says the Archive is REACHABLE — the configured edge names it, so this \
         is not the unreachable-board case either: the Strict gate passes and the walk passes, \
         which is what leaves the archive check as the only door"
    );

    let err = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Model)
        .expect_err(
            "an edge that allows the move does not open the Archive to a model — the Strict \
             gate passing is not an authorisation of the destination, and only this door \
             knows what the Archive is",
        );
    match &err {
        BoardError::ArchiveMoveRefused { task_id, to } => {
            assert_eq!(task_id, &card.id, "the refusal names the card it refused");
            assert_eq!(to, ARCHIVE_SLUG, "and the column it refused to enter");
        }
        other => panic!(
            "expected ArchiveMoveRefused, got {other:?} — on this board the Strict gate \
             passes (the edge is declared) and the walk says `true`, so any other variant \
             means the archive check was skipped on a strict Space and the answer came from a \
             gate that has no idea what the Archive is"
        ),
    }
    assert_eq!(
        db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .stage_slug,
        "backlog",
        "and the refusal writes NOTHING — the card is still in `backlog`"
    );
    assert!(
        !db.get_task(&card.id)
            .expect("get_task")
            .expect("the card")
            .archived,
        "the derived flag agrees: the card is not archived, so the cascade this refusal \
         protects was never skipped"
    );

    // The person's door, SAME arguments on the SAME graph — the edge is declared and their
    // drag lands, so the GREEN above is a fact about the door and not about a board the
    // Archive could not be reached on.
    let landed = db
        .move_task(&space, &card.id, ARCHIVE_SLUG, MoveAuthor::Person)
        .expect("a person's drag into the Archive lands when the edge allows it");
    assert!(
        landed.archives
            && db
                .get_task(&card.id)
                .expect("get_task")
                .expect("the card")
                .archived,
        "the card arrives and reads archived — the gate binds the model's door alone"
    );
}

/// (the born-archived card is INERT, and that is a measured fact and not an argument) a
/// card CREATED in the Archive arrives with ZERO `task_sessions` rows, so the cascade the
/// Archive refusal exists to protect has nothing to run on.
///
/// WHY THIS IS PINNED AND NOT ASSERTED. `Db::create_task`'s explicit-slug arm validates
/// only `stage_slug_exists` (`db/tasks.rs`), so `create_task(space, title, None,
/// Some("archive"))` is admitted and `host_tools`' `create_task` passes `stage_slug`
/// straight through — a model CAN file a card in the Archive. That is deliberately left
/// alone (ADR 0124): a card created there has never been in a column a Session could have
/// been launched from, so there is nothing to cascade, and refusing it would be a NEW wire
/// refusal for an inert case. The whole weight of that decision rests on "zero linked
/// Sessions", and until this test nothing measured it — the sentence was a claim about a
/// table nobody read. If a future change ever made a create path write a link row (or
/// copy links onto a new card), the inert case stops being inert and the accepted gap
/// becomes a real one; this reddens there.
///
/// THE CONTROL IS WHAT MAKES IT NON-VACUOUS. An assertion that a `Vec` is empty passes
/// just as happily when the read is broken, when the table is missing, or when no verb
/// could ever have filled it — so the same test links a DIFFERENT card in a normal column
/// and asserts THAT read is non-empty. The empty answer is therefore a fact about the
/// born-archived card, not a property of the instrument.
#[test]
fn a_card_born_in_the_archive_has_no_linked_sessions_to_cascade() {
    let (_dir, db, space) = seeded("archive-born-inert");
    db.get_board(&space).expect("seed the fixture in");

    // The born-archived card, through the model-reachable verb. This is the call the
    // refusal sentence might be read to forbid; it is admitted, and ADR 0124 accepts it.
    let born = db
        .create_task(&space, "filed at birth", None, Some(ARCHIVE_SLUG))
        .expect("create_task with an explicit `archive` slug is admitted by design");
    assert!(
        born.archived,
        "and it IS archived — the card really is in the Archive, so this is not a test \
         about a card that never got there"
    );
    assert!(
        db.task_sessions(&born.id)
            .expect("task_sessions")
            .is_empty(),
        "a card created in the Archive has ZERO linked Sessions — nothing for the \
         cascade to flag and nothing to close, which is the entire reason this path is \
         left open"
    );
    assert_eq!(
        raw_scalar(
            &db,
            &format!(
                "SELECT COUNT(*) FROM task_sessions WHERE task_id = '{}'",
                born.id
            ),
        ),
        0,
        "the same zero read under an INDEPENDENT connection: the question is what the \
         DATABASE holds, not what one `Db` verb chose to report about it"
    );

    // THE CONTROL. A card that travelled INTO the Archive the ordinary way can carry a
    // link, and the read sees it — so the zero above is the born card's and not the
    // instrument's.
    let travelled = db
        .create_task(&space, "arrived later", None, Some("doing"))
        .expect("create_task in `doing`");
    db.record_session(&title_session("ses_born_inert_control"))
        .expect("record_session (the link's FK target)");
    db.link_session(&travelled.id, "ses_born_inert_control", None)
        .expect("link_session");
    assert_eq!(
        db.task_sessions(&travelled.id)
            .expect("task_sessions")
            .len(),
        1,
        "the read is LIVE — a card that a Session was linked to reports the link, so the \
         born card's zero is a fact about that card and not a broken fixture"
    );
}
