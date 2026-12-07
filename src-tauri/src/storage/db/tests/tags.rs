//! Tests for `db/tags.rs`: the card-tag subject — the grammar predicate, the
//! comma-joined cell encoding, the refusing setter, and the crash-idempotent
//! ALTER that adds `tasks.tags` to a database created before the column existed.
//!
//! The mirror rule (ADR 0113) names the file, not the verb: `db/tags.rs` is a
//! production sibling of its own, so it gets a same-named test child.
//!
//! THE TWO RULES THE SUBJECT EXISTS TO HOLD, both mirrored from artifacts:
//!   - a tag is a KEY, so the predicate REFUSES and never cleans — a mangled tag
//!     is a DIFFERENT tag (the rule `commands/tasks.rs` states for artifact keys);
//!   - the grammar is `[a-z0-9][a-z0-9-]{0,39}`, the same shape an artifact key
//!     must have, because a tag is resolved by a `#` Mention token and must
//!     survive that tokenizer (`TASK_MENTION_RE` in `src/lib/skills.ts` is the
//!     shape it has to survive).
//!
//! The setter takes a RAW comma-separated string and owns the split-and-trim
//! itself: the Tauri command and the host verb are two doors, and two doors that
//! each normalise would write different spellings of the same intent. These
//! tests pin that the normalisation happens HERE and nowhere else.

use rusqlite::Connection;

use crate::storage::db::*;

use super::support::*;

/// Read the raw `tasks.tags` cell for one card through an INDEPENDENT query on
/// the same file — the `artifact_rows` precedent: the assertions ask what the
/// DATABASE holds, not what a `Db` method chose to report.
fn raw_tags_cell(db: &Db, task_id: &str) -> Option<String> {
    db.conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT tags FROM tasks WHERE id = ?1",
            rusqlite::params![task_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .expect("the card row")
}

/// (the grammar) a tag outside `[a-z0-9][a-z0-9-]{0,39}` is refused with
/// `BadTaskTag` and WRITES NOTHING — the column keeps its previous value.
///
/// The table is one case per refusal SHAPE: empty (the first character cannot
/// match `[a-z0-9]`), uppercase (the tokenizer is lowercase-only), underscore
/// and `#` (outside the grammar entirely), a leading and an embedded hyphen
/// (the grammar forbids both — `TASK_MENTION_RE`'s `(?:-[a-z0-9]+)*` arm lets a
/// hyphen only SEPARATE two alphanumeric runs, so `-auth` and `a--b` both leave
/// an empty segment), 41 bytes (the cap), and a non-ASCII tag (a byte outside the
/// grammar's alphabet).
///
/// MUTATION: delete the refusal loop in `set_task_tags` and the error assertion
/// reddens while the raw-cell assertion below proves nothing was written.
#[test]
fn a_tag_outside_the_grammar_is_refused_and_writes_nothing() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-refuse-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("db should open");
    let space = board_space("tag-refuse");
    let task = db.create_task(&space, "tags", None, None).expect("create");
    db.set_task_tags(&task.id, "auth,bug")
        .expect("seed a well-formed pair");

    // THE `""` CASE IS THE ONE SHAPE THE TABLE AND THE SHAPE TEXT DISAGREE ON,
    // and the resolution is step 5's own words: "splits on `,`, trims each
    // segment, DROPS EMPTIES, refuses any SURVIVOR outside the grammar". `""`
    // drops to an empty list, an empty list has no survivors to refuse, and the
    // empty list is NULL — a CLEAR, not a refusal. (`tag_is_well_formed("")` is
    // still `false` — the predicate refuses the empty tag; it is the setter's
    // drop-empties pass that turns `""` into a clear before the predicate ever
    // sees it.) The table below therefore covers the NON-EMPTY shapes only.
    let cases: &[(&str, &str)] = &[
        ("Auth", "uppercase — the `#` tokenizer is lowercase-only"),
        ("a_b", "underscore — outside the grammar"),
        (
            "#auth",
            "a `#` prefix is the mention MARKER, not part of the key",
        ),
        (
            "a--b",
            "an embedded double hyphen — the tokenizer's `(?:-[a-z0-9]+)*` \
                  arm forbids an empty middle segment",
        ),
        (
            "-auth",
            "a leading hyphen — the grammar's first character is [a-z0-9]",
        ),
        ("auth-", "a trailing hyphen — same tokenizer arm, other end"),
        (&"a".repeat(41), "41 bytes — the cap is 40, and it is BYTES"),
        ("authé", "non-ASCII — a byte outside the grammar's alphabet"),
        (
            "auth, Nope",
            "the SECOND segment is the bad one — the trim makes ` Nope` a survivor \
             named `Nope`, and the refusal names THAT tag, not the raw string",
        ),
    ];
    for (raw, why) in cases {
        let expected_tag = if raw.contains("Nope") { "Nope" } else { *raw };
        let err = db.set_task_tags(&task.id, raw).expect_err(&format!(
            "{raw:?} is not a tag ({why}) — it must be refused"
        ));
        assert!(
            matches!(err, BoardError::BadTaskTag { ref tag } if tag == expected_tag),
            "for {raw:?} ({why}): the refusal is `BadTaskTag` naming the tag, got {err:?}"
        );
        assert_eq!(
            raw_tags_cell(&db, &task.id).as_deref(),
            Some("auth,bug"),
            "for {raw:?} ({why}): a rejection WRITES NOTHING — the cell keeps its \
             previous value"
        );
        let row = db.get_task(&task.id).expect("get_task").expect("the row");
        assert_eq!(
            row.tags, "auth,bug",
            "for {raw:?} ({why}): the re-read row still carries the old tags"
        );
    }
}

