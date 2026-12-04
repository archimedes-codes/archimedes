//! The outbox subject of `mail/db`'s test tree — the mirror child of
//! `db/outbox.rs` (ADR 0113: one `tests/` child per production child).
//!
//! Split out when the retry/dismissal cases landed. Behaviour is unchanged for the
//! two cases that moved with the file's new home; these are the queue-row lifecycle
//! assertions, which is what `outbox.rs` owns.

use super::*;

/// A failed row is the ONLY row a Retry can act on, so re-arming it in place is
/// what makes "one live row per draft" structural rather than a convention the UI
/// has to remember. A second `queued` row for the same draft is what turned Retry
/// into a duplicate-send button: each press minted a fresh row against the same
/// `draftEmailId`, and `submit_draft` creates a new `EmailSubmission` per call.
#[test]
fn outbox_retry_requeues_the_failed_row_in_place() {
    let db = MailDb::open_in_memory().expect("in-memory db");
    seed_account(&db, "acc_1");

    let mk = |id: &str| OutboxEntry {
        id: id.into(),
        account_id: "acc_1".into(),
        draft_email_id: "draft_1".into(),
        identity_id: "id_1".into(),
        subject: "Hello".into(),
        to_summary: "bob@example.com".into(),
        send_at_ms: 2000,
        status: OutboxStatus::Failed,
        attempts: 3,
        last_error: Some("503 unavailable".into()),
        created_at_ms: 1000,
    };
    db.enqueue_outbox(&mk("o1")).unwrap();

    assert!(db.requeue_failed_outbox_for_retry("o1", 9000).unwrap());

    let row = db.get_outbox_entry("o1").unwrap().unwrap();
    assert_eq!(row.status, OutboxStatus::Queued);
    assert_eq!(row.send_at_ms, 9000, "the retry opens a fresh undo window");
    assert_eq!(
        row.attempts, 0,
        "an explicit user retry gets a fresh attempt budget"
    );
    assert_eq!(row.last_error, None, "the row is pending again");

    // Only a `failed` row may be re-armed this way: a queued or sending row is
    // already in flight and re-arming it would reset another worker's state.
    assert!(!db.requeue_failed_outbox_for_retry("o1", 9500).unwrap());
    assert!(!db.requeue_failed_outbox_for_retry("missing", 9500).unwrap());
}

/// A `failed` row used to have NO retirement path at all — `cancel_outbox` was
/// `WHERE status = 'queued'` — so the warning could never be dismissed and survived
/// every restart with a live Retry button on it. Dismissing is the other half of the
/// fix: the user must be able to say "I know, forget it" without deleting the draft.
#[test]
fn outbox_dismissal_retires_a_failed_row_and_survives_a_reload() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("mail.db");
    {
        let db = MailDb::open(&path).expect("db");
        seed_account(&db, "acc_1");
        db.enqueue_outbox(&OutboxEntry {
            id: "o1".into(),
            account_id: "acc_1".into(),
            draft_email_id: "draft_1".into(),
            identity_id: "id_1".into(),
            subject: "Hello".into(),
            to_summary: "bob@example.com".into(),
            send_at_ms: 2000,
            status: OutboxStatus::Failed,
            attempts: 1,
            last_error: Some("503 unavailable".into()),
            created_at_ms: 1000,
        })
        .unwrap();
        assert_eq!(db.list_active_outbox(None).unwrap().len(), 1);

        assert!(
            db.cancel_outbox("o1").unwrap(),
            "a failed row is dismissible"
        );
        assert!(
            !db.cancel_outbox("o1").unwrap(),
            "and dismissing twice is a no-op"
        );
    }

    // RESTART-EQUIVALENT RELOAD: `list_active_outbox` selects
    // `status IN ('queued','sending','failed')`, so a row that is still `failed`
    // would come straight back with its Retry button.
    let reopened = MailDb::open(&path).expect("reopened db");
    assert!(
        reopened.list_active_outbox(None).unwrap().is_empty(),
        "a retired row must not come back after a restart"
    );
}
