//! Tests for `db/context_dirs.rs`: the `session_context_dirs` side table — the
//! metadata-only Git/Sidebar context directory that is separate from Session
//! identity and runtime execution cwd.
//!
//! The separation this child pins is the whole point of the table: a write here
//! never moves `sessions.cwd`, never restarts a runtime, and never changes the
//! process execution directory. `session_context_dirs` is keyed by session id
//! with `ON DELETE CASCADE`, canonicalized BEFORE the lock, and initialized
//! through `init_standalone_schemas`.

use crate::storage::db::*;

use super::support::*;

/// A fresh database in the ambient temp dir, the shape the sibling children use.
fn fresh(tag: &str) -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp(tag, "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// A recorded session whose identity cwd is a REAL directory.
fn record_at(db: &Db, id: &str, identity_cwd: &std::path::Path) {
    let mut info = title_session(id);
    info.cwd = identity_cwd.to_path_buf();
    db.record_session(&info).expect("record_session");
}

/// Round trip: set writes the CANONICAL directory, the read returns it verbatim.
#[test]
fn set_then_read_round_trips_the_canonical_directory() {
    let (dir, db) = fresh("db-context-dirs-");
    let identity = dir.join("identity");
    std::fs::create_dir_all(&identity).expect("identity dir");
    let context = dir.join("context");
    std::fs::create_dir_all(&context).expect("context dir");
    record_at(&db, "s1", &identity);

    assert!(
        db.set_session_context_dir("s1", context.to_str().expect("utf8"))
            .expect("set succeeds")
            .is_some(),
        "a known session id returns the canonical path"
    );
    let canonical = std::fs::canonicalize(&context)
        .expect("canonicalize")
        .to_str()
        .expect("utf8")
        .to_string();
    assert_eq!(
        db.session_context_dir("s1").expect("side read"),
        Some(canonical),
        "the side-row read returns the stored canonical text verbatim"
    );
}

/// Non-canonical input is stored in canonical form.
#[test]
fn noncanonical_input_is_stored_canonicalized() {
    let (dir, db) = fresh("db-context-dirs-");
    let context = dir.join("context");
    std::fs::create_dir_all(&context).expect("context dir");
    record_at(&db, "s1", &dir.join("identity"));

    let noncanonical = format!("{}/./context", dir.path().to_str().expect("utf8"));
    assert!(
        db.set_session_context_dir("s1", &noncanonical)
            .expect("set succeeds")
            .is_some(),
        "the non-canonical spelling still names an existing directory"
    );
    let canonical_text = std::fs::canonicalize(&context)
        .expect("canonicalize")
        .to_str()
        .expect("utf8")
        .to_string();
    assert_eq!(
        db.session_context_dir("s1").expect("side read"),
        Some(canonical_text),
        "the stored text is the canonical form, not the caller's spelling"
    );
}

/// A session with no context row reads None — there is no identity fallback on
/// this table (the context directory is metadata only; absence means "no context
/// override", not "the identity cwd").
#[test]
fn no_row_reads_none_with_no_identity_fallback() {
    let (dir, db) = fresh("db-context-dirs-");
    let identity = dir.join("identity");
    std::fs::create_dir_all(&identity).expect("identity dir");
    record_at(&db, "s1", &identity);

    assert_eq!(
        db.session_context_dir("s1").expect("side read"),
        None,
        "no context row means None — the context table never falls back to the identity cwd"
    );
}

/// Isolation: a context-directory write never moves `sessions.cwd` or
/// `session_cwds`; the context row remains metadata only.
#[test]
fn context_write_leaves_identity_cwd_untouched() {
    let (dir, db) = fresh("db-context-dirs-");
    let identity = dir.join("identity");
    std::fs::create_dir_all(&identity).expect("identity dir");
    let context = dir.join("context");
    std::fs::create_dir_all(&context).expect("context dir");
    record_at(&db, "s1", &identity);
    let identity_text = identity.to_str().expect("utf8").to_string();

    db.set_session_context_dir("s1", context.to_str().expect("utf8"))
        .expect("context dir set");

    let row = db.session("s1").expect("session read").expect("row exists");
    assert_eq!(
        row.cwd, identity_text,
        "db.session still reads the identity cwd — a context write never moves it"
    );
    let cwds = db.session_cwds().expect("session_cwds");
    assert_eq!(
        cwds,
        vec![("s1".to_string(), identity_text)],
        "session_cwds still reports the identity cwd"
    );
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM session_context_dirs WHERE session_id = 's1'"
        ),
        1,
        "the context side table holds exactly its own row"
    );
}

