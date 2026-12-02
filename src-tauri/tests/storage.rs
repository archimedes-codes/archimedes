//! Integration test for the SQLite persistence layer (Task 5).
//!
//! Covers: schema creation, session upsert, message upsert semantics (two
//! agent-text chunks sharing one message_key collapse to a single row with
//! the accumulated text), session listing, history fetch, and cascade
//! delete (deleting a session removes its messages).

use std::path::Path;
use std::path::PathBuf;

use archimedes_lib::agent::SessionInfo;
use archimedes_lib::storage::Db;

/// A scratch dir plus the path of a database file inside it. The guard is
/// FIRST in the tuple on purpose: destructured locals drop in reverse
/// declaration order, so the `Db` opened at `path` closes before the dir
/// holding it is removed (#96's Windows half — Unix tolerates the unlink,
/// Windows does not, and no Windows run has been performed from this box).
fn temp_db(tag: &str) -> (archimedes_lib::test_support::ScratchDir, PathBuf) {
    let dir =
        archimedes_lib::test_support::ScratchDir::in_env_temp("archimedes-storage-test-", tag);
    let path = dir.join("t.db");
    (dir, path)
}

/// A path that is deliberately NEVER created — the `space_trusted`
/// canonicalize-failure probe. It owns nothing because it makes nothing;
/// converting it to a guard would create the very directory whose absence
/// the assertion depends on.
fn missing_db_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "archimedes-storage-test-missing-{}",
        uuid::Uuid::new_v4()
    ))
}

/// #96: the storage fixture must OWN its scratch. `temp_db_path()` used to hand
/// back a bare `PathBuf` naming a file in the temp dir, so nothing removed it
/// if an assertion failed first. The GREEN half of this assertion is the real
/// win in this file (one dir per run, measured); the drop is what makes the
/// panic path cost nothing.
#[test]
fn the_temp_db_fixture_removes_its_scratch_when_its_owner_is_dropped() {
    let (dir, path) = temp_db("drop-guard");
    let db = Db::open(&path).expect("db should open");
    db.record_session(&sample_session())
        .expect("record_session should succeed");
    // The DIR, not the file inside it — the guard owns the dir and the db file
    // (`t.db`) goes down with the whole tree.
    let captured = dir.to_path_buf();
    assert!(captured.exists(), "Db::open created the fixture dir");
    assert!(path.exists(), "Db::open created the db file inside it");
    // The guard is dropped LAST (reverse declaration order), i.e. after the
    // `Db` — the ordering Windows needs and Linux cannot show.
    drop((db, dir));
    assert!(
        !captured.exists(),
        "the fixture's scratch goes with its owner: {captured:?}"
    );
}

/// The panic path: an assertion that FAILS while the fixture still owns its
/// scratch must not leave it behind. The guard is MOVED INTO the panicking
/// scope — that is the value the unwind drops (the `test_support` /
/// `agent/mcp/oauth.rs` precedent). What this does NOT pin is #96's headline
/// case — a test failing with its guard as a plain local, so the HARNESS's own
/// unwind would have to remove the dir — because Rust makes no portable
/// guarantee there and status-doc D10 assigns that case to task 09's census.
#[test]
fn a_panicking_assertion_still_removes_the_temp_db_scratch() {
    let (dir, path) = temp_db("panic-guard");
    let captured = {
        let db = Db::open(&path).expect("db should open");
        let p = dir.to_path_buf();
        assert!(p.is_dir(), "the guard created its dir");
        assert!(path.exists(), "Db::open created the db file inside it");
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            // The guard MOVES into the panicking scope: that is the value the
            // unwind drops. Created outside the closure, this asserts nothing.
            //
            // ONE tuple VALUE, bound to a single name — NOT `let (_db, _path,
            // _dir) = (db, path, dir);`. That destructures into three locals, and
            // locals drop in REVERSE declaration order, so `_dir` would go FIRST:
            // the dir is removed while the SQLite handle inside it is still open.
            // Linux unlinks happily so the test passes there; Windows refuses the
            // removal and `ScratchDir::drop`'s `let _ =` swallows it, so the dir
            // survives and this assertion fails — which is exactly what it did on
            // CI's windows-latest leg. A tuple VALUE drops left-to-right, so `db`
            // closes before `dir` is removed: the ordering Windows needs and Linux
            // cannot show. Same reasoning as `harness_store.rs`'s panic test.
            let _fixture = (db, path, dir);
            assert_eq!(
                1, 2,
                "an assertion fails while the fixture owns its scratch"
            );
        }));
        assert!(r.is_err(), "the assertion failed as arranged");
        p
    };
    assert!(
        !captured.exists(),
        "the unwind ran the removal: {captured:?}"
    );
}

