//! The field-for-field DTO mapping, asserted against the STORED row.
//!
//! These two pins are carried over from `storage/db/tests/seams.rs`, where they
//! tested `impl TaskStore for Db`'s mapping helpers. The trait is deleted (ADR 0102 /
//! issue #183 F3) and the mapping it held moved into the executor arms, so the pins
//! move with it — the Mirror rule wants the test beside the code it guards.
//!
//! They are NOT redundant with `shape.rs`. That file asserts the load-bearing KEYS
//! are present; this one asserts every FIELD CARRIES the right VALUE and that the
//! `None → FieldPatch::Keep` two-state fold behaves. A mapping that put the wrong
//! card's title in `title` would sail through `shape.rs` and redden here.

use serde_json::json;

use crate::agent::host_tools::run;
use crate::storage::Db;

fn seeded(prefix: &str, space: &str) -> (crate::test_support::ScratchDir, std::sync::Arc<Db>) {
    let dir = crate::test_support::ScratchDir::in_env_temp(prefix, "scratch");
    let db = std::sync::Arc::new(Db::open(&dir.join("t.db")).expect("db should open"));
    db.get_board(space).expect("get_board seeds the stages");
    (dir, db)
}

/// Every field of the `create_task` answer, against the stored row.
///
/// Ten fields, each asserted against the row read back through the INHERENT verb — so
/// a mapping that renamed, dropped or re-derived a field reddens on the field's own
/// name. `spec_path`, `sort_order` and `updated_at` had never been asserted through
/// the write answer at all before this; they stay asserted.
///
/// One honest limit, stated rather than glossed: on a FRESH card both clock columns
/// come from the same `now_ms()`, so this proves both fields are CARRIED and cannot
/// prove WHICH clock each carries. The `edit_task` test below is the arm that
/// distinguishes them, and it is the one a swapped clock mapping reddens.
#[tokio::test]
async fn create_task_answers_every_field_of_the_stored_row() {
    let (_dir, db) = seeded("ht-map-create-", "/host-tools/map-create");

    let created = run(
        &db,
        None,
        false,
        "create_task",
        json!({
            "space_path": "/host-tools/map-create",
            "title": "a card",
            "body": "a body",
        }),
    )
    .await
    .expect("create_task");
    let answer = created.details.as_ref().expect("the new row rides details")["task"].clone();
    let stored = Db::get_task(&db, answer["id"].as_str().expect("an id"))
        .expect("get_task")
        .expect("the card the tool just made");

    assert_eq!(answer["id"], stored.id, "`id` crosses");
    assert_eq!(
        answer["spacePath"], stored.space_path,
        "`space_path` crosses, and on the camelCase wire key"
    );
    assert_eq!(
        answer["number"], stored.number as u32,
        "`number` narrows i64 → u32 (the desktop's is `MAX(number) + 1`, positive and \
         small by construction — ADR 0090)"
    );
    assert_eq!(answer["title"], stored.title, "`title` crosses");
    assert_eq!(
        answer["body"],
        json!(stored.body),
        "`body` crosses, `null` and all"
    );
    assert_eq!(
        answer["specPath"],
        json!(stored.spec_path),
        "`spec_path` crosses — and a fresh card carries `null`, so this is the arm \
         that proves the field is MAPPED and not defaulted"
    );
    assert_eq!(
        answer["stageSlug"], stored.stage_slug,
        "`stage_slug` crosses"
    );
    assert_eq!(
        answer["sortOrder"], stored.sort_order,
        "`sort_order` crosses"
    );
    // Both clock arms prove the field is CARRIED; neither can prove WHICH clock it
    // carries, because `create_task` stamps both columns from one `now_ms()`.
    assert_eq!(
        answer["createdAt"], stored.created_at,
        "`created_at` crosses"
    );
    assert_eq!(
        answer["updatedAt"], stored.updated_at,
        "`updated_at` crosses"
    );
}

