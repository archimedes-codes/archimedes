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
