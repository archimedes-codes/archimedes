//! The Lever sync CURSOR's own subject child: the `lever_sync_state` table
//! (`db/lever_sync.rs`), named for its production sibling by ADR 0113's mirror rule
//! (the rule names the file, not the verb).
//!
//! This child holds exactly ONE assertion, and it is the half of the new-table claim
//! that is not already covered elsewhere: the table arrives from `SCHEMA` and
//! re-opening is a no-op on it. That is the `CREATE TABLE IF NOT EXISTS` claim
//! `db/mod.rs`'s note makes when it explains why a new table gets no `gate` entry —
//! `gate` is a factory for a COLUMN on an EXISTING table — so an untested
//! idempotence claim is the whole of that claim, and this test is it.
//!
//! ⚠ It does NOT re-assert the gate ban.
//! `the_three_task_tables_are_in_schema_and_have_no_gate_entry` in [`super::open`]
//! owns that ban and its instrument (`gated_columns_in_open_source` parses every
//! `gate(&mut conn, …)` call in `db/mod.rs`), and a second copy of a ban here would
//! be a pin that stays green while the real one rots. `lever_sync_state` is not in
//! that test's named list because its list is the set of tables its own #176 history
//! named; adding this table to it is `db/tests/open.rs`'s file to edit, and is
//! deliberately left to whoever owns that pin's census.

use crate::storage::db::*;

/// `lever_sync_state` exists after `Db::open`, starts EMPTY, and survives a second
/// `Db::open` on the same file with its row untouched — the idempotence the
/// `CREATE TABLE IF NOT EXISTS` batch claims and that a new table's absence of a
/// `gate` entry rests on.
#[test]
fn lever_sync_state_arrives_from_schema_and_a_re_open_leaves_it_untouched() {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-lever-sync-state-", "scratch");
    let path = dir.join("t.db");
    let db = Db::open(&path).expect("a fresh db opens");

    // A fresh open has NO cursor: the table exists and is empty, which is what
    // "the engine starts from version 0 and nothing else" means in storage terms.
    // Read through an INDEPENDENT connection (the `artifact_rows` precedent in
    // `support`): `Db` owns one private `Connection`, so a probe through the same
    // handle would ask `Db` what `Db` already believes rather than asking the file.
    let opened = rusqlite::Connection::open(&path).expect("an independent connection");
    let empties: i64 = opened
        .query_row("SELECT COUNT(*) FROM lever_sync_state", [], |row| {
            row.get(0)
        })
        .expect("COUNT over `lever_sync_state` — this fails to PREPARE if the table is missing");
    assert_eq!(
        empties, 0,
        "`lever_sync_state` exists and carries NO row on a fresh open"
    );
    let columns: i64 = opened
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('lever_sync_state')",
            [],
            |row| row.get(0),
        )
        .expect("pragma_table_info reads");
    assert_eq!(
        columns, 3,
        "`lever_sync_state` carries `user_key`, `version` and `updated_at` — a \
         different arity means the table in the file is not the one `SCHEMA` names"
    );
    drop(opened);

    // A seeded cursor, then a RE-OPEN. The re-open must neither drop the table nor
    // reset the cursor: `CREATE TABLE IF NOT EXISTS` sees the table, skips the
    // statement, and the row the engine wrote stays. This is the arm that reddens if
    // the table ever grows a `gate`-style backfill that rewrites rows, or if someone
    // replaces `IF NOT EXISTS` with a plain `CREATE TABLE`.
    db.set_lever_sync_state("user-a", 42, 1_700_000_000_000)
        .expect("set_lever_sync_state");
    drop(db);

    let reopened = Db::open(&path).expect("a re-open of the same file succeeds");
    let (version, updated_at) = reopened
        .lever_sync_state("user-a")
        .expect("lever_sync_state reads after a re-open")
        .expect("the cursor row survives the re-open");
    assert_eq!(version, 42, "the re-open did not reset the cursor");
    assert_eq!(
        updated_at, 1_700_000_000_000,
        "the re-open did not rewrite the stamp"
    );
}