/// Delete cascade: deleting the session removes its context row.
#[test]
fn deleting_the_session_cascades_the_side_row() {
    let (dir, db) = fresh("db-context-dirs-");
    let context = dir.join("context");
    std::fs::create_dir_all(&context).expect("context dir");
    record_at(&db, "s1", &dir.join("identity"));
    db.set_session_context_dir("s1", context.to_str().expect("utf8"))
        .expect("set succeeds");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM session_context_dirs WHERE session_id = 's1'"
        ),
        1,
        "the side row exists before the delete"
    );

    db.delete_session("s1").expect("delete_session");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM session_context_dirs WHERE session_id = 's1'"
        ),
        0,
        "the ON DELETE CASCADE foreign key removes the side row"
    );
}

/// Unknown id: the setter reports `Ok(false)` and writes nothing.
#[test]
fn unknown_session_id_reports_false_and_writes_nothing() {
    let (dir, db) = fresh("db-context-dirs-");
    let context = dir.join("context");
    std::fs::create_dir_all(&context).expect("context dir");

    assert!(
        db.set_session_context_dir("nope", context.to_str().expect("utf8"))
            .expect("set on an unknown id does not error")
            .is_none(),
        "an unknown session id returns None"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_context_dirs"),
        0,
        "the refused write stored no row"
    );
    assert_eq!(
        db.session_context_dir("nope").expect("side read"),
        None,
        "the side read is None for an unknown id"
    );
}

/// Missing directory: canonicalization fails BEFORE the mutex is taken, the
/// verb returns `DbError::Io`, and no row is written.
#[test]
fn a_missing_directory_is_an_io_error_and_writes_no_row() {
    let (dir, db) = fresh("db-context-dirs-");
    record_at(&db, "s1", &dir.join("identity"));
    let missing = dir.join("does-not-exist");

    let err = db
        .set_session_context_dir("s1", missing.to_str().expect("utf8"))
        .expect_err("a missing directory must fail");
    assert!(
        matches!(err, DbError::Io(_)),
        "the failure is DbError::Io, got {err:?}"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_context_dirs"),
        0,
        "the failed write stored no row"
    );
}

/// A regular file is not a usable context directory: canonicalization alone
/// would accept it, so the setter must reject it before opening a transaction.
#[test]
fn a_regular_file_is_rejected_and_writes_no_row() {
    let (dir, db) = fresh("db-context-dirs-file-");
    record_at(&db, "s1", &dir.join("identity"));
    let file = dir.join("context-file");
    std::fs::write(&file, "not a directory").expect("regular file");

    db.set_session_context_dir("s1", file.to_str().expect("utf8"))
        .expect_err("a regular file must not be accepted as a context directory");
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_context_dirs"),
        0,
        "the refused write stored no row"
    );
}

/// Re-set moves the directory; clear removes it and reports whether a row existed.
#[test]
fn re_setting_moves_and_clear_removes_the_directory() {
    let (dir, db) = fresh("db-context-dirs-");
    let first = dir.join("first");
    let second = dir.join("second");
    std::fs::create_dir_all(&first).expect("first dir");
    std::fs::create_dir_all(&second).expect("second dir");
    record_at(&db, "s1", &dir.join("identity"));

    db.set_session_context_dir("s1", first.to_str().expect("utf8"))
        .expect("first set");
    db.set_session_context_dir("s1", second.to_str().expect("utf8"))
        .expect("second set");

    let second_text = std::fs::canonicalize(&second)
        .expect("canonicalize")
        .to_str()
        .expect("utf8")
        .to_string();
    assert_eq!(
        db.session_context_dir("s1").expect("side read"),
        Some(second_text),
        "the second write replaces the first"
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_context_dirs"),
        1,
        "the upsert keeps one row per session"
    );

    assert!(
        db.clear_session_context_dir("s1").expect("clear"),
        "clearing an existing row reports true"
    );
    assert_eq!(
        db.session_context_dir("s1").expect("side read"),
        None,
        "the pre-change no-override state is restored"
    );
    assert!(
        !db.clear_session_context_dir("s1").expect("clear again"),
        "clearing a session with no row reports false"
    );
    assert!(
        !db.clear_session_context_dir("nope").expect("clear unknown"),
        "clearing an unknown id reports false"
    );
}

