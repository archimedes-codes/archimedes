//! Tests for `db/execution_dirs.rs`: the `session_execution_dirs` side table and
//! the three Db verbs that write and read it (`set_session_execution_dir`,
//! `session_execution_dir`, `session_execution_dir_or_identity`).
//!
//! The side table exists because SPACE IDENTITY (`sessions.cwd`) and EXECUTION
//! DIRECTORY are different values: the first drives Space membership, sync links
//! and tenant isolation, the second drives where native tools and ACP actually
//! run. This child pins the separation — a write to the side table never moves
//! `sessions.cwd`, and a read falls back to the identity cwd only when the side
//! row is absent AND the session exists.
//!
//! The three-way semantics are the heart of the child: `session_execution_dir`
//! answers ONLY the side row (None for both "no override" and "unknown session"),
//! while `session_execution_dir_or_identity` answers the side row, then the
//! identity cwd, and returns None ONLY for an unknown session. A scalar
//! `COALESCE` cannot express that distinction, so the fallback is two explicit
//! reads.

use crate::storage::db::*;

use super::support::*;

/// A fresh database in the ambient temp dir, the shape the sibling children use.
fn fresh(tag: &str) -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp(tag, "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// A recorded session whose identity cwd is a REAL directory, so the identity
/// fallback reads back a value that exists on disk.
fn record_at(db: &Db, id: &str, identity_cwd: &std::path::Path) {
    let mut info = title_session(id);
    info.cwd = identity_cwd.to_path_buf();
    db.record_session(&info).expect("record_session");
}

/// Round trip: a set writes the CANONICAL directory, the side-row read returns
/// it verbatim, and the fallback read prefers it over the identity cwd.
#[test]
fn set_then_read_round_trips_the_canonical_directory() {
    let (dir, db) = fresh("db-exec-dirs-");
    let identity = dir.join("identity");
    std::fs::create_dir_all(&identity).expect("identity dir");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&exec).expect("exec dir");
    record_at(&db, "s1", &identity);

    assert!(
        db.set_session_execution_dir("s1", exec.to_str().expect("utf8"))
            .expect("set succeeds"),
        "a known session id reports true"
    );
    let canonical = std::fs::canonicalize(&exec).expect("canonicalize");
    let canonical_text = canonical.to_str().expect("utf8").to_string();

    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        Some(canonical_text.clone()),
        "the side-row read returns the stored canonical text verbatim"
    );
    assert_eq!(
        db.session_execution_dir_or_identity("s1")
            .expect("fallback read"),
        Some(canonical_text),
        "the fallback read prefers the side row over the identity cwd"
    );
    assert_ne!(
        db.session_execution_dir_or_identity("s1")
            .expect("fallback read"),
        Some(identity.to_str().expect("utf8").to_string()),
        "the identity cwd is NOT the answer while an override exists"
    );
}

/// Non-canonical input is stored in canonical form: a path with a `.`
/// component and a redundant separator canonicalizes before the write, so the
/// stored text is the canonical string, not the caller's spelling.
#[test]
fn noncanonical_input_is_stored_canonicalized() {
    let (dir, db) = fresh("db-exec-dirs-");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&exec).expect("exec dir");
    record_at(&db, "s1", &dir.join("identity"));

    let noncanonical = format!("{}/./exec", dir.path().to_str().expect("utf8"));
    assert!(
        db.set_session_execution_dir("s1", &noncanonical)
            .expect("set succeeds"),
        "the non-canonical spelling still names an existing directory"
    );
    let canonical_text = std::fs::canonicalize(&exec)
        .expect("canonicalize")
        .to_str()
        .expect("utf8")
        .to_string();
    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        Some(canonical_text),
        "the stored text is the canonical form, not the caller's spelling"
    );
    assert_ne!(
        db.session_execution_dir("s1").expect("side read"),
        Some(noncanonical),
        "the verbatim read does not echo the non-canonical input"
    );
}

/// Old-row fallback: a session recorded BEFORE any override has no side row, so
/// the side read is None and the fallback read answers the identity cwd.
#[test]
fn old_row_without_override_falls_back_to_identity_cwd() {
    let (dir, db) = fresh("db-exec-dirs-");
    let identity = dir.join("identity");
    std::fs::create_dir_all(&identity).expect("identity dir");
    record_at(&db, "s1", &identity);

    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        None,
        "no side row means the side read is None"
    );
    assert_eq!(
        db.session_execution_dir_or_identity("s1")
            .expect("fallback read"),
        Some(identity.to_str().expect("utf8").to_string()),
        "the fallback read answers the identity cwd when no override exists"
    );
}