/// (the encoding) a well-formed tag list round-trips through the column:
/// `["auth","bug"]` is the cell `"auth,bug"`, and the cell parses back to the
/// same list in the same order.
///
/// Order is load-bearing: the cell is INSERTION order with no sort, so a reader
/// that reordered the segments would redden here and nowhere else.
#[test]
fn a_well_formed_tag_round_trips_through_the_column() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-roundtrip-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("db should open");
    let space = board_space("tag-roundtrip");
    let task = db.create_task(&space, "tags", None, None).expect("create");

    let row = db.set_task_tags(&task.id, "auth,bug").expect("set");
    assert_eq!(row.tags, "auth,bug", "the setter answers the re-read row");
    assert_eq!(
        raw_tags_cell(&db, &task.id).as_deref(),
        Some("auth,bug"),
        "the cell is the comma-joined list, in insertion order"
    );
    assert_eq!(
        Db::parse_tags(raw_tags_cell(&db, &task.id).as_deref()),
        vec!["auth".to_string(), "bug".to_string()],
        "the cell parses back to the same list, in the same order"
    );

    // A single tag is the degenerate list — no comma, no trailing comma.
    let row = db.set_task_tags(&task.id, "lonely").expect("set");
    assert_eq!(row.tags, "lonely");
    assert_eq!(
        raw_tags_cell(&db, &task.id).as_deref(),
        Some("lonely"),
        "no trailing comma for a one-tag list"
    );

    // The setter is a SET, not an append: the second write replaces the first.
    let row = db
        .set_task_tags(&task.id, "zeta,alpha,mid")
        .expect("set again");
    assert_eq!(row.tags, "zeta,alpha,mid");
    assert_eq!(
        raw_tags_cell(&db, &task.id).as_deref(),
        Some("zeta,alpha,mid"),
        "the second write REPLACES the first — insertion order is the caller's"
    );
}

/// (the encoding, the empty list) an empty tag list is stored as NULL, not
/// `""` — `""` would be a WRITE of an empty tag list, and the repo's rule that
/// `""` is a WRITE and not a clear makes that distinction load-bearing. The
/// public field is a plain `String`, so the empty list reads back as `""` on the
/// WIRE while the CELL stays NULL.
#[test]
fn an_empty_tag_list_is_stored_as_null_not_an_empty_string() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-empty-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("db should open");
    let space = board_space("tag-empty");
    let task = db.create_task(&space, "tags", None, None).expect("create");
    assert_eq!(
        raw_tags_cell(&db, &task.id),
        None,
        "a card created WITHOUT tags has no cell — the DDL's NULL, not `\"\"`"
    );
    assert_eq!(
        db.get_task(&task.id).expect("get_task").expect("row").tags,
        "",
        "a NULL cell reads as the EMPTY STRING on the wire — the public field is \
         `String`, never `Option<String>`"
    );

    // A non-empty list, then the empty list: the clear is a NULL write.
    db.set_task_tags(&task.id, "auth,bug").expect("set");
    assert_eq!(raw_tags_cell(&db, &task.id).as_deref(), Some("auth,bug"));
    let row = db.set_task_tags(&task.id, "").expect("the empty list");
    assert_eq!(row.tags, "", "the wire answer is the empty string");
    assert_eq!(
        raw_tags_cell(&db, &task.id),
        None,
        "the empty list is NULL, NOT `\"\"` — `\"\"` would be a write of an \
         empty tag list, and `\"\"` is a WRITE and not a clear"
    );
    assert_eq!(
        Db::parse_tags(None),
        Vec::<String>::new(),
        "a NULL cell parses to the empty list"
    );
    assert_eq!(
        Db::parse_tags(Some("")),
        Vec::<String>::new(),
        "an empty cell parses to the empty list too — lenient on read"
    );
}

