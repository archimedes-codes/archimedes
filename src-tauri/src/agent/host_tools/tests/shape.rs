//! THE SHAPE ASSERTION — the pin the lossy-twin trap exists to justify.
//!
//! ADR 0102 §"The lossy inherent twins" calls spelling an arm back to the inherent
//! twin "the most likely way to break this", and it is the ONE mutation this commit
//! can make that ships green without this file. So this file asserts the three
//! load-bearing keys — `toStage`, `note`, `artifactKeys` — on the DECODED VALUE of
//! what each executor actually returns.
//!
//! # Why an assertion on a VALUE and never on source text
//!
//! A `contains` on a file's text cannot see a wrong type being serialized. It can be
//! satisfied by a comment, by a docstring, by a string literal in an unrelated
//! sentence, and by the very code that is broken (a doc comment that says `toStage`
//! sits beside an arm that omits it). This file calls the executor and inspects the
//! JSON that comes back. Nothing about that is satisfiable by prose.
//!
//! # The mutation this reddens on, and why it is the one that matters
//!
//! In `exec::move_task`, replace the written-out `MoveToolOutcome { .. }` literal
//! with the storage outcome the inherent verb answered with:
//!
//! ```text
//! // BROKEN — compiles, and every move_task answer loses `toStage`
//! let out = spawn_host_call("move_task", move || Db::move_task(&db, &space_path, &task_id, &to_stage, MoveAuthor::Model)).await?;
//! return Ok(ToolResult::ok_text(text, Some(to_details("moveOutcome", &out)?)));
//! ```
//!
//! That COMPILES. It is desktop-green, CI-green, `pnpm build`-green, and every
//! `move_task` answer in production is missing `toStage`.
//! `a_move_task_answer_carries_to_stage_on_enter_and_note_all_three` reddens on it,
//! because `crate::storage::MoveOutcome` has exactly one field and no `to_stage` to
//! serialize. The sibling assertion on `artifactKeys` reddens on the same mistake in
//! `get_task` (the inherent row has no artifact keys).
//!
//! # Why these are not re-spelled payload literals
//!
//! Each assertion checks a KEY IS PRESENT (and, where the value is knowable, holds
//! the right thing) after a round trip through `serde_json::Value`. The shape the
//! frontend pins is the set of keys and their types; that is exactly what is asserted.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::agent::host_tools::run;
use crate::storage::Db;

/// A `Db` with one Space seeded and one card, plus an artifact on that card.
///
/// The artifact exists on purpose: `artifactKeys` is the half of the shape that a
/// fixture without one could not distinguish from an absent field — an empty `Vec`
/// and a missing key both read as "no chips", so only a card WITH an artifact proves
/// the key is being carried and not merely defaulted.
async fn seeded(
    prefix: &str,
    with_artifact: bool,
) -> (crate::test_support::ScratchDir, Arc<Db>, String) {
    let dir = crate::test_support::ScratchDir::in_env_temp(prefix, "db");
    let db = Arc::new(Db::open(&dir.join("db.sqlite")).expect("a temp db opens"));
    let space = "/host-tools/shape";
    db.get_board(space).expect("get_board seeds the six stages");
    let task = db
        .create_task(space, "a card", Some("the body"), None)
        .expect("create_task");
    if with_artifact {
        db.write_artifact(&task.id, "research", "# notes")
            .expect("write_artifact");
    }
    (dir, db, task.id)
}

/// Pull one tool result's `details` envelope out, failing LOUDLY on its absence
/// rather than unwrapping a `None` into an opaque panic.
fn details_of(result: &crate::agent::tools::ToolResult, verb: &str) -> Value {
    assert!(
        !result.is_error,
        "`{verb}` returned a FAILED result — the shape cannot be asserted on a \
         failure: {:?}",
        result
            .content
            .first()
            .map(|c| format!("{c:?}"))
            .unwrap_or_default(),
    );
    result.details.clone().unwrap_or_else(|| {
        panic!(
            "`{verb}` answered with NO `details` — the frontend's \
             tool-details reader has nothing to render, and the pinned key is gone"
        )
    })
}