/// Identity untouched: setting an execution directory never moves
/// `sessions.cwd` — neither the row read, nor `session_cwds`, nor a re-run of
/// `record_session` (which upserts cwd from the SessionInfo it is given).
#[test]
fn identity_cwd_is_untouched_by_an_execution_directory_write() {
    let (dir, db) = fresh("db-exec-dirs-");
    let identity = dir.join("identity");
    std::fs::create_dir_all(&identity).expect("identity dir");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&exec).expect("exec dir");
    record_at(&db, "s1", &identity);
    let identity_text = identity.to_str().expect("utf8").to_string();

    db.set_session_execution_dir("s1", exec.to_str().expect("utf8"))
        .expect("set succeeds");

    let row = db.session("s1").expect("session read").expect("row exists");
    assert_eq!(
        row.cwd, identity_text,
        "db.session still reads the identity cwd"
    );
    let cwds = db.session_cwds().expect("session_cwds");
    assert_eq!(
        cwds,
        vec![("s1".to_string(), identity_text.clone())],
        "session_cwds still reports the identity cwd"
    );

    // A resume re-runs record_session with the SAME SessionInfo; the upsert must
    // not pick up the execution directory as the new identity cwd.
    record_at(&db, "s1", &identity);
    let row = db.session("s1").expect("session read").expect("row exists");
    assert_eq!(
        row.cwd, identity_text,
        "re-record_session leaves the identity cwd unchanged"
    );
    assert!(
        db.session_execution_dir("s1").expect("side read").is_some(),
        "the side row survives the re-record"
    );
}

/// Delete cascade: `Db::open` enables foreign keys, so deleting the session
/// removes its side row with it — no orphan override survives the session.
#[test]
fn deleting_the_session_cascades_the_side_row() {
    let (dir, db) = fresh("db-exec-dirs-");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&exec).expect("exec dir");
    record_at(&db, "s1", &dir.join("identity"));
    db.set_session_execution_dir("s1", exec.to_str().expect("utf8"))
        .expect("set succeeds");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM session_execution_dirs WHERE session_id = 's1'"
        ),
        1,
        "the side row exists before the delete"
    );

    db.delete_session("s1").expect("delete_session");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM session_execution_dirs WHERE session_id = 's1'"
        ),
        0,
        "the ON DELETE CASCADE foreign key removes the side row"
    );
}

/// Unknown id: the setter reports `Ok(false)` and writes nothing; both reads
/// return None (the fallback read's None means "unknown session", not "no
/// override").
#[test]
fn unknown_session_id_reports_false_and_reads_none() {
    let (dir, db) = fresh("db-exec-dirs-");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&exec).expect("exec dir");

    assert!(
        !db.set_session_execution_dir("nope", exec.to_str().expect("utf8"))
            .expect("set on an unknown id does not error"),
        "an unknown session id reports false"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_execution_dirs"),
        0,
        "the refused write stored no row"
    );
    assert_eq!(
        db.session_execution_dir("nope").expect("side read"),
        None,
        "the side read is None for an unknown id"
    );
    assert_eq!(
        db.session_execution_dir_or_identity("nope")
            .expect("fallback read"),
        None,
        "the fallback read is None ONLY for an unknown session"
    );
}

/// Missing directory: canonicalization fails BEFORE the mutex is taken, the
/// verb returns `DbError::Io`, and no row is written.
#[test]
fn a_missing_directory_is_an_io_error_and_writes_no_row() {
    let (dir, db) = fresh("db-exec-dirs-");
    record_at(&db, "s1", &dir.join("identity"));
    let missing = dir.join("does-not-exist");

    let err = db
        .set_session_execution_dir("s1", missing.to_str().expect("utf8"))
        .expect_err("a missing directory must fail");
    assert!(
        matches!(err, DbError::Io(_)),
        "the failure is DbError::Io, got {err:?}"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_execution_dirs"),
        0,
        "the failed write stored no row"
    );
    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        None,
        "the side read stays empty after the failed write"
    );
}

/// Re-set moves the directory: a second write upserts the same primary key, so
/// the side read answers the NEW canonical directory and the row count stays 1.
#[test]
fn re_setting_moves_the_directory() {
    let (dir, db) = fresh("db-exec-dirs-");
    let first = dir.join("first");
    let second = dir.join("second");
    std::fs::create_dir_all(&first).expect("first dir");
    std::fs::create_dir_all(&second).expect("second dir");
    record_at(&db, "s1", &dir.join("identity"));

    db.set_session_execution_dir("s1", first.to_str().expect("utf8"))
        .expect("first set");
    db.set_session_execution_dir("s1", second.to_str().expect("utf8"))
        .expect("second set");

    let second_text = std::fs::canonicalize(&second)
        .expect("canonicalize")
        .to_str()
        .expect("utf8")
        .to_string();
    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        Some(second_text),
        "the second write replaces the first"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_execution_dirs"),
        1,
        "the upsert keeps one row per session"
    );
}