/// (idempotence) setting the same tags twice writes the same cell and answers
/// the re-read row both times — the setter is a SET, and a repeated SET is a
/// no-op on the data while still stamping `updated_at`.
#[test]
fn setting_tags_twice_is_idempotent_and_returns_the_row() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-idempotent-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("db should open");
    let space = board_space("tag-idempotent");
    let task = db.create_task(&space, "tags", None, None).expect("create");

    let first = db.set_task_tags(&task.id, "auth,bug").expect("first set");
    let second = db.set_task_tags(&task.id, "auth,bug").expect("second set");
    assert_eq!(first.tags, "auth,bug");
    assert_eq!(
        second.tags, first.tags,
        "the second answer is the same tag list"
    );
    assert_eq!(
        second.id, first.id,
        "the second answer is the SAME row — the setter returns the re-read row"
    );
    assert_eq!(
        raw_tags_cell(&db, &task.id).as_deref(),
        Some("auth,bug"),
        "the cell is written once as far as the DATA can tell"
    );
    assert!(
        second.updated_at >= first.updated_at,
        "`updated_at` is stamped by the second write (the clock may not move on a \
         fast machine, and that is fine — what is pinned is that it never goes BACK)"
    );
}

/// (the missing task) a `task_id` with no `tasks` row is `MissingTask`, and the
/// grammar refusals run BEFORE the existence check exactly as `write_artifact`
/// runs them before its lock — so a bad tag on a missing card is `BadTaskTag`,
/// not `MissingTask`, and neither writes a row.
#[test]
fn a_setting_tags_on_a_missing_task_is_an_error_not_a_silent_write() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-missing-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("db should open");
    db.get_board(&board_space("tag-missing")).expect("seed");

    let err = db
        .set_task_tags("tsk_missing", "auth")
        .expect_err("a card that does not exist must be refused, not written against");
    assert!(
        matches!(err, BoardError::MissingTask(ref id) if id == "tsk_missing"),
        "the refusal names the id it refused; got {err:?}"
    );

    // The refusal ORDER, pinned: the grammar check runs before the existence
    // check, so a bad tag on a missing card is a grammar refusal.
    let err = db
        .set_task_tags("tsk_missing", "Nope")
        .expect_err("a bad tag is refused even before the id is checked");
    assert!(
        matches!(err, BoardError::BadTaskTag { ref tag } if tag == "Nope"),
        "the grammar refusal runs BEFORE the existence check; got {err:?}"
    );

    let rows: i64 = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT COUNT(*) FROM tasks WHERE id = 'tsk_missing'",
            [],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(rows, 0, "a rejection writes NOTHING — no phantom card");
}

/// (the ALTER, crash-idempotent) a database created WITHOUT the `tags` column
/// opens cleanly, ends with the column, and opens AGAIN with no error — the
/// `pragma_table_info` probe makes the second open a no-op.
///
/// The fixture is hand-built on purpose: no `SCHEMA_WITHOUT_*` fixture can omit
/// a `tasks` column because NO fixture creates a `tasks` table at all (the
/// `legacy_batch!`/`legacy_tail!` fixtures assemble `sessions` + `stages` +
/// `spaces` + a `messages` tail). The pre-column `tasks` shape is exactly the
/// `CREATE TABLE IF NOT EXISTS tasks` in `SCHEMA` MINUS the `tags` column, and
/// that is what this builds. The probe assertion is the fixture's own honesty:
/// if the ALTER ever stops being needed (or the fixture stops being legacy),
/// this test says so instead of passing vacuously.
#[test]
fn open_twice_adds_the_tags_column_exactly_once() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-alter-", "scratch");
    let path = dir.join("t.db");

    // The PRE-COLUMN database: `tasks` in its pre-`tags` shape, plus one card.
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE sessions (
            id TEXT PRIMARY KEY,
            cwd TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            title TEXT,
            capabilities_json TEXT NOT NULL
        );
        CREATE TABLE tasks (
            id TEXT PRIMARY KEY,
            space_path TEXT NOT NULL,
            number INTEGER NOT NULL,
            title TEXT NOT NULL,
            body TEXT,
            spec_path TEXT,
            stage_slug TEXT NOT NULL,
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        INSERT INTO sessions VALUES ('s1', '/tmp', 1, NULL, '{}');
        INSERT INTO tasks VALUES (
            'tsk_legacy', '/board-space/tag-alter', 1, 'legacy card', NULL, NULL,
            'backlog', 0, 1, 1
        );",
    )
    .unwrap();
    let has_tags: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name = 'tags'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        has_tags, 0,
        "the fixture is LEGACY: no `tags` column before the first open"
    );
    drop(conn);

    // The first `Db::open` must SUCCEED and the column must be there.
    let db = Db::open(&path).expect("the first open adds the column");
    let has_tags: i64 = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name = 'tags'",
            [],
            |row| row.get(0),
        )
        .expect("probe");
    assert_eq!(has_tags, 1, "the ALTER added the column on the first open");
    let row = db
        .get_task("tsk_legacy")
        .expect("get_task")
        .expect("the legacy card survived");
    assert_eq!(
        row.tags, "",
        "the legacy card's absent cell reads as the empty string"
    );
    drop(db);

    // The SECOND `Db::open` must succeed — the probe makes the ALTER a no-op —
    // and the column must STILL be there, with the card intact.
    let db = Db::open(&path).expect("the second open is a clean no-op");
    let has_tags: i64 = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('tasks') WHERE name = 'tags'",
            [],
            |row| row.get(0),
        )
        .expect("probe");
    assert_eq!(has_tags, 1, "the column survived the second open");
    let rows: i64 = db
        .conn
        .lock()
        .expect("db mutex poisoned")
        .query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))
        .expect("count");
    assert_eq!(rows, 1, "the legacy card is still the only card");
}