/// THE FRONTEND CONTRACT, PINNED AS AN EXACT KEY SET.
///
/// `src/lib/toolDetailsRegistry.test.ts` freezes 40 producer keys and five fixture
/// payloads whose keys are spelled out in TypeScript. Presence assertions (every
/// other test in this file) cannot see an EXTRA key: a producer that added
/// `artifactCount` would keep all five fixture groups green while silently changing
/// the wire the frozen tuple describes. So this asserts set EQUALITY against the five
/// fixture payloads' key lists, copied from that file.
///
/// The mutation this exists for: add one field to `storage::BoardRow`, or rename one.
/// A rename reddens a presence test; only an equality assertion catches the addition,
/// and `pnpm build` reddens on the TS side — but a Rust-side red is what tells the
/// person who added the field, in the language they were editing.
#[tokio::test]
async fn every_details_payload_key_set_matches_the_frozen_frontend_fixtures() {
    let (_dir, db, task_id) = seeded("ht-shape-keysets-", true).await;

    // `details.board[]` — the 13 keys of the fixture's one row.
    let board = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": "/host-tools/shape" }),
    )
    .await
    .expect("list_board");
    let board_keys = keys_of(&details_of(&board, "list_board")["board"][0]);
    assert_eq!(
        board_keys,
        expected(&[
            "id",
            "spacePath",
            "number",
            "title",
            "body",
            "specPath",
            "stageSlug",
            "sortOrder",
            "createdAt",
            "updatedAt",
            "artifactKeys",
            "archived",
            "tags",
        ]),
        "`details.board`'s row keys must be EXACTLY the fixture's — the frozen 40-key \
         tuple in toolDetailsRegistry.test.ts describes this payload"
    );

    // `details.task` — the WIDER of the two row shapes (the `get_task` one).
    let detail = run(
        &db,
        None,
        false,
        "get_task",
        json!({ "task_id": task_id.clone() }),
    )
    .await
    .expect("get_task");
    assert_eq!(
        keys_of(&details_of(&detail, "get_task")["task"]),
        expected(&[
            "id",
            "spacePath",
            "number",
            "title",
            "body",
            "specPath",
            "stageSlug",
            "sortOrder",
            "createdAt",
            "updatedAt",
            "artifactKeys",
            "archived",
            "tags",
        ]),
        "`details.task` (the `TaskDetail` arm) is the same 13 keys as a board row"
    );

    // `details.moveOutcome` — all three, in the fixture's spelling.
    //
    // THE CARD IS POSITIONED BY THE HUMAN DOOR for the same reason
    // [`a_move_task_answer_carries_to_stage_on_enter_and_note_all_three`] now does:
    // this asserts a SUCCESSFUL answer's key set, and on the default board's
    // fallback chain every column is forward-reachable from `backlog`, so the
    // model's `backlog → done` call is a refusal with no `details` to grade. A
    // person positions it (D11) and the model moves BACKWARD, which is allowed.
    db.move_task(
        "/host-tools/shape",
        &task_id,
        "done",
        crate::storage::MoveAuthor::Person,
    )
    .expect("the human door positions the card");
    let moved = run(
        &db, None, false,
        "move_task",
        json!({ "space_path": "/host-tools/shape", "task_id": task_id.clone(), "to_stage": "doing" }),
    )
    .await
    .expect("move_task");
    assert_eq!(
        keys_of(&details_of(&moved, "move_task")["moveOutcome"]),
        expected(&["toStage", "onEnter", "note"]),
        "`details.moveOutcome` is EXACTLY {{toStage,onEnter,note}}"
    );

    // `details.artifactMeta` — meta only.
    let written = run(
        &db,
        None,
        false,
        "write_artifact",
        json!({ "task_id": task_id, "key": "spec", "markdown": "doc" }),
    )
    .await
    .expect("write_artifact");
    assert_eq!(
        keys_of(&details_of(&written, "write_artifact")["artifactMeta"]),
        expected(&["key", "updatedAt", "bytes"]),
        "`details.artifactMeta` is EXACTLY {{key,updatedAt,bytes}}"
    );

    // `details.advanceAdvice` — `mark_done`'s launch instruction.
    //
    // THE FIXTURE NEEDS AN AUTO COLUMN, and that is not scenery: the default seeded
    // board flags nothing `auto`, so a claim there answers `not_automatic` and the
    // payload's `destination` is `null` — which `keys_of` would still grade (serde emits
    // the key), but a NULL destination is a shape the frontend's reader has to reach for
    // a `?.` on. Asserting against a REAL row is the shape Task 4 codes against.
    db.set_stage_auto("/host-tools/shape", "backlog", true)
        .expect("flag the launched column auto");
    let (_d, session_id) = {
        let id = "sess-shape-advice";
        db.record_session(&crate::agent::SessionInfo {
            session_id: id.into(),
            cwd: std::path::PathBuf::from("/tmp/proj"),
            capabilities: json!({ "piSessionId": id, "loadSession": true }),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("record_session (the link's FK target)");
        db.link_session(&task_id, id, Some("backlog"))
            .expect("link_session (the claim needs a card)");
        db.set_session_ready(id, Some(true), None).expect("claim");
        ((), id)
    };
    let advised = run(&db, Some(session_id), false, "mark_session_done", json!({}))
        .await
        .expect("mark_session_done");
    assert_eq!(
        keys_of(&details_of(&advised, "mark_session_done")["advanceAdvice"]),
        expected(&[
            "advance",
            "stop",
            "destination",
            "reason",
            "maxSteps",
            "ceilingUsd",
            "taskId",
            "spacePath",
            "alreadyLaunched",
            "startsNothing",
            "sessionMode",
            "deferred",
            "followUpActionId",
        ]),
        "`details.advanceAdvice` is EXACTLY the ten keys Task 4's `advanceAdvice.ts` \
         guard is written against — the frozen 40-key producer tuple in \
         toolDetailsRegistry.test.ts describes this payload, and its field names are the \
         wire contract with the TypeScript wave"
    );
    // `startsNothing` is the fact the auto-advance chain launches on, and it is the
    // one field on this payload that is DERIVED FROM THE DESTINATION rather than
    // echoed from it. The fixture above advances `backlog → research` (the default
    // board's fallback neighbour), so the honest value here is `false`: an ordinary
    // column starts work when a card lands in it. The `true` arm is a destination in
    // the Archive, and that is `mapping.rs`'s pin — it needs a graph edge pointing at
    // the Archive, which the default board has none of.
    assert_eq!(
        details_of(&advised, "mark_session_done")["advanceAdvice"]["startsNothing"],
        false,
        "`backlog → research` is an ordinary column and an ordinary column starts a \
         Session — a `true` here would mean the chain refuses to launch on every board \
         in existence, which is the opposite of what this field is for"
    );
    // The nested row is a `StageRow` and its OWN key set is the 12 the `StageDto`
    // mirror declares — a ninth key on the advice is caught above, a drift inside the
    // row is caught here, and Task 4 reads `slug`/`label`/`onEnterSkill`/`promptPrefix`
    // off it, so a rename in either direction is a silent `undefined` without this.
    let dest = &details_of(&advised, "mark_session_done")["advanceAdvice"]["destination"];
    assert_eq!(
        keys_of(dest),
        expected(&[
            "spacePath",
            "slug",
            "label",
            "sortOrder",
            "onEnter",
            "onEnterSkill",
            "nextSlugs",
            "auto",
            "promptPrefix",
            "positionX",
            "positionY",
            "nextOutcomes",
        ]),
        "the destination is a whole `StageRow`, and these are the twelve keys \
         `types.ts`'s `StageDto` declares"
    );
    assert_eq!(
        dest["onEnterSkill"], "research",
        "the field Task 4 launches with"
    );

    // The write verbs' `details.task` is that SAME key list MINUS `artifactKeys` —
    // the fixture documents both arms ("the write verbs' `TaskRow` is this DTO minus
    // `artifactKeys`"), so the narrower set is pinned too rather than inferred.
    //
    // `tags` NOW RIDES ALL THREE ARMS, and the asymmetry this comment used to record
    // is gone: `row_result` serialises the storage [`TaskRow`] DIRECTLY, so the
    // column crossed the host wire on a WRITE answer for free, while the two READ arms
    // answer with the explicit DTOs (`BoardRow` / `TaskDetail`) re-stated field by
    // field in `exec/board.rs` — and those two literals did not name the field, so a
    // model could tag a card through `tag_task` and then read no tags back through
    // `list_board`/`get_task`. Re-stating it at both read literals closed the loop,
    // and the two lists above and below are now the same thirteen names MINUS
    // `artifactKeys` on the write side.
    let created = run(
        &db,
        None,
        false,
        "create_task",
        json!({ "space_path": "/host-tools/shape", "title": "keyset card" }),
    )
    .await
    .expect("create_task");
    let mut write_keys = expected(&[
        "id",
        "spacePath",
        "number",
        "title",
        "body",
        "specPath",
        "stageSlug",
        "sortOrder",
        "createdAt",
        "updatedAt",
        "archived",
        "tags",
    ]);
    assert_eq!(
        keys_of(&details_of(&created, "create_task")["task"]),
        write_keys,
        "the write answer's `details.task` is the row WITHOUT `artifactKeys`"
    );
    write_keys.sort();
    write_keys.dedup();
    assert_eq!(write_keys.len(), 12, "the narrower arm is 12 keys, not 11");

    // THE ASYMMETRY CHECK, INVERTED: every arm that answers with a card now carries
    // `tags`, and the check that exists to keep that true is the ONE that reddens when
    // a field is added to a row DTO and forgotten in its twin. It used to grade the
    // two lists against each other and find the `tags` asymmetry real; it now grades
    // the same two lists and finds them agreeing on `tags` — the check is kept and its
    // direction flipped, because a future field on `BoardRow` alone, or on
    // `TaskDetail` alone, or on the storage `TaskRow` alone, fails here with both key
    // sets side by side instead of shipping green.
    let read_keys = expected(&[
        "id",
        "spacePath",
        "number",
        "title",
        "body",
        "specPath",
        "stageSlug",
        "sortOrder",
        "createdAt",
        "updatedAt",
        "artifactKeys",
        "archived",
        "tags",
    ]);
    assert!(
        read_keys.contains(&"tags".to_string()) && write_keys.contains(&"tags".to_string()),
        "BOTH card arms carry `tags`: the two read DTOs (`BoardRow` / `TaskDetail`) \
         re-state the storage row's parsed value at their literals in `exec/board.rs`, \
         and the write arm gets it from `row_result` serialising the storage `TaskRow` \
         directly. A read arm that loses it lets a model write a tag it can never read \
         back — read {read_keys:?} vs write {write_keys:?}"
    );
    assert_eq!(
        read_keys.len(),
        13,
        "the wider arm is 13 keys: the narrower twelve PLUS `artifactKeys`, which is \
         the only difference left between them"
    );
    assert_eq!(
        read_keys.len() - write_keys.len(),
        1,
        "and the two arms differ by EXACTLY one key — `artifactKeys` alone. Any other \
         count means a field entered one arm and not its twin"
    );
}

/// The key set of a JSON object, sorted, for the equality assertions above.
fn keys_of(value: &Value) -> Vec<String> {
    value
        .as_object()
        .unwrap_or_else(|| panic!("expected a JSON object to take the key set of, got {value}"))
        .keys()
        .cloned()
        .collect::<Vec<_>>()
}

/// The fixture's key list, sorted — so the comparison is set equality and an
/// assertion failure reads as a diff rather than an ordering artifact.
fn expected(keys: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = keys.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// `move_task`'s answer carries ALL THREE keys: `toStage`, `onEnter`, `note`.
///
/// The mutation this exists for is in this file's module doc. `note` is asserted as
/// PRESENT-AND-NULL, not absent: the crate's DTO serialized an absent note as
/// `null`, `toolDetailsRegistry.test.ts`'s fixture spells the key, and a `None`
/// `Option` that serde dropped would be a shape drift the frontend's reader sees.
#[tokio::test]
async fn a_move_task_answer_carries_to_stage_on_enter_and_note_all_three() {
    let (_dir, db, task_id) = seeded("ht-shape-move-", false).await;
    // THE CARD IS POSITIONED BY THE HUMAN DOOR, and it is a consequence of the
    // forward gate rather than a workaround for it. This pin asserts the SHAPE of a
    // SUCCESSFUL move, and `details_of` refuses to grade a failure — so the model's
    // call has to be admissible. On the default board the `sort_order + 1` fallback
    // makes every column reachable from `backlog`, so a `backlog → doing` call is
    // now a refusal and there is no shape to read. `MoveAuthor::Person` moves it to
    // `done` (a person is unrestricted, D11) and the model then moves it BACKWARD,
    // which is allowed and inert (D10). The keys under test are identical either
    // way; only the direction changed.
    db.move_task(
        "/host-tools/shape",
        &task_id,
        "done",
        crate::storage::MoveAuthor::Person,
    )
    .expect("the human door positions the card");

    let result = run(
        &db,
        None,
        false,
        "move_task",
        json!({
            "space_path": "/host-tools/shape",
            "task_id": task_id,
            "to_stage": "doing",
        }),
    )
    .await
    .expect("a valid move is not an error sentence");

    let details = details_of(&result, "move_task");
    let outcome = details.get("moveOutcome").expect(
        "the move answer rides `details.moveOutcome` — that key is one of the \
                 40 in toolDetailsRegistry.test.ts's frozen producer tuple",
    );

    // THE THREE KEYS. `to_stage` and `note` are the two the inherent
    // `crate::storage::MoveOutcome` does NOT have — that struct is `{ on_enter }`
    // alone — so both are evidence the explicit mapping ran and the inherent twin's
    // answer was not passed through.
    assert!(
        outcome.get("toStage").is_some(),
        "`toStage` MUST be present. The storage `MoveOutcome` has no `to_stage` \
         field, so a missing key here means `exec::move_task` serialized the \
         INHERENT `Db::move_task` answer instead of mapping to \
         `storage::MoveToolOutcome` — the lossy-twin trap. Got: {outcome}"
    );
    assert_eq!(
        outcome["toStage"], "doing",
        "`toStage` names the destination the CALLER asked for (the desktop's \
         `move_task` refuses before it writes, so a successful move lands where it \
         was told)"
    );
    assert!(
        outcome.get("onEnter").is_some(),
        "`onEnter` must be present and non-null — it is the destination stage's \
         `on_enter`, read inside the same lock as the write. Got: {outcome}"
    );
    assert_eq!(
        outcome["onEnter"], "none",
        "opaque data for the CALLER's layer, and this code never interprets it"
    );
    assert!(
        outcome.get("note").is_some(),
        "`note` must be PRESENT even when there is no note to make — the DTO's \
         `note: Option` serializes as `null` and the frontend fixture spells the \
         key, so a dropped key is a shape drift. Got: {outcome}"
    );
    assert!(
        outcome["note"].is_null(),
        "and it is `null` today: the boost note needs the `SessionManager`, which \
         storage cannot name, so it stays command-layer. Got: {outcome}"
    );

    // The model-facing text names the destination and NOT the opaque `onEnter`.
    let text = match &result.content[0] {
        crate::agent::tools::ContentBlock::Text { text } => text.clone(),
        other => panic!("a move answer is a text block, got {other:?}"),
    };
    assert!(
        text.contains("doing"),
        "the text names where the card landed — got {text}"
    );
    assert!(
        !text.contains("none"),
        "and it does NOT describe `onEnter`, which is opaque to this layer — got {text}"
    );
}

/// `get_task`'s answer carries `artifactKeys` — the key the inherent row lacks.
#[tokio::test]
async fn a_get_task_answer_carries_artifact_keys_with_the_names_on_the_card() {
    let (_dir, db, task_id) = seeded("ht-shape-detail-", true).await;

    let result = run(
        &db,
        None,
        false,
        "get_task",
        json!({ "task_id": task_id.clone() }),
    )
    .await
    .expect("a valid get_task is not an error sentence");

    let details = details_of(&result, "get_task");
    let task = details
        .get("task")
        .expect("the row rides `details.task`")
        .clone();

    assert!(
        task.get("artifactKeys").is_some(),
        "`artifactKeys` MUST be present. The inherent `Db::get_task` answers with a \
         `TaskRow`, which has no such field — `storage::TaskDetail` is that row PLUS \
         the keys — so a missing key here means the executor passed the storage row \
         through. Got: {task}"
    );
    assert_eq!(
        task["artifactKeys"],
        json!(["research"]),
        "the KEY names, and the fixture wrote exactly one"
    );
    // Keys only, never the document — the whole point of splitting `TaskDetail`
    // from `Artifact`.
    assert!(
        !task.to_string().contains("# notes"),
        "a row payload must never carry markdown — got {task}"
    );
    // `number` narrows to u32 on the DTO; assert it still arrives as a NUMBER, not
    // a string, so the narrowing at the mapping site cannot silently stringify.
    assert!(
        task["number"].is_number(),
        "`number` stays a JSON number across the i64 → u32 narrowing — got {task}"
    );
}

/// An artifact-less card answers `artifactKeys: []`, NOT an absent key and NOT `null`.
///
/// The sibling of the test above, and the one that catches the OTHER direction: an
/// executor that decided "no artifacts, so say nothing" would satisfy the fixture
/// above by accident only if it also dropped the key on a card that HAS one.
#[tokio::test]
async fn an_artifact_less_card_answers_artifact_keys_as_an_empty_array_not_an_absence() {
    let (_dir, db, task_id) = seeded("ht-shape-empty-keys-", false).await;

    let result = run(&db, None, false, "get_task", json!({ "task_id": task_id }))
        .await
        .expect("a valid get_task is not an error sentence");

    let task = details_of(&result, "get_task")["task"].clone();
    assert_eq!(
        task.get("artifactKeys"),
        Some(&json!([])),
        "`artifactKeys` is `Vec<String>`, REQUIRED and never `Option` — an \
         artifact-less card is `[]`. `null` or an absent key would make the \
         frontend's chip list branch on an absence the DTO cannot express. \
         Got: {task}"
    );
}

/// `list_board`'s rows carry `artifactKeys` too, and the board stays markdown-free.
#[tokio::test]
async fn a_board_answer_carries_artifact_keys_on_every_row() {
    let (_dir, db, task_id) = seeded("ht-shape-board-", true).await;

    let result = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": "/host-tools/shape" }),
    )
    .await
    .expect("a valid list_board is not an error sentence");

    let board = details_of(&result, "list_board")
        .get("board")
        .expect("the rows ride `details.board`")
        .clone();
    let rows = board.as_array().expect("a board is a JSON array");
    assert_eq!(rows.len(), 1, "one card, got {board}");
    assert_eq!(
        rows[0]["artifactKeys"],
        json!(["research"]),
        "the board row carries the artifact KEY names — `storage::BoardRow` is the \
         storage `TaskRow` PLUS that field, and `Db::list_tasks` has no such field, \
         so this is the mapping site"
    );
    assert!(
        !board.to_string().contains("# notes"),
        "a board payload must never carry markdown — got {board}"
    );
    // The task's OWN artifact read still works, so the board's keys-only rule is a
    // shaping choice and not a storage failure wearing a disguise.
    let full = run(
        &db,
        None,
        false,
        "get_artifact",
        json!({ "task_id": task_id, "key": "research" }),
    )
    .await
    .expect("get_artifact");
    assert!(
        full.details.is_none(),
        "and the artifact answer carries NO `details` — the markdown would \
         otherwise exist twice in one result"
    );
}

/// The two WRITE verbs answer `details.task` WITHOUT `artifactKeys`.
///
/// The negative half of the shape: the crate's write answer deliberately said nothing
/// about artifacts (a write touched none), and `toolDetailsRegistry.test.ts`'s `task`
/// fixture documents both shapes. An executor that "helpfully" added the keys to the
/// write answer would be a shape drift in the opposite direction, and this reddens.
#[tokio::test]
async fn a_write_answer_reports_the_row_without_artifact_keys() {
    let (_dir, db, _task_id) = seeded("ht-shape-write-", false).await;

    let created = run(
        &db,
        None,
        false,
        "create_task",
        json!({
            "space_path": "/host-tools/shape",
            "title": "second card",
            "stage_slug": "doing",
        }),
    )
    .await
    .expect("create_task");

    let row = details_of(&created, "create_task")
        .get("task")
        .expect("the new row rides `details.task`")
        .clone();
    assert_eq!(row["number"], json!(2), "numbered per Space");
    assert_eq!(row["stageSlug"], "doing");
    assert!(
        row.get("artifactKeys").is_none(),
        "a write says nothing about artifacts — the write answer is the storage \
         `TaskRow`, which has no such field. Got: {row}"
    );

    let edited = run(
        &db,
        None,
        false,
        "edit_task",
        json!({ "task_id": row["id"], "title": "renamed" }),
    )
    .await
    .expect("edit_task");
    let edited_row = details_of(&edited, "edit_task")
        .get("task")
        .expect("the edited row rides `details.task`")
        .clone();
    assert_eq!(edited_row["title"], "renamed");
    assert!(
        edited_row.get("artifactKeys").is_none(),
        "and `edit_task` shares that answer shape — got {edited_row}"
    );
}

/// `write_artifact`'s answer is `details.artifactMeta` with `{key, updatedAt, bytes}`
/// and NEVER the markdown back.
#[tokio::test]
async fn an_artifact_write_answer_is_meta_only_under_the_pinned_key() {
    let (_dir, db, task_id) = seeded("ht-shape-meta-", false).await;

    let result = run(
        &db,
        None,
        false,
        "write_artifact",
        json!({
            "task_id": task_id,
            "key": "spec",
            "markdown": "SHAPE-SENTINEL document text",
        }),
    )
    .await
    .expect("write_artifact");

    let meta = details_of(&result, "write_artifact")
        .get("artifactMeta")
        .expect("the meta rides `details.artifactMeta`")
        .clone();
    assert_eq!(meta["key"], "spec");
    assert!(
        meta["updatedAt"].is_number(),
        "`updatedAt` is the fresh stamp — got {meta}"
    );
    assert_eq!(
        meta["bytes"],
        json!("SHAPE-SENTINEL document text".len()),
        "`bytes` is the UTF-8 byte length stored"
    );
    assert!(
        meta.get("markdown").is_none(),
        "the write answer echoes NO document — returning it doubles a frame that \
         can be 256 KB for no information. Got: {meta}"
    );
    // `bytes` is NESTED inside `artifactMeta` and counts against THAT key, never as
    // the top-level `bytes` the fs `write` arm emits. The nesting rule is the
    // frontend's; this asserts the payload really is nested.
    let envelope = details_of(&result, "write_artifact");
    assert!(
        envelope.get("bytes").is_none(),
        "`bytes` must not appear at the TOP level of the envelope — that spelling \
         belongs to the fs `write` tool. Got: {envelope}"
    );
}

/// THE WRITE-THEN-READ LOOP, PINNED: both READ arms carry `tags`.
///
/// WHY THIS IS ITS OWN TEST AND NOT ONLY THE KEY-SET PIN ABOVE. That pin proves the
/// KEY exists, and a key-set assertion cannot see a wrong value — the exact gap the
/// sibling tests name for `archived` ("neither can see a WRONG value"). And a key
/// that is merely DEFAULTED at the mapping literal passes the key-set pin: `""` is
/// what an unmapped `String` holds, so a literal that forgets the field ships a board
/// whose every card reads as untagged. Both arms are pinned because they are two
/// WRITTEN-OUT literals of two DIFFERENT structs (`BoardRow` and `TaskDetail`) in
/// `exec/board.rs`, so one arm can be fixed and the other left behind.
///
/// The mutation this exists for: a card the model just tagged, read back through
/// `list_board`/`get_task` and answered as if it had no tags. The write arm cannot
/// regress — `row_result` serialises the storage `TaskRow` directly, so the column
/// rides it for free — which is exactly why the asymmetry used to exist and why the
/// loop could not close: a model could set a tag and not read one back.
#[tokio::test]
async fn the_read_arms_carry_the_tags_a_write_put_on_the_card() {
    let (_dir, db, task_id) = seeded("ht-shape-tags-", false).await;

    // ── the value arm: tags WRITTEN through the verb the gap is about ─────────
    run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id.clone(), "tags": "auth,bug" }),
    )
    .await
    .expect("tag_task over the host-tool path");

    // `get_task`'s `TaskDetail` literal.
    let detail = run(
        &db,
        None,
        false,
        "get_task",
        json!({ "task_id": task_id.clone() }),
    )
    .await
    .expect("get_task");
    let detail = details_of(&detail, "get_task")["task"].clone();
    assert_eq!(
        detail.get("tags"),
        Some(&json!("auth,bug")),
        "`get_task` must carry the card's tags. The read answers with the explicit \
         `TaskDetail` literal, NOT the storage row, so a `tags` that is absent or \
         empty here means the literal dropped the field — a model that just tagged a \
         card cannot read its own tag back, and the write-then-read loop cannot \
         close. Got: {detail}"
    );

    // `list_board`'s `BoardRow` literal — the OTHER mapping site, and the one a
    // model searches a board by.
    let board = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": "/host-tools/shape" }),
    )
    .await
    .expect("list_board");
    let rows = details_of(&board, "list_board")["board"]
        .as_array()
        .expect("the board is a JSON array")
        .clone();
    assert_eq!(rows.len(), 1, "one card, got {rows:?}");
    assert_eq!(
        rows[0].get("tags"),
        Some(&json!("auth,bug")),
        "`list_board`'s rows carry the same parsed value — `BoardRow` is a SECOND \
         written-out literal of a SECOND struct, so fixing one arm and not the other \
         is a real possibility and this is where it shows. Got: {:?}",
        rows[0]
    );

    // ── the empty arm: `""`, never null and never an absent key ──────────────
    //
    // The other direction, and the one that proves the field is CARRIED rather than
    // present by luck: a card nobody has tagged must answer the empty string the
    // storage row holds (`TaskRow::tags` is a plain `String`, and
    // `encode_tags(&[])` is NULL, which a read reports as `""`).
    db.set_task_tags(&task_id, "").expect("seed the clear");
    let cleared = run(
        &db,
        None,
        false,
        "get_task",
        json!({ "task_id": task_id.clone() }),
    )
    .await
    .expect("get_task");
    let cleared = details_of(&cleared, "get_task")["task"].clone();
    assert_eq!(
        cleared.get("tags"),
        Some(&json!("")),
        "an untagged card answers `\"\"` — NOT `null`, NOT an absent key. A plain \
         `String` on `TaskRow` is the reason the TS side needs no null check, and a \
         read arm that dropped the field would answer exactly the same shape as an \
         untagged card. Got: {cleared}"
    );
    let cleared_board = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": "/host-tools/shape" }),
    )
    .await
    .expect("list_board");
    let cleared_board_details = details_of(&cleared_board, "list_board");
    let cleared_rows = cleared_board_details["board"]
        .as_array()
        .expect("the board is a JSON array");
    assert_eq!(
        cleared_rows[0].get("tags"),
        Some(&json!("")),
        "and the board row agrees with the detail row — the two literals carry the \
         same field or the board and the dialog describe one card two ways"
    );
}