/// The same mapping on the `edit_task` answer, plus the two-state fold.
///
/// Two facts: an absent wire field maps to `FieldPatch::Keep` (so a model's edit
/// leaves an untouched field exactly as stored — `Clear` is unreachable from the wire
/// this spec advertises), and the answer is the re-read row, mapped the same way
/// `create_task` maps its own.
#[tokio::test]
async fn edit_task_answers_the_same_fields_and_keeps_what_the_call_did_not_name() {
    let (_dir, db) = seeded("ht-map-edit-", "/host-tools/map-edit");
    let created = run(
        &db,
        None,
        false,
        "create_task",
        json!({ "space_path": "/host-tools/map-edit", "title": "a card", "body": "a body" }),
    )
    .await
    .expect("create_task");
    let made = created.details.as_ref().expect("details")["task"].clone();
    let task_id = made["id"].as_str().expect("an id").to_string();

    // THE SLEEP IS THE NON-VACUITY OF THE CLOCK ARM BELOW, so it is load-bearing and
    // not decoration. `create_task` writes ONE `now_ms()` into BOTH clock columns, so
    // on a fresh card `created_at == updated_at` and a mapping that swapped the two
    // slots would survive every assertion above. `edit_task` stamps `updated_at`
    // unconditionally, so after this pause the stored `updated_at` is strictly LATER
    // than the stored `created_at`, and only a correctly-mapped `updated_at` can equal
    // it. Measured on the original: with the sleep the swapped mapping reddens this
    // test; without it, not.
    std::thread::sleep(std::time::Duration::from_millis(5));

    // `spec_path` is the ONLY field this edit names, so every other field in the
    // answer must be exactly what the create answer carried.
    let edited = run(
        &db,
        None,
        false,
        "edit_task",
        json!({ "task_id": task_id, "spec_path": "docs/spec.md" }),
    )
    .await
    .expect("edit_task patches one field");
    let answer = edited.details.as_ref().expect("details")["task"].clone();
    let stored = Db::get_task(&db, &task_id)
        .expect("get_task")
        .expect("the card the tool just patched");

    assert_eq!(
        answer["specPath"], "docs/spec.md",
        "a named `spec_path` reaches `FieldPatch::Set` and lands"
    );
    assert_eq!(
        answer["specPath"],
        json!(stored.spec_path),
        "and the answer is the STORED value, not the argument echoed back"
    );
    assert_eq!(
        (answer["id"].as_str(), answer["title"].as_str()),
        (made["id"].as_str(), made["title"].as_str()),
        "the fields this edit never named come back untouched"
    );
    assert_eq!(
        answer["body"], "a body",
        "an ABSENT `body` maps to `FieldPatch::Keep`, so `body` still holds its text \
         — an `absent → Clear` mapping would blank it here and this is where that \
         shows"
    );
    assert_eq!(
        (answer["sortOrder"].clone(), answer["spacePath"].clone()),
        (made["sortOrder"].clone(), made["spacePath"].clone()),
        "`sort_order` and `space_path` survive the edit answer too"
    );
    assert_eq!(
        answer["createdAt"], made["createdAt"],
        "`created_at` is not re-stamped by a patch"
    );
    assert_eq!(
        answer["updatedAt"], stored.updated_at,
        "`updated_at` crosses from the re-read row (`edit_task` stamps it \
         unconditionally), so the answer's clock IS the stored clock"
    );
    assert_ne!(
        stored.updated_at, stored.created_at,
        "the fixture state that makes the clock arm above a real pin: the pause \
         landed, so the two stamps DIFFER and a swapped mapping cannot pass"
    );
}

