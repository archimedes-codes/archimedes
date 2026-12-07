//! The `tag_task` verb's behaviour half: that the model's raw tag string reaches
//! [`Db::set_task_tags`] WHOLE, that the refusing predicate is the same one the
//! Tauri command's door runs, and that the empty string CLEARS the set.
//!
//! A NEW child and not four cases appended to [`super::verbs`], on the size
//! discipline `docs/research/percent-prefix-and-task-tags.md`'s Task 3 states: the
//! board verb file was already at its measured figure and a new subject gets its own
//! mirror the way `specstream_search` got `tests/search.rs` rather than more rows in
//! `tests/verbs.rs`.
//!
//! THE FIXTURE IS [`super::verbs::seeded`] AND THE SENTENCE READER IS
//! [`super::verbs::text_of`] — both `pub(super)`, both already shared by
//! `tests/search.rs`, so a third copy of either would be a third owner of "what a
//! seeded card is" and of "what the model actually sees".
//!
//! WHAT THESE CASES ARE NOT FOR. Storage owns the grammar, and
//! `storage/db/tests/tags.rs` owns that ownership: nine refusal shapes, the raw-cell
//! assertions, and the "a refusal runs before the lock" ordering are all proven there.
//! What ONLY this file can prove is the thing between the two doors — that the host
//! verb passes the raw string through WITHOUT splitting or trimming it, so that
//! `"auth, bug"` and `"auth,bug"` write the same cell. A per-caller trim is how the
//! verb and the command drift into spelling the same intent two ways, and the trim
//! would be invisible in `storage/`'s tests because there the normalisation is the
//! thing under test.

use serde_json::json;

use crate::agent::host_tools::run;
use crate::storage::Db;

use super::verbs::seeded;
use super::verbs::text_of;

/// Read a card's tags back through the [`Db`] method rather than through the verb's
/// own answer, so an assertion asks what STORAGE holds and not what the executor
/// chose to report — the `raw_tags_cell` argument
/// `storage/db/tests/tags.rs` makes, one door over.
///
/// NOT a raw `SELECT`: `Db::conn` is private to the `storage::db` module tree and
/// this is not that tree, so widening it for a test would be the wrong trade. The
/// stored cell is TEXT a hand-edit can corrupt, but `Db::parse_tags` is lenient on
/// READ by design (a board read must not crash on it), and what this asserts is the
/// tag LIST — the value every reader of the card resolves.
fn tags_of(db: &Db, task_id: &str) -> Vec<String> {
    let card = db.get_task(task_id).expect("get_task").expect("the card");
    Db::parse_tags(Some(card.tags.as_str()))
}

#[tokio::test]
async fn tag_task_sets_a_comma_separated_tag_set() {
    let (_dir, db, task_id) = seeded("ht-tag-set-").await;

    let result = run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "auth,bug" }),
    )
    .await
    .expect("tag_task over the host-tool path");

    // The model-facing sentence, which is `row_result`'s — the same shaping the two
    // write verbs share.
    let text = text_of(&result);
    assert!(
        text.starts_with("tagged #") && text.contains(&task_id),
        "the answer names the verb and the card, got {text:?}"
    );
    assert_eq!(
        result
            .details
            .as_ref()
            .and_then(|d| d.get("task"))
            .map(|t| t["tags"].clone()),
        Some(json!("auth,bug")),
        "`details.task` carries the stored cell's comma-joined form"
    );

    // THE ASSERTION THAT MATTERS: the two tags are TWO tags, in order, and the row
    // came back from real storage rather than echoing the argument.
    assert_eq!(
        tags_of(&db, &task_id),
        vec!["auth".to_string(), "bug".to_string()],
        "the card holds exactly the two tags the verb was given"
    );
}