/// (lenient read) a hand-edited cell with empty segments reads without
/// crashing: `"a,,b,"` parses to `["a","b"]`. The cell is TEXT a person or a
/// future migration can edit by hand, and a board READ must not fail on it —
/// the same leniency `stages.next_outcomes`' JSON gets.
#[test]
fn a_hand_edited_tag_cell_with_empty_segments_reads_leniently() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-tag-lenient-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("db should open");
    let space = board_space("tag-lenient");
    let task = db.create_task(&space, "tags", None, None).expect("create");

    // Hand-edit the cell behind the setter's back — the write door refuses
    // these shapes, so only the RAW cell can hold them.
    db.conn
        .lock()
        .expect("db mutex poisoned")
        .execute(
            "UPDATE tasks SET tags = ?2 WHERE id = ?1",
            rusqlite::params![task.id, "a,,b,"],
        )
        .expect("hand-edit");

    assert_eq!(
        Db::parse_tags(Some("a,,b,")),
        vec!["a".to_string(), "b".to_string()],
        "empty segments are DROPPED, not parsed as empty tags"
    );
    let row = db.get_task(&task.id).expect("get_task").expect("row");
    assert_eq!(
        row.tags, "a,b",
        "a hand-edited cell READS through the board: empty segments dropped"
    );

    // The same leniency at the extremes: a lone comma, and trailing commas
    // only — both parse to the empty list, neither crashes a board read.
    assert_eq!(Db::parse_tags(Some(",")), Vec::<String>::new());
    assert_eq!(Db::parse_tags(Some(",,,")), Vec::<String>::new());
    assert_eq!(Db::parse_tags(Some("a,")), vec!["a".to_string()]);
    assert_eq!(Db::parse_tags(Some("a")), vec!["a".to_string()]);
}

/// (the predicate) the grammar itself, table-driven in both directions —
/// accepted and refused — including the two boundary bytes the cap and the
/// alphabet are drawn at.
///
/// This is the SAME predicate `commands/` imports (the ownership rule: the
/// predicate lives in storage, commands import it, never the reverse), so the
/// table is the contract both doors inherit.
#[test]
fn the_tag_grammar_predicate_accepts_and_refuses_by_the_same_rule() {
    for raw in [
        "a",
        "0",
        "auth",
        "a-b",
        "a1",
        "auth-bug-fix",
        &"a".repeat(40),
    ] {
        assert!(
            Db::tag_is_well_formed(raw),
            "{raw:?} is inside the grammar — [a-z0-9][a-z0-9-]{{0,39}} — and must be accepted"
        );
    }
    for raw in [
        "",
        "Auth",
        "A-b",
        "a_b",
        "#auth",
        "a--b",
        "-auth",
        "auth-",
        "a b",
        "a.b",
        "áuth",
        &"a".repeat(41),
        "🦀",
    ] {
        assert!(
            !Db::tag_is_well_formed(raw),
            "{raw:?} is OUTSIDE the grammar and must be refused (a mangled tag is a \
             different tag — the predicate refuses, never cleans)"
        );
    }
    // The encode half of the contract: an empty slice is NULL, a filled slice is
    // the comma-joined string in order.
    assert_eq!(Db::encode_tags(&[]), None);
    assert_eq!(
        Db::encode_tags(&["a".to_string(), "b".to_string()]),
        Some("a,b".to_string())
    );
}