/// `archived` CARRIES on every answer that names a card, and its value is the storage
/// row's derived bool — asserted against the row read back through the inherent verb,
/// the same way every other field here is.
///
/// Why this is not redundant with `shape.rs`: that file proves the KEY exists on the
/// two read verbs, and `shape.rs`'s write-verb list proves the key exists there. Neither
/// can see a WRONG value. The mutation this exists for is a mapping literal that writes
/// `archived: false` (or `stage_slug != "archive"`, a second derivation of a fact that
/// has exactly one owner in SQL) instead of `row.archived` — a board that shows a
/// archived card as live, compiles clean, and ships.
///
/// Both arms are pinned because one arm cannot distinguish a carried value from a
/// default: `false` is what a field nobody mapped would hold, so the `archive` arm is
/// the only one that proves the field is READ, and the `backlog` arm is the only one
/// that proves it is not merely `!is_none()` of something.
///
/// The card reaches the Archive through `MoveAuthor::Person`, which is the door that
/// exists for it: the model's own door refuses a forward move (D7) and the whole point
/// of Task 3 is that a card can also ARRIVE through the auto-chain, which is a third
/// door this file has no business re-testing.
#[tokio::test]
async fn archived_carries_on_every_card_answer_and_is_true_only_in_the_archive() {
    let space = "/host-tools/map-archived";
    let (_dir, db) = seeded("ht-map-archived-", space);

    // ── the `false` arm: a card in `backlog`, on the CREATE answer ────────────
    let created = run(
        &db,
        None,
        false,
        "create_task",
        json!({ "space_path": space, "title": "a live card", "stage_slug": "backlog" }),
    )
    .await
    .expect("create_task");
    let made = created.details.as_ref().expect("details")["task"].clone();
    let task_id = made["id"].as_str().expect("an id").to_string();
    let stored = Db::get_task(&db, &task_id)
        .expect("get_task")
        .expect("the card the tool just made");

    assert_eq!(
        made["archived"],
        json!(stored.archived),
        "`archived` crosses the write answer against the stored row"
    );
    assert_eq!(
        made["archived"], false,
        "a card in `backlog` is NOT archived — the value is the destination column, \
         not a flag on the card"
    );

    // ── the `true` arm: the same card, moved into the Archive ─────────────────
    db.move_task(
        space,
        &task_id,
        "archive",
        crate::storage::MoveAuthor::Person,
    )
    .expect("the human door moves the card into the Archive");
    let stored = Db::get_task(&db, &task_id)
        .expect("get_task")
        .expect("the moved card");
    assert!(
        stored.archived,
        "the storage row itself flipped — the fixture, not the assertion under test"
    );

    // The `get_task` host tool's answer.
    let detail = run(
        &db,
        None,
        false,
        "get_task",
        json!({ "task_id": task_id.clone() }),
    )
    .await
    .expect("get_task");
    let detail = detail.details.as_ref().expect("details")["task"].clone();
    assert_eq!(
        detail["archived"],
        json!(stored.archived),
        "`get_task`'s `TaskDetail` carries the stored row's `archived`"
    );
    assert_eq!(
        detail["archived"], true,
        "and the `true` arm reaches the model-facing read — this is the arm that \
         proves the field is CARRIED and not defaulted to `false` at the mapping \
         literal"
    );

    // The `list_board` host tool's answer — the OTHER mapping literal, which is a
    // separate struct (`BoardRow`, not `TaskDetail`) and a separate written-out
    // literal, so it needs its own arm.
    let board = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": space }),
    )
    .await
    .expect("list_board");
    let rows = board.details.as_ref().expect("details")["board"]
        .as_array()
        .expect("the board is a list")
        .clone();
    let row = rows
        .iter()
        .find(|r| r["id"].as_str() == Some(task_id.as_str()))
        .expect("the moved card is on the board");
    assert_eq!(
        row["archived"], true,
        "`list_board`'s `BoardRow` carries it too — a model reading the board can \
         tell an archived card from a live one without asking for the card"
    );

    // The `edit_task` answer, on the archived card. A patch that names no stage must
    // not silently un-archive the card either.
    let edited = run(
        &db,
        None,
        false,
        "edit_task",
        json!({ "task_id": task_id.clone(), "title": "retitled" }),
    )
    .await
    .expect("edit_task");
    let edited = edited.details.as_ref().expect("details")["task"].clone();
    assert_eq!(
        edited["archived"], true,
        "the second write verb carries it as well, and a title patch leaves the \
         card in the Archive"
    );
}