/// The table is initialized through `init_standalone_schemas` — a fresh `Db::open`
/// already has it, and the DDL lives only in `context_dirs.rs`.
#[test]
fn the_side_table_is_initialized_by_the_standalone_schema_seam() {
    let (_dir, db) = fresh("db-context-dirs-");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'session_context_dirs'"
        ),
        1,
        "Db::open initializes the side table"
    );
    let source = include_str!("../context_dirs.rs");
    assert!(
        source.contains("CREATE TABLE IF NOT EXISTS session_context_dirs"),
        "the DDL lives in context_dirs.rs"
    );
    let migrations = include_str!("../migrations.rs");
    assert!(
        migrations.contains("super::context_dirs::init_schema(conn)"),
        "context_dirs is initialized by the standalone schema seam"
    );
}

fn legacy_fixture() -> (
    crate::test_support::ScratchDir,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-legacy-exec-dirs-", "scratch");
    let path = dir.join("t.db");
    let identity = dir.join("identity");
    let context = dir.join("context");
    let override_dir = dir.join("legacy-override");
    for path in [&identity, &context, &override_dir] {
        std::fs::create_dir_all(path).expect("fixture directory");
    }
    let conn = Connection::open(&path).expect("raw legacy db");
    conn.execute_batch(SCHEMA).expect("current main schema");
    conn.execute_batch(
        "CREATE TABLE session_execution_dirs (
             session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
             cwd TEXT NOT NULL
         );
         CREATE TABLE session_context_dirs (
             session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
             cwd TEXT NOT NULL
         );",
    )
    .expect("legacy side tables");
    conn.execute(
        "INSERT INTO sessions (id, cwd, created_at, capabilities_json)
         VALUES ('s1', ?1, 1, '{}')",
        rusqlite::params![identity.to_string_lossy()],
    )
    .expect("identity row");
    conn.execute(
        "INSERT INTO session_execution_dirs (session_id, cwd) VALUES ('s1', ?1)",
        rusqlite::params![override_dir.to_string_lossy()],
    )
    .expect("legacy override row");
    conn.execute(
        "INSERT INTO session_context_dirs (session_id, cwd) VALUES ('s1', ?1)",
        rusqlite::params![context.to_string_lossy()],
    )
    .expect("context row");
    drop(conn);
    (dir, path, identity, context, override_dir)
}

#[test]
fn legacy_execution_dirs_are_dropped_without_rewriting_identity_or_context() {
    let (_dir, path, identity, context, override_dir) = legacy_fixture();
    let identity_text = identity.to_string_lossy().to_string();
    let context_text = context.to_string_lossy().to_string();
    let db = Db::open(&path).expect("legacy database opens");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'session_execution_dirs'"
        ),
        0
    );
    assert_eq!(
        db.session("s1").expect("session read").expect("row").cwd,
        identity_text,
        "the override value is never copied into sessions.cwd"
    );
    assert_eq!(
        db.session_context_dir("s1").expect("context read"),
        Some(context_text.clone())
    );
    assert_eq!(
        raw_scalar(&db, "SELECT COUNT(*) FROM session_context_dirs"),
        1
    );
    assert!(override_dir.is_dir(), "no directory is deleted");

    drop(db);
    let db = Db::open(&path).expect("a second open is a no-op");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'session_execution_dirs'"
        ),
        0
    );
    assert_eq!(
        db.session("s1").expect("session read").expect("row").cwd,
        identity_text
    );
    assert_eq!(
        db.session_context_dir("s1").expect("context read"),
        Some(context_text)
    );
}

#[test]
fn fresh_and_already_absent_execution_dirs_databases_stay_absent() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-fresh-exec-dirs-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("fresh database opens");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'session_execution_dirs'"
        ),
        0
    );
    drop(db);
    let db = Db::open(&path).expect("reopen without the legacy table");
    assert_eq!(
        raw_scalar(
            &db,
            "SELECT COUNT(*) FROM sqlite_master \
             WHERE type = 'table' AND name = 'session_execution_dirs'"
        ),
        0
    );
}
