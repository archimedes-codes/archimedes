//! Workflows v2 record-identity and envelope coverage for Lever sync.

use crate::lever::crypto;
use crate::lever::ids;
use crate::lever::schema::RecordKind;
use crate::lever::sync::seal::{open_payload, CorpusRow};
use crate::storage::Db;

#[test]
fn workflow_rows_use_empty_subjects_and_session_ids() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
    let space = "/board-space/lever-workflows-v2-seal-fixture";
    db.upsert_space(space, true).expect("upsert_space");
    db.create_stage(space, "triage", "Triage", None)
        .expect("a stage writes");
    let action = db
        .create_workflow_action(space, "sequence", Some("Then"), "{}", None)
        .expect("an action writes");
    let edge = db
        .upsert_workflow_edge(
            space, None, "stage", "triage", "out", "action", &action.id, false, None, "new", None,
        )
        .expect("an edge writes");
    let action_cells = db
        .workflow_actions_page_for_sync(None, 10)
        .expect("workflow_actions_page_for_sync")
        .into_iter()
        .find(|(id, _)| id == &action.id)
        .expect("the action is in the page")
        .1;
    let edge_cells = db
        .workflow_edges_page_for_sync(None, 10)
        .expect("workflow_edges_page_for_sync")
        .into_iter()
        .find(|(id, _)| id == &edge.id)
        .expect("the edge is in the page")
        .1;

    for (kind, id, cells) in [
        (RecordKind::WorkflowAction, action.id, action_cells),
        (RecordKind::WorkflowEdge, edge.id, edge_cells),
    ] {
        let row = CorpusRow::of(kind, vec![id], cells);
        assert_eq!(row.subject().expect("the subject builds"), "");
        assert_eq!(row.envelope().expect("the envelope builds").session_id, "");
        assert_ne!(
            row.envelope().expect("the envelope builds").session_id,
            "user-workflows-v2"
        );
        let record_id = row.record_id().expect("the record id builds");
        let parts = ids::split_record_id(&record_id).expect("the record id splits");
        assert_eq!(parts.kind, kind);
        assert_eq!(parts.subject, "");
        assert_eq!(parts.components.len(), 1);
        assert_ne!(record_id, crypto::VAULT_AAD_MARKER);
        assert_ne!(
            crypto::build_record_aad("user-workflows-v2", &record_id),
            crypto::build_vault_aad("user-workflows-v2")
        );
        let key = [7u8; crate::lever::crypto::VAULT_KEY_SIZE];
        let blob = row.seal("user-workflows-v2", &key).expect("the row seals");
        let opened = open_payload("user-workflows-v2", &record_id, &key, &blob)
            .expect("the sealed row opens under its record id");
        assert_eq!(opened.kind, kind);
        assert_eq!(opened.row["space_path"].as_str(), Some(space));
    }
}

#[test]
fn workflow_tables_have_the_adr_record_identity_columns() {
    let dir = tempfile::TempDir::new().expect("a temp dir");
    let path = dir.path().join("t.db");
    let _db = Db::open(&path).expect("a fresh db opens");
    let probe = rusqlite::Connection::open(&path).expect("the database opens");
    for table in ["workflow_actions", "workflow_edges"] {
        let columns = probe
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .expect("the pragma prepares")
            .query_map([], |row| row.get::<_, String>(0))
            .expect("the pragma maps")
            .map(|row| row.expect("a column name"))
            .collect::<Vec<_>>();
        for name in ["id", "space_path"] {
            assert!(
                columns.iter().any(|column| column == name),
                "{table} must have the ADR record-identity column {name}"
            );
        }
    }
}
