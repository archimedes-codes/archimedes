//! Shared fixtures for the subject-split Replace test children.
//!
//! The fixtures live in their own child rather than being duplicated across the
//! subject modules. They use independent connections for reads so assertions observe
//! committed rows rather than transaction internals.

use crate::lever::schema::RecordKind;
use crate::storage::db::lever_replace::ReplaceRecord;
use crate::storage::db::*;

/// A custom Space, and NOT the repo's own path: `create_task` seeds a default stage
/// set for the Space it is given, so pointing a fixture at a real checkout would read
/// THAT Space's board and make the corpus a function of whoever ran the test.
pub(super) const SPACE: &str = "/home/tester/Coding/lever-replace";
pub(super) const LOCAL_SPACE: &str = "/home/tester/Coding/lever-replace-local";

pub(super) fn fresh() -> (crate::test_support::ScratchDir, Db) {
    let dir = crate::test_support::ScratchDir::in_env_temp("db-lever-replace-", "scratch");
    let db = Db::open(&dir.join("t.db")).expect("a fresh db opens");
    (dir, db)
}

/// One remote record as the replacement transaction consumes it: the record id, the
/// kind, the opened row's cells, and whether the payload says the row is gone.
pub(super) fn live(
    record_id: &str,
    kind: RecordKind,
    cells: Vec<(String, serde_json::Value)>,
) -> ReplaceRecord {
    ReplaceRecord {
        record_id: record_id.to_string(),
        kind,
        cells,
        deleted: false,
    }
}

pub(super) fn tombstone(record_id: &str, kind: RecordKind) -> ReplaceRecord {
    ReplaceRecord {
        record_id: record_id.to_string(),
        kind,
        cells: vec![],
        deleted: true,
    }
}

pub(super) fn task_cells(
    id: &str,
    space: &str,
    title: &str,
    stage: &str,
) -> Vec<(String, serde_json::Value)> {
    vec![
        ("id".to_string(), serde_json::json!(id)),
        ("space_path".to_string(), serde_json::json!(space)),
        ("number".to_string(), serde_json::json!(999)),
        ("title".to_string(), serde_json::json!(title)),
        ("body".to_string(), serde_json::Value::Null),
        ("spec_path".to_string(), serde_json::Value::Null),
        ("stage_slug".to_string(), serde_json::json!(stage)),
        ("sort_order".to_string(), serde_json::json!(888)),
        (
            "created_at".to_string(),
            serde_json::json!(1_700_000_000_000i64),
        ),
        (
            "updated_at".to_string(),
            serde_json::json!(1_800_000_000_000i64),
        ),
        ("tags".to_string(), serde_json::Value::Null),
    ]
}

pub(super) fn stage_cells(
    space: &str,
    slug: &str,
    label: &str,
) -> Vec<(String, serde_json::Value)> {
    vec![
        ("space_path".to_string(), serde_json::json!(space)),
        ("slug".to_string(), serde_json::json!(slug)),
        ("label".to_string(), serde_json::json!(label)),
        ("on_enter".to_string(), serde_json::json!("none")),
        ("on_enter_skill".to_string(), serde_json::Value::Null),
        ("next_slugs".to_string(), serde_json::Value::Null),
        ("auto".to_string(), serde_json::json!(0)),
        ("prompt_prefix".to_string(), serde_json::Value::Null),
        ("position_x".to_string(), serde_json::json!(1.5)),
        ("position_y".to_string(), serde_json::json!(2.5)),
        ("next_outcomes".to_string(), serde_json::Value::Null),
        ("graph_mirrored".to_string(), serde_json::json!(0)),
    ]
}

/// Read one column of one row through an independent connection.
pub(super) fn read_col(
    db: &Db,
    sql: &str,
    params: &[&dyn rusqlite::ToSql],
) -> Option<serde_json::Value> {
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    conn.query_row(sql, params, |row| {
        Ok(match row.get_ref(0).expect("a column") {
            rusqlite::types::ValueRef::Null => serde_json::Value::Null,
            rusqlite::types::ValueRef::Integer(n) => serde_json::json!(n),
            rusqlite::types::ValueRef::Real(r) => serde_json::json!(r),
            rusqlite::types::ValueRef::Text(t) => {
                serde_json::json!(String::from_utf8_lossy(t).into_owned())
            }
            rusqlite::types::ValueRef::Blob(_) => serde_json::Value::Null,
        })
    })
    .ok()
}

pub(super) fn count(db: &Db, table: &str) -> i64 {
    let conn = rusqlite::Connection::open(db.path()).expect("an independent connection");
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("a count")
}