fn sample_session() -> SessionInfo {
    SessionInfo {
        session_id: "sess-1".to_string(),
        cwd: PathBuf::from("/tmp/proj"),
        capabilities: serde_json::json!({
            "piSessionId": "sess-1",
            "loadSession": true,
            "promptCapabilities": { "image": true, "audio": false, "embeddedContext": false },
        }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    }
}

#[test]
fn records_sessions_and_messages_with_upsert_semantics() {
    let (_dir, path) = temp_db("upsert-semantics");
    let db = Db::open(&path).expect("db should open");

    let session = sample_session();
    db.record_session(&session)
        .expect("record_session should succeed");

    // Two agent-text chunks sharing one message_key: the second record
    // carries the ACCUMULATED text and must upsert the first row, not
    // insert a duplicate.
    db.record_message("sess-1", "agent-text", Some("m1"), r#"{"text":"hello"}"#)
        .expect("record_message should succeed");
    db.record_message(
        "sess-1",
        "agent-text",
        Some("m1"),
        r#"{"text":"hello world"}"#,
    )
    .expect("record_message should succeed");
    // One tool-call message, keyed by its tool call id.
    db.record_message(
        "sess-1",
        "tool-call",
        Some("tc1"),
        r#"{"toolCallId":"tc1","title":"run a tool","status":"completed"}"#,
    )
    .expect("record_message should succeed");

    // --- list_sessions ---
    let sessions = db
        .list_sessions(true)
        .expect("list_sessions should succeed");
    assert_eq!(sessions.len(), 1, "exactly one session should be stored");
    assert_eq!(sessions[0].id, "sess-1");
    assert_eq!(sessions[0].cwd, "/tmp/proj");
    assert!(sessions[0].capabilities_json.starts_with("{"));

    // --- messages_for ---
    let messages = db
        .messages_for("sess-1")
        .expect("messages_for should succeed");
    assert_eq!(
        messages.len(),
        2,
        "exactly one agent-text row (upserted) plus one tool-call row; got {:?}",
        messages.iter().map(|m| m.kind.as_str()).collect::<Vec<_>>()
    );

    let agent_text = messages
        .iter()
        .find(|m| m.kind == "agent-text")
        .expect("an agent-text row should exist");
    assert_eq!(agent_text.message_key.as_deref(), Some("m1"));
    let payload: serde_json::Value =
        serde_json::from_str(&agent_text.payload_json).expect("payload should be JSON");
    assert_eq!(
        payload["text"], "hello world",
        "the upserted row must hold the accumulated text"
    );

    let tool_call = messages
        .iter()
        .find(|m| m.kind == "tool-call")
        .expect("a tool-call row should exist");
    assert_eq!(tool_call.message_key.as_deref(), Some("tc1"));

    // --- cascade delete ---
    db.delete_session("sess-1")
        .expect("delete_session should succeed");
    assert!(
        db.list_sessions(true)
            .expect("list_sessions should succeed")
            .is_empty(),
        "the session should be gone after delete"
    );
    assert!(
        db.messages_for("sess-1")
            .expect("messages_for should succeed")
            .is_empty(),
        "messages must be removed with their session (ON DELETE CASCADE)"
    );
}

/// (finding 10) `native_messages` must NOT be orphaned on session delete:
/// deleting a session removes its native transcript (the `ON DELETE
/// CASCADE` foreign key — the `messages` cascade implies `PRAGMA
/// foreign_keys` is on), while an unrelated session's rows survive.
#[test]
fn delete_session_cascades_native_messages() {
    let (_dir, path) = temp_db("cascade");
    let db = Db::open(&path).expect("db should open");

    let session = sample_session(); // sess-1
    db.record_session(&session).expect("record_session sess-1");
    let other = SessionInfo {
        session_id: "sess-2".to_string(),
        ..session.clone()
    };
    db.record_session(&other).expect("record_session sess-2");

    // Transcript rows for BOTH sessions.
    db.insert_native_message("sess-1", 0, "user", r#"{"role":"user"}"#)
        .expect("insert native row 1");
    db.insert_native_message("sess-1", 1, "assistant", r#"{"role":"assistant"}"#)
        .expect("insert native row 2");
    db.insert_native_message("sess-2", 0, "user", r#"{"role":"user"}"#)
        .expect("insert native row 3");

    db.delete_session("sess-1")
        .expect("delete_session should succeed");
    assert!(
        db.load_native_messages("sess-1")
            .expect("load_native_messages sess-1")
            .is_empty(),
        "the deleted session's native_messages rows are gone (cascade)"
    );
    assert_eq!(
        db.load_native_messages("sess-2")
            .expect("load_native_messages sess-2")
            .len(),
        1,
        "an unrelated session's native_messages rows survive"
    );
}

/// (finding 10) Pre-existing databases: a `native_messages` table that
/// predates the foreign key (no `REFERENCES`) must be migrated by
/// `Db::open` — the table is recreated WITH the `ON DELETE CASCADE` FK,
/// the pre-existing rows survive, and a session delete cascades.
#[test]
fn native_messages_fk_migrated_on_preexisting_databases() {
    let base =
        archimedes_lib::test_support::ScratchDir::in_env_temp("archimedes-native-mig-", "scratch");
    let path = base.join("archimedes.db");
    // A pre-migration database: the OLD `native_messages` (no FK) with a
    // row, plus a session row for it.
    {
        let conn = rusqlite::Connection::open(&path).expect("raw open");
        conn.execute_batch(
            "CREATE TABLE sessions (
                id TEXT PRIMARY KEY,
                agent_id TEXT NOT NULL,
                cwd TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                title TEXT,
                capabilities_json TEXT NOT NULL
            );
            CREATE TABLE native_messages (
                session_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                role TEXT NOT NULL,
                content_json TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE(session_id, seq)
            );",
        )
        .expect("old-schema tables");
        conn.execute(
            "INSERT INTO sessions (id, agent_id, cwd, created_at, capabilities_json)
             VALUES ('sess-1', 'archimedes', '/tmp', 1, '{}');",
            [],
        )
        .expect("session row");
        conn.execute(
            "INSERT INTO native_messages (session_id, seq, role, content_json, created_at)
             VALUES ('sess-1', 0, 'user', '{}', 1);",
            [],
        )
        .expect("native row");
    }
    let db = Db::open(&path).expect("Db::open should migrate the native_messages table");
    assert_eq!(
        db.load_native_messages("sess-1")
            .expect("load_native_messages")
            .len(),
        1,
        "the pre-existing row survives the migration"
    );
    // The migrated table cascades.
    db.delete_session("sess-1").expect("delete_session");
    assert!(
        db.load_native_messages("sess-1")
            .expect("load_native_messages after delete")
            .is_empty(),
        "the migrated table cascades on session delete"
    );

    // A re-open: the migration is idempotent (the pre-check sees the FK
    // and skips the recreation) and the data is untouched.
    let db2 = Db::open(&path).expect("db should reopen (idempotent migration)");
    assert!(db2
        .load_native_messages("sess-1")
        .expect("load_native_messages reopen")
        .is_empty());
}

/// The `replace_native_messages` rewrite (the `run_compaction` seam):
/// the old rows are replaced by the new ones ATOMICALLY — a single
/// transaction (clear + reinsert), so a crash mid-rewrite never leaves
/// an empty / partial transcript.
#[test]
fn replace_native_messages_replaces_the_transcript() {
    let (_dir, path) = temp_db("replace-native");
    let db = Db::open(&path).expect("db should open");
    db.record_session(&sample_session())
        .expect("record_session");
    // Three rows, then a 2-row replacement.
    db.insert_native_message("sess-1", 0, "user", r#"{"a":1}"#)
        .expect("insert 0");
    db.insert_native_message("sess-1", 1, "assistant", r#"{"a":2}"#)
        .expect("insert 1");
    db.insert_native_message("sess-1", 2, "tool", r#"{"a":3}"#)
        .expect("insert 2");
    db.replace_native_messages(
        "sess-1",
        &[
            (0, "system".to_string(), r#"{"a":"summary"}"#.to_string()),
            (1, "user".to_string(), r#"{"a":100}"#.to_string()),
        ],
    )
    .expect("replace_native_messages");
    let rows = db
        .load_native_messages("sess-1")
        .expect("load_native_messages");
    assert_eq!(
        rows.len(),
        2,
        "the old 3-row transcript is replaced by the new 2"
    );
    assert_eq!(rows[0], r#"{"a":"summary"}"#);
    assert_eq!(rows[1], r#"{"a":100}"#);
}

#[test]
fn reopens_an_existing_database() {
    let (_dir, path) = temp_db("reopen");
    {
        let db = Db::open(&path).expect("db should open");
        let session = sample_session();
        db.record_session(&session)
            .expect("record_session should succeed");
        db.record_message("sess-1", "user", None, r#"{"text":"hi"}"#)
            .expect("record_message should succeed");
    }
    // A second open (simulating an app restart) must see the same data.
    let db = Db::open(&path).expect("db should reopen");
    assert_eq!(db.list_sessions(true).expect("list_sessions").len(), 1);
    assert_eq!(db.messages_for("sess-1").expect("messages_for").len(), 1);
}

#[test]
fn spaces_upsert_find_delete() {
    let (_dir, path) = temp_db("spaces-crud");
    let db = Db::open(&path).expect("db should open");

    assert!(
        db.list_spaces().expect("list_spaces").is_empty(),
        "a fresh db has no spaces"
    );

    db.upsert_space("/tmp/pa", false)
        .expect("upsert_space /tmp/pa");
    db.upsert_space("/tmp/pb", false)
        .expect("upsert_space /tmp/pb");

    let spaces = db.list_spaces().expect("list_spaces");
    assert_eq!(spaces.len(), 2, "exactly two spaces should be stored");
    let pa = spaces
        .iter()
        .find(|s| s.path == "/tmp/pa")
        .expect("a /tmp/pa row should exist");
    assert!(pa.created_at <= pa.last_opened_at);

    assert_eq!(
        db.find_space("/tmp/pa").expect("find_space /tmp/pa"),
        Some("/tmp/pa".to_string())
    );
    assert_eq!(db.find_space("/nope").expect("find_space /nope"), None);

    db.delete_space("/tmp/pb").expect("delete_space /tmp/pb");
    let spaces = db.list_spaces().expect("list_spaces");
    assert_eq!(spaces.len(), 1, "deleting a space leaves the other");
    assert_eq!(spaces[0].path, "/tmp/pa");
    let pa_before = spaces[0].clone();
    // Load-bearing, not decoration: `Db::upsert_space` stamps `created_at` from
    // `now_ms()`, which has millisecond resolution, so without a real gap the
    // recreated row can tie `pa_before.created_at` and the `>` below fails
    // intermittently. A gap is the honest tool — `tests/storage.rs` cannot reach
    // `Db::conn` and must not gain a test-only clock hook for this.
    std::thread::sleep(std::time::Duration::from_millis(5));
    db.upsert_space("/tmp/pb", false)
        .expect("upsert_space /tmp/pb again");
    let spaces = db.list_spaces().expect("list_spaces");
    assert_eq!(
        spaces.len(),
        2,
        "a re-upsert of a deleted space brings it back"
    );
    // Reached by lookup, NOT by index: a recreated row joins at the bottom, so
    // its position in the list is not stable (ADR 0075).
    let pb = spaces
        .iter()
        .find(|s| s.path == "/tmp/pb")
        .expect("a /tmp/pb row should exist");
    assert!(
        pb.created_at > pa_before.created_at,
        "a recreated space gets a fresh created_at"
    );
}

/// The ordering half of the old `spaces_upsert_find_delete_and_order`, asserted
/// through the PUBLIC surface only (`tests/storage.rs` cannot reach `db.conn`,
/// which is why the raw-SQL halves live in `db.rs`'s own tests): a re-touch
/// keeps a row exactly where it is and a new row joins at the END of the list
/// (ADR 0075 — `docs/decisions/0075-list-position-is-not-evidence.md`).
#[test]
fn space_retouch_keeps_its_position_and_new_rows_join_last() {
    let (_dir, path) = temp_db("retouch");
    let db = Db::open(&path).expect("db should open");

    // The paths are upserted in a NON-alphabetical order, so a list that fell
    // back to `path ASC` on tied numbers could not satisfy these assertions.
    for p in ["/tmp/pz", "/tmp/pm", "/tmp/pa"] {
        db.upsert_space(p, false).expect("upsert_space");
    }
    let paths = |db: &Db| -> Vec<String> {
        db.list_spaces()
            .expect("list_spaces")
            .into_iter()
            .map(|s| s.path)
            .collect()
    };
    assert_eq!(
        paths(&db),
        vec!["/tmp/pz", "/tmp/pm", "/tmp/pa"],
        "rows come back in the order they joined, not by recency or name"
    );

    db.upsert_space("/tmp/pz", false)
        .expect("re-touch the first row");
    assert_eq!(
        paths(&db),
        vec!["/tmp/pz", "/tmp/pm", "/tmp/pa"],
        "a re-touch (a click, a resume) never moves a row"
    );

    db.upsert_space("/tmp/pd", false).expect("upsert a new row");
    assert_eq!(
        paths(&db),
        vec!["/tmp/pz", "/tmp/pm", "/tmp/pa", "/tmp/pd"],
        "a NEW row joins at the bottom, whatever its timestamp or name"
    );
}

#[test]
fn open_backfills_space_rows_from_existing_sessions() {
    let base =
        archimedes_lib::test_support::ScratchDir::in_env_temp("archimedes-spaces-bk-", "scratch");
    let cwd_a = base.join("cwd_a");
    let cwd_b = base.join("cwd_b");
    // These MUST exist for the backfill's canonicalization.
    std::fs::create_dir_all(&cwd_a).expect("cwd_a dir");
    std::fs::create_dir_all(&cwd_b).expect("cwd_b dir");
    // A folder that is NEVER created: the backfill must skip it without failing.
    let gone = base.join(format!("gone-{}", uuid::Uuid::new_v4()));
    let db_path = base.join("archimedes.db");

    // Build a genuine pre-`spaces` database (has `sessions`, no `spaces` table)
    // so the one-time `sessions.cwd` backfill runs on first `Db::open`.
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw sqlite open");
        conn.execute_batch(
            "CREATE TABLE sessions (
                id TEXT PRIMARY KEY,
                cwd TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                title TEXT,
                capabilities_json TEXT NOT NULL
            );",
        )
        .expect("create legacy sessions table");
        // Two sessions in cwd_a (the `SELECT DISTINCT` must collapse them), one in
        // cwd_b (an existing folder), and one in the never-created `gone` folder.
        for (id, cwd) in [
            ("sess-a1", &cwd_a),
            ("sess-a2", &cwd_a),
            ("sess-b1", &cwd_b),
            ("sess-g1", &gone),
        ] {
            conn.execute(
                "INSERT INTO sessions (id, cwd, created_at, title, capabilities_json) \
                 VALUES (?1, ?2, 1, NULL, '{}')",
                rusqlite::params![id, cwd.display().to_string()],
            )
            .expect("insert legacy session");
        }
    }

    let db2 = Db::open(&db_path).expect("db should open and backfill spaces");
    let spaces = db2.list_spaces().expect("list_spaces");
    assert_eq!(
        spaces.len(),
        2,
        "the backfill creates rows for the canonical existing cwds only; got {spaces:?}"
    );
    let canonical_a = std::fs::canonicalize(&cwd_a).expect("canonical cwd_a");
    let canonical_b = std::fs::canonicalize(&cwd_b).expect("canonical cwd_b");
    let paths: Vec<String> = spaces.iter().map(|s| s.path.clone()).collect();
    assert!(
        paths.contains(&canonical_a.display().to_string()),
        "a row for the canonical cwd_a"
    );
    assert!(
        paths.contains(&canonical_b.display().to_string()),
        "a row for the canonical cwd_b"
    );
    // The vanished folder: no row, and it did not fail `Db::open`.
    assert_eq!(
        db2.find_space(gone.display().to_string().as_str())
            .expect("find_space gone"),
        None
    );
    assert_eq!(
        db2.find_space(canonical_a.display().to_string().as_str())
            .expect("find_space a"),
        Some(canonical_a.display().to_string())
    );

    // A third open: the backfill is idempotent (DO NOTHING) — same rows,
    // timestamps unchanged (a backfill must never refresh recency).
    let before: Vec<(String, i64, i64)> = spaces
        .iter()
        .map(|s| (s.path.clone(), s.created_at, s.last_opened_at))
        .collect();
    let db3 = Db::open(&db_path).expect("db should reopen again");
    let spaces3 = db3.list_spaces().expect("list_spaces");
    let after: Vec<(String, i64, i64)> = spaces3
        .iter()
        .map(|s| (s.path.clone(), s.created_at, s.last_opened_at))
        .collect();
    assert_eq!(
        before, after,
        "the backfill must not refresh last_opened_at or created_at"
    );

    // Closing a space (`delete_space`) must NOT be undone by a subsequent open.
    db3.delete_space(&canonical_a.display().to_string())
        .expect("delete canonical_a");
    drop(db3);
    drop(db2);
    let db4 = Db::open(&db_path).expect("db should reopen after delete_space");
    let spaces4: Vec<String> = db4
        .list_spaces()
        .expect("list_spaces")
        .into_iter()
        .map(|s| s.path)
        .collect();
    assert_eq!(
        spaces4,
        vec![canonical_b.display().to_string()],
        "a closed space must stay closed across restarts"
    );
}

#[test]
fn spaces_trusted_column_fresh_and_migrated() {
    // (a) Fresh database: the column exists from SCHEMA. The dir is created
    // FIRST so `space_trusted`'s canonicalize succeeds and the assertion
    // actually exercises the fresh-DB default (a missing dir makes
    // canonicalize fail → fail-closed `Ok(false)` regardless of the default).
    let dir = archimedes_lib::test_support::ScratchDir::in_env_temp(
        "archimedes-trusted-fresh-",
        "scratch",
    );
    let p = std::fs::canonicalize(&dir)
        .expect("canonical fresh dir")
        .display()
        .to_string();
    let (_fresh_dir, fresh) = temp_db("fresh-db");
    let db = Db::open(&fresh).expect("db should open");
    db.upsert_space(&p, false).expect("upsert_space");
    assert!(
        !db.space_trusted(Path::new(&p)).expect("space_trusted"),
        "a just-upserted space is untrusted by default"
    );
    let spaces = db.list_spaces().expect("list_spaces");
    assert_eq!(spaces.len(), 1);
    assert!(!spaces[0].trusted, "fresh row defaults to untrusted");

    // (b) Pre-migration database: a `spaces` table with the OLD 3-column
    // schema, then `Db::open` must `ALTER TABLE` it into shape.
    let base =
        archimedes_lib::test_support::ScratchDir::in_env_temp("archimedes-spaces-mig-", "scratch");
    let cwd = base.join("proj");
    std::fs::create_dir_all(&cwd).expect("proj dir");
    let p = std::fs::canonicalize(&cwd)
        .expect("canonical proj")
        .display()
        .to_string();
    let db_path = base.join("archimedes.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("raw open");
        conn.execute_batch(
            "CREATE TABLE spaces (
                path TEXT PRIMARY KEY,
                created_at INTEGER NOT NULL,
                last_opened_at INTEGER NOT NULL
            );",
        )
        .expect("old-schema table");
        conn.execute(
            "INSERT INTO spaces (path, created_at, last_opened_at) VALUES (?1, 1, 1);",
            rusqlite::params![p],
        )
        .expect("old-schema row");
    }
    let db2 = Db::open(&db_path).expect("Db::open should migrate the old table");
    let spaces = db2.list_spaces().expect("list_spaces");
    assert_eq!(
        spaces.len(),
        1,
        "the pre-existing row survives the migration"
    );
    assert!(
        !spaces[0].trusted,
        "the migrated row reads trusted = false (default 0)"
    );
    assert!(
        !db2.space_trusted(Path::new(&p)).expect("space_trusted"),
        "the migrated row is untrusted by default"
    );

    // (c) A third open: the migration is idempotent (the pre-check sees the
    // `trusted` column and skips the ALTER entirely) and the data is untouched.
    let db3 = Db::open(&db_path).expect("db should reopen (idempotent migration)");
    let spaces3 = db3.list_spaces().expect("list_spaces");
    assert_eq!(spaces3.len(), 1);
    assert!(!spaces3[0].trusted);
}

#[test]
fn set_space_trusted_updates_and_flag_reads() {
    let (_db_dir, path) = temp_db("trusted-t");
    let db = Db::open(&path).expect("db should open");
    let dir =
        archimedes_lib::test_support::ScratchDir::in_env_temp("archimedes-trusted-t-", "scratch");
    let p = std::fs::canonicalize(&dir)
        .expect("canonical dir")
        .display()
        .to_string();

    db.upsert_space(&p, false).expect("upsert_space");
    assert!(
        db.set_space_trusted(&p, true)
            .expect("set_space_trusted true"),
        "set reports true when a row matched"
    );
    assert!(
        db.space_trusted(Path::new(&p)).expect("space_trusted"),
        "the flag reads back true after set"
    );
    let spaces = db.list_spaces().expect("list_spaces");
    assert!(spaces[0].trusted, "list_spaces reflects the flag");

    assert!(
        db.set_space_trusted(&p, false)
            .expect("set_space_trusted false"),
        "clearing also matches the row"
    );
    assert!(!db.space_trusted(Path::new(&p)).expect("space_trusted"));
    assert!(!db.list_spaces().expect("list_spaces")[0].trusted);

    // No-op for a missing row: no error, but the bool says nothing matched
    // (a silent 0-row UPDATE is diagnosable, not invisible).
    assert!(
        !db.set_space_trusted("/no/such/row", true)
            .expect("set on a missing row is a no-op"),
        "a missing row updates nothing (false, not an error)"
    );
}

#[test]
fn space_trusted_fail_closed() {
    let (_dir, path) = temp_db("fail-closed");
    let db = Db::open(&path).expect("db should open");
    // No row for the path: fail-closed, not an error.
    assert!(
        !db.space_trusted(Path::new("/tmp/never-upserted-anywhere"))
            .expect("space_trusted must not error on a missing row"),
        "a missing row is untrusted (fail-closed)"
    );
    // Canonicalize failure: fail-closed, not an error.
    let gone = missing_db_path();
    assert!(
        !db.space_trusted(&gone)
            .expect("space_trusted must not error on a canonicalize failure"),
        "a canonicalize failure is untrusted (fail-closed)"
    );
}

/// The `spaces` table has ONE key form (ADR 0010: the canonical path), shared
/// by `upsert_space`, `set_space_trusted` and `space_trusted` — a write and a
/// read through a non-canonical form (here: a symlink) must agree on the row.
#[cfg(unix)]
#[test]
fn space_methods_agree_on_the_canonical_key() {
    let base =
        archimedes_lib::test_support::ScratchDir::in_env_temp("archimedes-canonical-", "scratch");
    let real = base.join("real");
    std::fs::create_dir_all(&real).expect("real dir");
    let link = base.join("link");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");
    let db_path = base.join("archimedes.db");
    let db = Db::open(&db_path).expect("db should open");

    // A write via the symlink path keys the row by the CANONICAL path —
    // never by the raw (non-canonical) string.
    db.upsert_space(&link.display().to_string(), false)
        .expect("upsert via symlink");
    let canonical = std::fs::canonicalize(&real).expect("canonical");
    let cp = canonical.display().to_string();
    assert!(
        db.find_space(&cp).expect("find canonical").is_some(),
        "the row is keyed by the canonical path"
    );
    assert!(
        db.find_space(&link.display().to_string())
            .expect("find symlink")
            .is_none(),
        "no row under the raw (non-canonical) key"
    );

    // A trust write via the symlink path hits the canonical row, and a read
    // via EITHER form sees the flag (they share the one key form).
    assert!(
        db.set_space_trusted(&link.display().to_string(), true)
            .expect("set via symlink"),
        "set matches the canonical row"
    );
    assert!(db.space_trusted(&link).expect("read via symlink"));
    assert!(db.space_trusted(&canonical).expect("read via canonical"));

    // A write for a path with no row: Ok(false) (diagnosable), not an error.
    let gone = base.join("never-existed");
    assert!(
        !db.set_space_trusted(&gone.display().to_string(), true)
            .expect("set on a missing row is not an error"),
        "a missing row updates nothing"
    );
}

/// INVARIANT (issue #44, `docs/roadmap/readable-ipc-errors.md` Task 4): for
/// one folder, the `sessions.cwd` string and the `spaces.path` string are
/// THE SAME STRING — byte-identical.
///
/// Why it matters: **every Space↔session join in the frontend is a raw string
/// equality between exactly these two values** — the `cwd === …path` predicate
/// at `src/store/sessions.ts:466`/`:502`/`:560`/`:565`/`:921`/`:966`/`:1249`,
/// plus `src/components/SpaceTabs.tsx:106` (the tab-close "how many are open"
/// gate) and `:162` (the per-tab count) and `src/components/SpacesList.tsx:74`
/// (reached with `session.cwd` from `:204`/`:758`); `sessions.ts:1038` gates
/// `startSessionInActiveSpace` on the same equality and `addSpace(info.cwd)`
/// (`sessions.ts:1053`, `NewSpaceDialog.tsx:93`) mints the Space tab from it,
/// while `delete_space`/`find_space` take the frontend's string raw. And
/// `agent/worker/manager.rs:768` compares `StartEnv.cwd` to a Space path the
/// frontend supplied. So **any change to how either side is stringified must
/// be applied to BOTH in the same change** — normalizing one side alone (the
/// tempting one being a `\\?\` strip, the prefix `std::fs::canonicalize` ADDS
/// to every Windows path) turns those equalities into silent misses: a session
/// rendering in no Space group, a second tab for one folder, and a mid-session
/// trust flip delivering to zero Workers. (Line numbers drift; grep
/// `cwd ===` to re-find them.)
///
/// The two writers are deliberately different in shape, which is what makes
/// the equality worth pinning: `record_session` stores the RAW
/// `info.cwd.display()` (`Db::record_session` in `src/storage/db/sessions.rs` —
/// no canonicalization at all) while `upsert_space` stores `space_key()`'s
/// RE-CANONICALIZED value (`Db::upsert_space` in `src/storage/db/spaces.rs`
/// calling `space_key` in `src/storage/db/seams.rs`). They agree today only
/// because production hands
/// both an already-canonicalized cwd (`agent/session/mod.rs:1133` start,
/// `:1156` resume).
///
/// ⚠ The `canonicalize` below is NOT hygiene, it is the invariant's
/// precondition: on macOS the temp dir sits under the `/var` →
/// `/private/var` symlink and on Windows `canonicalize` adds the verbatim
/// prefix, so a RAW fixture path would diverge (session side raw, space side
/// canonical) on two of three platforms for reasons that have nothing to do
/// with the coupling under test. `open_backfills_space_rows_from_existing_sessions`
/// canonicalizes for the same reason.
#[test]
fn the_session_cwd_string_and_the_space_path_key_are_the_same_string() {
    let base = archimedes_lib::test_support::ScratchDir::in_env_temp(
        "archimedes-cwd-coupling-",
        "scratch",
    );
    std::fs::create_dir_all(base.join("space")).expect("space dir");
    let db_path = base.join("archimedes.db");

    // Production's precondition: the cwd is canonicalized before it reaches
    // either writer. Build the `SessionInfo` from the canonical form.
    let dir = std::fs::canonicalize(base.join("space")).expect("canonical");

    let info = SessionInfo {
        session_id: "sess-cwd-coupling".to_string(),
        cwd: dir.clone(),
        capabilities: serde_json::json!({
            "piSessionId": "sess-cwd-coupling",
            "loadSession": true,
            "promptCapabilities": { "image": true, "audio": false, "embeddedContext": false },
        }),
        config_options: None,
        archived: false,
        title: None,
        context_usage: None,
        cost_usd: None,
        is_subagent: false,
    };

    let db = Db::open(&db_path).expect("db should open");
    // The ONLY writer of `sessions.cwd` (a start/resume always records).
    db.record_session(&info)
        .expect("record_session should succeed");
    // EXACTLY what `agent/session/mod.rs:760` passes for the same session —
    // the only caller shape that exercises `upsert_space`'s re-canonicalization.
    db.upsert_space(&info.cwd.display().to_string(), false)
        .expect("upsert_space should succeed");

    // Both sides are read back OUT OF THE DATABASE. Deliberately not via
    // `space_key` on both sides (it is private, and calling it twice would
    // make this assertion tautological) and not against a hand-written string.
    let session_cwd = db
        .session("sess-cwd-coupling")
        .expect("session lookup")
        .expect("the session row exists")
        .cwd;
    let spaces = db.list_spaces().expect("list_spaces");
    assert_eq!(spaces.len(), 1, "one folder, one space row; got {spaces:?}");
    let space_path = spaces[0].path.clone();

    assert_eq!(
        session_cwd, space_path,
        "the frontend joins Spaces to sessions by `session.cwd === space.path` \
         (and `worker/manager.rs:768` compares `StartEnv.cwd` to the Space path), \
         so the two stringifiers must keep producing one identical string: a \
         change to either side (e.g. stripping the Windows verbatim prefix) has \
         to be applied to BOTH in the same change"
    );
}

// ── A1 — the Task board, through the PUBLIC API only (spec §2, ADR 0090) ───
//
// This file cannot reach `db.conn`, and that is the point: everything below is
// what a caller outside `storage` can actually do, which is exactly the surface
// `commands/tasks.rs` and the board sit on.

/// The seed → create → read round trip, from a database file that has never
/// seen a board.
///
/// The board is created by READING it (spec §2's lazy seed), so the first
/// assertion is the one a user makes: open a Space's board, get five defaults plus
/// ADR 0124's Archive fixture, and a new card lands in the first one with the label
/// `#1`.
#[test]
fn stages_and_tasks_seed_and_list_stepwise_from_a_fresh_db() {
    let (_dir, path) = temp_db("task-board-seed");
    let db = Db::open(&path).expect("db should open");
    let space = "/board-integration/seed";

    let board = db.get_board(space).expect("get_board seeds the defaults");
    let slugs: Vec<&str> = board.iter().map(|c| c.stage.slug.as_str()).collect();
    assert_eq!(
        slugs,
        vec!["backlog", "research", "approved", "doing", "done", "archive"],
        "reading a Space's board is what creates its five columns and its Archive fixture"
    );

    let task = db
        .create_task(space, "first card", Some("the body"), None)
        .expect("create_task");
    assert_eq!(
        task.number, 1,
        "the first card of a Space is `#1` (ADR 0090)"
    );
    assert_eq!(
        task.stage_slug, "backlog",
        "and it lands in the first column"
    );
    assert!(task.id.starts_with("tsk_"), "the key shape is {}", task.id);

    let after = db.get_board(space).expect("get_board again");
    assert_eq!(after.len(), 6, "the second read does not re-seed");
    assert_eq!(
        after[0]
            .tasks
            .iter()
            .map(|t| t.task.title.as_str())
            .collect::<Vec<_>>(),
        vec!["first card"],
        "the card is in the backlog column on the way back out"
    );
    assert_eq!(
        db.list_tasks(space).expect("list_tasks").len(),
        1,
        "the flat read agrees"
    );

    // The move verb, and the `get_task` read by GLOBAL id.
    let moved = db
        .move_task(
            space,
            &task.id,
            "doing",
            archimedes_lib::storage::MoveAuthor::Person,
        )
        .expect("move_task to a seeded stage");
    assert_eq!(moved.on_enter, "none", "a default stage boosts nothing");
    assert_eq!(
        db.get_task(&task.id)
            .expect("get_task")
            .expect("the card exists")
            .stage_slug,
        "doing",
        "the write reached the row a global-id read sees"
    );
}

/// (ADR 0090's `done-when`) closing a Space tab and re-opening it keeps the
/// stage rows, the cards, AND the Session links.
///
/// The unit-level twin of this test asserts the same thing with raw SQL
/// available; this one is the version that matters for shipping, because it
/// proves no PUBLIC method re-creates or re-keys anything on the far side of a
/// `delete_space`. `delete_space` is what the frontend's "forget this space"
/// calls, so this is the exact user action the ADR was written about.
#[test]
fn task_board_survives_delete_space_through_the_public_api() {
    let (_dir, path) = temp_db("task-board-orphan");
    let db = Db::open(&path).expect("db should open");
    let space = "/board-integration/orphan";

    db.upsert_space(space, false).expect("upsert_space");
    db.get_board(space).expect("seed the columns");
    let task = db
        .create_task(space, "outlive the tab", None, None)
        .expect("create_task");
    // The Session the link points at must EXIST: `task_sessions.session_id`
    // carries `REFERENCES sessions(id) ON DELETE CASCADE` and `Db::open` turns
    // the `foreign_keys` pragma on, so a dangling link is rejected at the
    // statement. Production satisfies this the same way — the Session is
    // recorded before it is linked to a card.
    let mut linked = sample_session();
    linked.session_id = "sess-orphan".to_string();
    db.record_session(&linked).expect("record_session");
    db.link_session(&task.id, "sess-orphan", None)
        .expect("link_session");

    // The tab close.
    db.delete_space(space).expect("delete_space");
    assert!(
        db.find_space(space).expect("find_space").is_none(),
        "the Space row is gone — that is what a tab close does"
    );

    // ...and the board is untouched: no cascade, no re-key, no re-seed.
    let board = db
        .get_board(space)
        .expect("the board survives its Space's tab close");
    assert_eq!(board.len(), 6, "the six columns are still there");
    let cards: Vec<&str> = board
        .iter()
        .flat_map(|column| column.tasks.iter())
        .map(|card| card.task.id.as_str())
        .collect();
    assert_eq!(cards, vec![task.id.as_str()], "the card is still there");
    assert_eq!(
        db.task_sessions(&task.id)
            .expect("task_sessions")
            .iter()
            .map(|row| row.session_id.as_str())
            .collect::<Vec<_>>(),
        vec!["sess-orphan"],
        "and so is the link to its Session"
    );

    // Re-opening the folder makes it an ordinary board again — the ADR's
    // Detached-task → back-to-normal path, with no number collision.
    db.upsert_space(space, false).expect("re-open the Space");
    let next = db
        .create_task(space, "after re-opening", None, None)
        .expect("create_task after re-opening");
    assert_eq!(
        next.number, 2,
        "the per-Space counter survived the tab close — the re-opened Space \
         continues at `#2` rather than restarting at `#1` and re-pointing `T1`"
    );
}