#[tokio::test]
async fn tag_task_with_an_empty_string_clears_the_set() {
    let (_dir, db, task_id) = seeded("ht-tag-clear-").await;
    db.set_task_tags(&task_id, "auth,bug")
        .expect("seed the pair the verb will clear");
    assert_eq!(
        tags_of(&db, &task_id),
        vec!["auth".to_string(), "bug".to_string()],
        "the premise: the card starts with two tags"
    );

    // An empty `tags` string is a CLEAR, and it is the ONE place this verb can clear:
    // `edit_task` refuses every clear by design
    // (`docs/research/edit-task-cannot-clear-a-field.md`), because a title is not
    // replaceable as a unit and a tag set is.
    let result = run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "" }),
    )
    .await
    .expect("an empty tag string is a clear, not a refusal");
    assert!(
        text_of(&result).starts_with("tagged #"),
        "a clear answers like any other write, got {result:?}"
    );

    assert!(
        tags_of(&db, &task_id).is_empty(),
        "the card holds no tags after a clear"
    );
    assert_eq!(
        db.get_task(&task_id)
            .expect("get_task")
            .expect("the card")
            .tags,
        "",
        "and the row's tags are EMPTY — `encode_tags(&[])` is NULL, which a read \
         reports as `\"\"`, never as the string `\"\"` being a tag list"
    );
}

#[tokio::test]
async fn tag_task_refuses_a_tag_outside_the_grammar_and_writes_nothing() {
    let (_dir, db, task_id) = seeded("ht-tag-refuse-").await;
    db.set_task_tags(&task_id, "auth")
        .expect("seed the tag the refusal must leave alone");

    // `Auth` — uppercase, so the `#` Mention tokenizer's shape it has to survive
    // would not resolve it. The predicate REFUSES and never cleans.
    let err = run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "Auth" }),
    )
    .await
    .expect_err("an uppercase tag must be refused");
    assert!(
        err.contains("tag \"Auth\" is not a tag"),
        "the refusal is storage's own sentence crossing as the model-facing error, got \
         {err:?}"
    );

    // WRITES NOTHING — the whole point of running the refusals before the lock, and
    // the reason this case is here and not only in `storage/db/tests/tags.rs`: the
    // verb's door has to inherit that property from the predicate it calls.
    assert_eq!(
        tags_of(&db, &task_id),
        vec!["auth".to_string()],
        "a rejection writes nothing — the card keeps its previous tag set"
    );

    // And the refusal is the predicate's, not a pre-empting check the verb invented:
    // a second shape the storage table refuses (`a--b`, the tokenizer's empty middle
    // segment) crosses the same way, while the ONE shape storage treats as a clear
    // is not refused here either — `,,` drops to an empty list with no survivors.
    run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "a--b" }),
    )
    .await
    .expect_err("an embedded double hyphen must be refused too");
    assert_eq!(
        tags_of(&db, &task_id),
        vec!["auth".to_string()],
        "still nothing written after the second refusal"
    );
}

#[tokio::test]
async fn tag_task_replaces_rather_than_appends() {
    let (_dir, db, task_id) = seeded("ht-tag-replace-").await;
    db.set_task_tags(&task_id, "auth,bug")
        .expect("seed the pair the verb will replace");

    run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "docs" }),
    )
    .await
    .expect("tag_task over the host-tool path");

    assert_eq!(
        tags_of(&db, &task_id),
        vec!["docs".to_string()],
        "the set is REPLACED as a unit — a tag set has no append, which is the same \
         property that lets an empty string clear it"
    );
}

/// THE RAW-PASS-THROUGH PIN, and the one property of this verb that is the verb's own
/// rather than the predicate's: `tags` is forwarded WHOLE to `Db::set_task_tags`,
/// which owns the split-and-trim. A trim added here — the obvious place for the next
/// contributor to put one — would make this verb and the Tauri command two doors that
/// normalise separately, and the first would write `"a, b"` where the second writes
/// `"a,b"` for the same intent.
///
/// Not one of Task 3's four named cases; it is the assertion that step 2's "it does
/// NOT split or trim" is a rule in the code and not only in its doc comment.
#[tokio::test]
async fn tag_task_forwards_the_raw_string_without_trimming_it() {
    let (_dir, db, task_id) = seeded("ht-tag-raw-").await;

    run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": " auth , bug " }),
    )
    .await
    .expect("padding around a tag is storage's to trim, not the verb's to refuse");

    assert_eq!(
        tags_of(&db, &task_id),
        vec!["auth".to_string(), "bug".to_string()],
        "the caller's padding is normalised by the ONE setter both doors reach"
    );
    assert_eq!(
        db.get_task(&task_id)
            .expect("get_task")
            .expect("the card")
            .tags,
        "auth,bug",
        "the stored cell carries no spaces — 'auth, bug' and 'auth,bug' are the \
         same intent and must write the same bytes"
    );
}