/// `startsNothing` is `true` on exactly ONE destination — the Archive — and `false`
/// on an ordinary advancing destination.
///
/// This is the fact that keeps the auto-chain from launching a Session in a column
/// whose whole meaning is "this is finished": `store/workflowChain.ts`'s `finishLink`
/// calls `settle.launch(next)`, so without this field a plain `done → archive` edge
/// makes the Archive generate Sessions.
///
/// The two arms are BOTH pinned, and the `false` arm is not filler: an
/// `advance && destination.is_some()` reading on the TypeScript side would be true for
/// the Archive too, so the only thing separating "advance to research" from "advance to
/// archive" is this value. A mapping that set `starts_nothing: !advance` (the tempting
/// one-liner, because every refusal also starts nothing) would leave the `false` arm
/// green and the `true` arm red, and a mapping that set it from `advance` alone would
/// leave both arms green while the Archive kept launching — which is why the `true` arm
/// goes through the real decider and not a hand-built struct.
#[tokio::test]
async fn starts_nothing_is_true_only_for_an_archive_destination() {
    let space = "/host-tools/map-starts-nothing";
    let (_dir, db) = seeded("ht-map-starts-nothing-", space);
    // Created IN the launched column, so the link's frozen `stage_slug` names it.
    let task = db
        .create_task(space, "a card", None, Some("backlog"))
        .expect("create_task");

    // The graph the assertion needs: an `auto` launching column with ONE edge, and
    // the edge points at the Archive. The default board has no such edge — nothing
    // points at the Archive — so it is configured here rather than assumed.
    db.set_stage_auto(space, "backlog", true)
        .expect("the launched column is auto");
    db.set_stage_next(space, "backlog", &["archive".to_string()], &[None])
        .expect("the one edge points at the Archive");

    let session_id = "sess-map-starts-nothing";
    db.record_session(&crate::agent::SessionInfo {
        session_id: session_id.into(),
        cwd: std::path::PathBuf::from("/tmp/proj"),
        capabilities: json!({ "piSessionId": session_id, "loadSession": true }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    })
    .expect("record_session (the link's FK target)");
    db.link_session(&task.id, session_id, Some("backlog"))
        .expect("link_session (the claim needs a card)");
    db.set_session_ready(session_id, Some(true), None)
        .expect("claim");

    let advised = run(&db, Some(session_id), false, "mark_session_done", json!({}))
        .await
        .expect("mark_session_done");
    let advice = advised.details.as_ref().expect("details")["advanceAdvice"].clone();

    assert_eq!(
        advice["advance"], true,
        "the fixture reaches arm 7 at all — an `auto` column with an edge out of it"
    );
    assert_eq!(
        advice["destination"]["slug"], "archive",
        "and the destination IS the Archive, which is the only slug this field is \
         `true` for"
    );
    assert_eq!(
        advice["startsNothing"], true,
        "arriving in the Archive starts NOTHING — the chain must archive the card \
         and stop, not launch a Session on it"
    );

    // ── the refusal arm: `false` on a refusal too, not just on an ordinary advance ──
    //
    // The card is STILL in `backlog` — Rust advises and never moves, so nothing has
    // happened to it. Turning the launched column off re-asks the same question and
    // gets arm 4, and the answer must still say `false`: the field is about a
    // DESTINATION this refusal does not have, so a mapping that derived it from
    // something else (the launched column's slug, say) could light up here and hand
    // the frontend a refusal it must not treat as an instruction.
    db.set_stage_auto(space, "backlog", false)
        .expect("the launched column stops being auto");
    let refused = run(&db, Some(session_id), false, "mark_session_done", json!({}))
        .await
        .expect("mark_session_done");
    let refused = refused.details.as_ref().expect("details")["advanceAdvice"].clone();
    assert_eq!(
        refused["reason"], "not_automatic",
        "the fixture reaches a refusal (the card never moved — Rust advises, it does \
         not move)"
    );
    assert_eq!(
        refused["startsNothing"], false,
        "a refusal starts nothing in the field's sense: there is no destination to \
         arrive at, so the frontend's chain must not read this as an instruction at all"
    );
}