/// Three-way semantics, side by side: with an override the side read and the
/// fallback read agree; without one they diverge exactly at the identity cwd;
/// for an unknown session both are None. This is the distinction a scalar
/// `COALESCE` cannot express.
#[test]
fn the_two_reads_have_distinct_three_way_semantics() {
    let (dir, db) = fresh("db-exec-dirs-");
    let identity = dir.join("identity");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&identity).expect("identity dir");
    std::fs::create_dir_all(&exec).expect("exec dir");
    record_at(&db, "s1", &identity);
    let identity_text = identity.to_str().expect("utf8").to_string();
    let exec_text = std::fs::canonicalize(&exec)
        .expect("canonicalize")
        .to_str()
        .expect("utf8")
        .to_string();

    // State 1: no override — side None, fallback identity.
    assert_eq!(db.session_execution_dir("s1").expect("side"), None);
    assert_eq!(
        db.session_execution_dir_or_identity("s1")
            .expect("fallback"),
        Some(identity_text.clone())
    );

    // State 2: override present — both reads answer the override.
    db.set_session_execution_dir("s1", exec.to_str().expect("utf8"))
        .expect("set");
    assert_eq!(
        db.session_execution_dir("s1").expect("side"),
        Some(exec_text.clone())
    );
    assert_eq!(
        db.session_execution_dir_or_identity("s1")
            .expect("fallback"),
        Some(exec_text)
    );

    // State 3: unknown session — both reads None.
    assert_eq!(db.session_execution_dir("nope").expect("side"), None);
    assert_eq!(
        db.session_execution_dir_or_identity("nope")
            .expect("fallback"),
        None
    );
}

/// Re-setting an override and then clearing it restores the exact pre-change
/// state (`None`): the rollback verbs compose in both directions.
#[test]
fn clear_restores_a_preexisting_override_and_reports_whether_a_row_existed() {
    let (dir, db) = fresh("db-exec-dirs-");
    let identity = dir.join("identity");
    let first = dir.join("first");
    let second = dir.join("second");
    std::fs::create_dir_all(&identity).expect("identity dir");
    std::fs::create_dir_all(&first).expect("first dir");
    std::fs::create_dir_all(&second).expect("second dir");
    record_at(&db, "s1", &identity);

    // No override: clearing is a no-op that reports false.
    assert!(
        !db.clear_session_execution_dir("s1").expect("clear"),
        "clearing a session with no override reports false"
    );
    assert_eq!(db.session_execution_dir("s1").expect("side read"), None);

    // A pre-existing override: clearing restores the `None` state and
    // reports true (a row was deleted).
    db.set_session_execution_dir("s1", first.to_str().expect("utf8"))
        .expect("set");
    assert!(
        db.clear_session_execution_dir("s1").expect("clear"),
        "clearing an existing override reports true"
    );
    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        None,
        "the pre-change no-override state is restored"
    );

    // An unknown id: false, no error, no row.
    assert!(
        !db.clear_session_execution_dir("nope").expect("clear"),
        "clearing an unknown session id reports false"
    );

    // Move-then-clear: the second value is what gets deleted.
    db.set_session_execution_dir("s1", first.to_str().expect("utf8"))
        .expect("first set");
    db.set_session_execution_dir("s1", second.to_str().expect("utf8"))
        .expect("second set");
    assert!(
        db.clear_session_execution_dir("s1").expect("clear"),
        "clearing the moved override reports true"
    );
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM session_execution_dirs WHERE session_id = 's1'"
        ),
        0,
        "the moved override row is gone"
    );
}

/// The unknown-id arm of `set_session_execution_dir` rolls the transaction
/// back explicitly (not by dropping the guard): the side table stays empty
/// and a pre-existing override for ANOTHER session is untouched.
#[test]
fn unknown_session_set_rolls_back_without_touching_other_rows() {
    let (dir, db) = fresh("db-exec-dirs-");
    let identity = dir.join("identity");
    let exec = dir.join("exec");
    std::fs::create_dir_all(&identity).expect("identity dir");
    std::fs::create_dir_all(&exec).expect("exec dir");
    record_at(&db, "s1", &identity);
    db.set_session_execution_dir("s1", exec.to_str().expect("utf8"))
        .expect("set");
    let before = db.session_execution_dir("s1").expect("side read");

    assert!(
        !db.set_session_execution_dir("nope", exec.to_str().expect("utf8"))
            .expect("unknown id does not error"),
        "an unknown session id reports false"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_execution_dirs"),
        1,
        "the refused write stored no row"
    );
    assert_eq!(
        db.session_execution_dir("s1").expect("side read"),
        before,
        "another session's override is untouched by the rolled-back write"
    );
}

/// The table is initialized through `init_standalone_schemas` (after
/// `lever_dirty`), not through `SCHEMA` or a `gate()` entry: a fresh `Db::open`
/// already has it, and the DDL lives only in `execution_dirs.rs`.
#[test]
fn the_side_table_is_initialized_by_the_standalone_schema_seam() {
    let (_dir, db) = fresh("db-exec-dirs-");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'session_execution_dirs'"
        ),
        1,
        "Db::open initializes the side table"
    );
    let source = include_str!("../execution_dirs.rs");
    assert!(
        source.contains("CREATE TABLE IF NOT EXISTS session_execution_dirs"),
        "the DDL lives in execution_dirs.rs"
    );
    let migrations = include_str!("../migrations.rs");
    let lever = migrations
        .find("super::lever_dirty::init_schema(conn)?")
        .expect("lever_dirty tail call");
    let exec = migrations
        .find("super::execution_dirs::init_schema(conn)")
        .expect("execution_dirs tail call");
    assert!(
        lever < exec,
        "execution_dirs is initialized AFTER lever_dirty"
    );
}