// ── The READ arms must carry tags in the TEXT, not only in `details` ──────────
//
// `ToolResult::details` is documented in the engine's own
// `tools/types.rs` as "Structured details the UI renders", while `content` is
// "The content blocks the LLM sees". So a tag that reaches only `details` is
// invisible to the model: it cannot inspect the existing set before `tag_task`
// REPLACES it, and it cannot read back what it just wrote. A write-then-read loop
// that cannot close is the defect these three cases exist to keep out — the
// previous fix carried the field on both DTOs and still left the model blind,
// because a DTO carrying a field is not the same as the sentence naming it.

/// `list_board`'s one line per card names the card's tags.
///
/// Asserted on the TEXT because that is the half the model reads. The mutation this
/// kills: drop the tag clause from `board_line` and `details` still carries `tags`,
/// so every `details`-based assertion stays green while the model goes on not
/// knowing what a card is tagged.
#[tokio::test]
async fn list_board_names_the_tags_in_the_model_facing_line() {
    let (_dir, db, task_id) = seeded("ht-tag-read-list-").await;
    let space = "/host-tools/verbs";

    run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "auth,bug" }),
    )
    .await
    .expect("tag the card first");

    let board = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": space }),
    )
    .await
    .expect("list_board");

    let text = text_of(&board);
    let line = text
        .lines()
        .find(|l| l.contains(&task_id))
        .unwrap_or_else(|| panic!("the card's row is missing from {text:?}"));
    assert!(
        line.contains("tags: auth, bug"),
        "`list_board`'s line must name the tags the model can see, got {line:?}"
    );
}

/// `get_task`'s sentence names the card's tags.
#[tokio::test]
async fn get_task_names_the_tags_in_the_model_facing_sentence() {
    let (_dir, db, task_id) = seeded("ht-tag-read-get-").await;

    run(
        &db,
        None,
        false,
        "tag_task",
        json!({ "task_id": task_id, "tags": "auth" }),
    )
    .await
    .expect("tag the card first");

    let detail = run(&db, None, false, "get_task", json!({ "task_id": task_id }))
        .await
        .expect("get_task");

    let detail_text = text_of(&detail);
    assert!(
        detail_text.contains("tags: auth"),
        "`get_task` must name the tags it can see, got {detail_text:?}"
    );
}

/// An UNTAGGED card says so rather than rendering an empty clause — otherwise
/// "no tags" and "this reader forgot the field" are the same string.
#[tokio::test]
async fn an_untagged_card_reads_as_no_tags_on_both_read_arms() {
    let (_dir, db, task_id) = seeded("ht-tag-read-none-").await;
    let space = "/host-tools/verbs";

    let board = run(
        &db,
        None,
        false,
        "list_board",
        json!({ "space_path": space }),
    )
    .await
    .expect("list_board");
    let board_text = text_of(&board);
    let line = board_text
        .lines()
        .find(|l| l.contains(&task_id))
        .expect("the card's row");
    assert!(
        line.contains("no tags"),
        "an untagged card must be distinguishable from a missing field, got {line:?}"
    );

    let detail = run(&db, None, false, "get_task", json!({ "task_id": task_id }))
        .await
        .expect("get_task");
    assert!(
        text_of(&detail).contains("no tags"),
        "`get_task` agrees with `list_board` about an untagged card"
    );
}
