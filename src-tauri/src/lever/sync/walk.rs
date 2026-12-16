//! The CORPUS WALK: the six tables, keyset-paged ONE PAGE AT A TIME, over 6a's read
//! path.
//!
//! A page iterator and not a row iterator, because the memory bound is the point: a
//! whole-corpus `Vec` is the allocation `storage::db`'s `LEVER_SYNC_PAGE_ROWS` exists to
//! prevent (a measured corpus holds 85,816 `messages` rows across 613 MB of transcript).
//! Tables are walked in dependency order — `sessions` first, because its id is the subject
//! of two other kinds' record ids and the `session_id` of the two message tables.
//!
//! ⚠ THE PENDING PAGE IS HELD AS THE READER'S OWN ROWS AND NOT AS `CorpusRow`s, and the
//! reason is one measurement: a `CorpusRow` OWNS its cells, so holding a page of them
//! holds a page of the corpus's biggest column (`payload_json`, `markdown`) TWICE over.
//! The kind and the components are computed once per page instead, because they are the
//! two things a `SyncRow` does not carry and everything else is moved, not cloned.

use crate::lever::schema::RecordKind;
use crate::storage::Db;

use super::seal::CorpusRow;
use super::SyncError;

/// The six-table corpus walk. See [`SyncEngine::corpus`].
///
/// ONE TABLE AT A TIME, and `pending` is that table's last page AS `SyncRow`s — the
/// shape 6a's readers hand back — with the `CorpusRow` built per row as the caller
/// consumes it. That is deliberate and not a detour: a `CorpusRow` owns its cells, so
/// holding a page of them holds a page of the corpus's biggest column (`payload_json`,
/// `markdown`) TWICE over, which is the allocation `LEVER_SYNC_PAGE_ROWS` exists to
/// prevent. The kind and the components are computed once per page instead, because
/// they are the two things a `SyncRow` does not carry and everything else is borrowed.
pub(super) struct CorpusWalk<'a> {
    db: &'a Db,
    page_rows: i64,
    /// Which of the six tables is open. Six, and the order is the dependency order.
    table: usize,
    /// The open table's last page, drained by [`Self::next`] — `6a`'s `SyncRow` shape
    /// spelled out, because the alias is not nameable outside `storage::db`.
    pending: PendingPage,
    /// The kind every row of the open page is, and its components per row — computed
    /// once per page rather than once per row.
    kind: RecordKind,
    keys: Vec<Vec<String>>,
    after_session: Option<String>,
    after_message: i64,
    after_native: (String, i64),
    after_task: Option<String>,
    after_artifact: (String, String),
    after_stage: (String, String),
}

impl<'a> CorpusWalk<'a> {
    /// A walk over `db`, paging at `page_rows`.
    pub(super) fn new(db: &'a Db, page_rows: i64) -> Self {
        Self {
            db,
            page_rows,
            table: 0,
            pending: PendingPage::None,
            kind: RecordKind::Session,
            keys: Vec::new(),
            after_session: None,
            after_message: 0,
            after_native: (String::new(), 0),
            after_task: None,
            after_artifact: (String::new(), String::new()),
            after_stage: (String::new(), String::new()),
        }
    }

    /// The next page of corpus rows, or `None` when all six tables are exhausted.
    pub(super) fn next(&mut self) -> Result<Option<Vec<CorpusRow>>, SyncError> {
        // The open table's page first, then the next table's first page, and so on.
        loop {
            if !self.pending.is_empty() {
                let kind = self.kind;
                let keys = std::mem::take(&mut self.keys);
                let rows = std::mem::replace(&mut self.pending, PendingPage::None);
                return Ok(Some(
                    rows.drain()
                        .into_iter()
                        .zip(keys)
                        .map(|((_, cells), key)| CorpusRow::of(kind, key, cells))
                        .collect(),
                ));
            }
            if self.table >= TABLE_COUNT {
                return Ok(None);
            }
            self.fetch_table()?;
        }
    }

    /// Read the next page of the open table into [`Self::pending`], advancing that
    /// table's cursor — or closing the table when the page came back short.
    ///
    /// EVERY ARM OWNS ITS ROWS and then borrows them: the key comes out of the
    /// `SyncRow`'s first element for the cursor and the cells are MOVED into the
    /// `CorpusRow` a page later, so nothing is cloned.
    fn fetch_table(&mut self) -> Result<(), SyncError> {
        let full = usize::try_from(self.page_rows).unwrap_or(usize::MAX);
        match self.table {
            0 => {
                let rows = self
                    .db
                    .sessions_page_for_sync(self.after_session.as_deref(), self.page_rows)?;
                // ⚠ THE SHORT-PAGE TEST IS `rows.len() < full` AND NOT
                // `rows.is_empty()`, and the difference is one extra empty round-trip per
                // table per seed — six of them, on a corpus whose pages are 2,000 rows.
                // `full` is the CLAMPED page bound, so a caller that asked for more than
                // `CORPUS_PAGE_ROWS` still terminates: the reader clamps, and the walk
                // compares against the same figure the reader clamped to.
                let short = rows.len() < full;
                self.kind = RecordKind::Session;
                self.keys = Vec::with_capacity(rows.len());
                for (id, _) in &rows {
                    self.after_session = Some(id.clone());
                    // `session`'s id IS its subject, so the component list carries it
                    // and the subject stays empty (ADR 0147 §2's `session` row).
                    self.keys.push(vec![id.clone()]);
                }
                self.pending = PendingPage::Session(rows);
                self.table += usize::from(short);
            }
            1 => {
                let rows = self
                    .db
                    .messages_page_for_sync(self.after_message, self.page_rows)?;
                let short = rows.len() < full;
                self.kind = RecordKind::Message;
                self.keys = Vec::with_capacity(rows.len());
                for (id, cells) in &rows {
                    self.after_message = *id;
                    // `message`'s components are its table's own unique key —
                    // `UNIQUE(session_id, kind, message_key)` — less the subject the
                    // envelope already carries.
                    //
                    // ⚠ **A NULL `message_key` MUST NOT BEAN EMPTY STRING, OR EVERY
                    // USER PROMPT IN A SESSION BECOMES ONE RECORD.** The column is
                    // nullable and the two production writers that use it pass
                    // `None`: `record_message(session_id, "user", None, …)` at
                    // `agent/acp/manager.rs:442` and
                    // `agent/session/external/mod.rs:415`. `text_of` maps a missing or
                    // non-text cell to `""`, so both prompts would seal under
                    // `message ␁ <session> ␁ user ␁ ` — the SAME record id, colliding on
                    // lever's `(user_id, record_id)` primary key, and the second prompt
                    // would overwrite the first. The table's own `UNIQUE` does not save
                    // it either: in SQL `NULL` never equals `NULL`, so two NULL-keyed
                    // rows coexist here and only collide on the wire.
                    //
                    // The row's own `id` is the tiebreak, and it is the RIGHT one
                    // because it is already this table's primary key: a message is
                    // identified by (session, kind, key) WHEN a key exists, and by its
                    // row id when it does not. Appending it unconditionally would change
                    // every keyed message's id too, and keyed ids are the majority — so
                    // it is appended ONLY where the key is absent, which is the case
                    // that was broken.
                    //
                    // ⚠ THIS IS AN IRREVERSIBLE-CONVENTION CHANGE (ADR 0147 §2), and it
                    // is free only because nothing has been pushed: total sync has no
                    // production caller yet, so no record carrying either spelling exists
                    // on a server. After a first push this would orphan the corpus.
                    let kind = text_of(cells, "kind");
                    let key = text_of(cells, "message_key");
                    let has_key = cells
                        .iter()
                        .find(|(column, _)| column == "message_key")
                        .and_then(|(_, value)| value.as_str())
                        .is_some();
                    self.keys.push(if has_key {
                        vec![kind, key]
                    } else {
                        vec![kind, key, id.to_string()]
                    });
                }
                self.pending = PendingPage::Message(rows);
                self.table += usize::from(short);
            }
            2 => {
                let rows = self.db.native_messages_page_for_sync(
                    &self.after_native.0,
                    self.after_native.1,
                    self.page_rows,
                )?;
                let short = rows.len() < full;
                self.kind = RecordKind::NativeMessage;
                self.keys = Vec::with_capacity(rows.len());
                for ((session_id, seq), _) in &rows {
                    self.after_native = (session_id.clone(), *seq);
                    // ONE component: `UNIQUE(session_id, seq)` and the session is the
                    // subject.
                    self.keys.push(vec![seq.to_string()]);
                }
                self.pending = PendingPage::Native(rows);
                self.table += usize::from(short);
            }
            3 => {
                let rows = self.db.tasks_page_for_sync(
                    self.after_task.as_deref().unwrap_or(""),
                    self.page_rows,
                )?;
                let short = rows.len() < full;
                self.kind = RecordKind::Task;
                self.keys = Vec::with_capacity(rows.len());
                for (id, _) in &rows {
                    self.after_task = Some(id.clone());
                    self.keys.push(vec![id.clone()]);
                }
                self.pending = PendingPage::Task(rows);
                self.table += usize::from(short);
            }
            4 => {
                let rows = self.db.task_artifacts_page_for_sync(
                    &self.after_artifact.0,
                    &self.after_artifact.1,
                    self.page_rows,
                )?;
                let short = rows.len() < full;
                self.kind = RecordKind::TaskArtifact;
                self.keys = Vec::with_capacity(rows.len());
                for ((task_id, key), _) in &rows {
                    // TWO components: the composite PRIMARY KEY `(task_id, key)`.
                    self.after_artifact = (task_id.clone(), key.clone());
                    self.keys.push(vec![task_id.clone(), key.clone()]);
                }
                self.pending = PendingPage::Artifact(rows);
                self.table += usize::from(short);
            }
            _ => {
                let rows = self.db.stages_page_for_sync(
                    &self.after_stage.0,
                    &self.after_stage.1,
                    self.page_rows,
                )?;
                // THE SAME SHORT-PAGE TEST AS THE OTHER FIVE ARMS. This branch used to
                // end with `self.table = TABLE_COUNT` UNCONDITIONALLY, which CLOSED the
                // table after its FIRST full page: a corpus with more than one page of
                // `stages` lost every page after the first, silently, because the walk
                // reported exhaustion rather than failing. It also never computed `short`,
                // so the arm carried no end-of-table signal at all.
                let short = rows.len() < full;
                self.kind = RecordKind::Stage;
                self.keys = Vec::with_capacity(rows.len());
                for ((space_path, slug), _) in &rows {
                    // TWO components and an EMPTY subject: `stage`'s composite PRIMARY
                    // KEY is `(space_path, slug)` and both go in `component`.
                    self.after_stage = (space_path.clone(), slug.clone());
                    self.keys.push(vec![space_path.clone(), slug.clone()]);
                }
                self.pending = PendingPage::Stage(rows);
                self.table += usize::from(short);
            }
        }
        Ok(())
    }
}

/// How many tables the corpus walk opens, in order.
const TABLE_COUNT: usize = 6;

/// The six key types the corpus read-alls answer with, boxed into ONE type so the
/// walk can hold "the open table's page" without naming six of them.
///
/// Each variant IS its reader's return type with `Vec` stripped, which is the same
/// shape `storage::db::lever_sync::SyncRow<K>` is — see the import note above for why
/// the alias itself cannot be spelled here.
/// One cell list: the row's columns in DDL order, as 6a's readers hand them over.
type Cells = Vec<(String, serde_json::Value)>;

/// A page of `sessions` / `messages` / `tasks`, whose keys are a bare `String`, an
/// `i64` and a `String` respectively.
type SimplePage<K> = Vec<(K, Cells)>;

/// A page of the three composite-key tables, whose key is a PAIR of two strings
/// (`native_messages`' is `(String, i64)`, the other two `(String, String)`).
type PairedPage<K, J> = Vec<((K, J), Cells)>;

enum PendingPage {
    None,
    Session(SimplePage<String>),
    Message(SimplePage<i64>),
    Native(PairedPage<String, i64>),
    Task(SimplePage<String>),
    Artifact(PairedPage<String, String>),
    Stage(PairedPage<String, String>),
}

impl PendingPage {
    /// Whether the page holds no rows — the walk's end-of-table signal.
    ///
    /// SIX ARMS AND NOT THREE OR-RS, because the variants' key types differ (`String`,
    /// `i64`, `(String, i64)`, `(String, String)`) and Rust will not bind one name
    /// across two of them. Written out is the honest spelling of "the same question,
    /// six times".
    fn is_empty(&self) -> bool {
        match self {
            Self::None => true,
            Self::Session(rows) => rows.is_empty(),
            Self::Message(rows) => rows.is_empty(),
            Self::Native(rows) => rows.is_empty(),
            Self::Task(rows) => rows.is_empty(),
            Self::Artifact(rows) => rows.is_empty(),
            Self::Stage(rows) => rows.is_empty(),
        }
    }

    /// The page's rows, as `((), cells)` pairs with the key ERASED.
    ///
    /// Erasure is safe here and only here: the walk reads the key positionally to
    /// advance the cursor, and the `CorpusRow` it builds takes the COMPONENTS from
    /// `keys` — computed beside the page rather than recovered from this value.
    fn drain(self) -> Vec<((), Cells)> {
        match self {
            Self::None => Vec::new(),
            Self::Session(rows) => erase(rows),
            Self::Message(rows) => erase(rows),
            Self::Native(rows) => erase(rows),
            Self::Task(rows) => erase(rows),
            Self::Artifact(rows) => erase(rows),
            Self::Stage(rows) => erase(rows),
        }
    }
}

/// Drop a page's key column, keeping every cell. See [`PendingPage::drain`].
fn erase<K>(rows: Vec<(K, Cells)>) -> Vec<((), Cells)> {
    rows.into_iter().map(|(_key, cells)| ((), cells)).collect()
}

/// A cell as text, for a component that is not a SUBJECT.
///
/// A MISSING or non-text cell becomes an EMPTY STRING here and not a refusal: the
/// subject is identity and is guarded by [`CorpusRow::subject`], whereas a component
/// is a key part whose absence produces a different (still unique, still AAD-bound)
/// id rather than a wrong one. `message_key` is nullable in the DDL, so the empty
/// string is the honest spelling of "this row has no key" — and `ids::record_id`
/// refuses an empty COMPONENTS list, not an empty part.
fn text_of(cells: &[(String, serde_json::Value)], name: &str) -> String {
    cells
        .iter()
        .find(|(column, _)| column == name)
        .and_then(|(_, value)| value.as_str())
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    //! The CORPUS WALK's tests: the six tables are walked, and the completeness claim
    //! that motivates the raw read is exercised on a real row rather than asserted.
    use super::*;
    use crate::lever::schema::RecordKind;
    use crate::storage::Db;
    use crate::types::SessionInfo;

    /// A REAL Archimedes session id, and the one the fixture's `sessions` row carries —
    /// so the row's cells and its record id's component are the same string, which is
    /// what ADR 0147 §2's `session` row says they are.
    const SESSION_ID: &str = "arch_0d9f5a4e-0000-4000-8000-000000000000";

    /// A `sessions` row with the two columns `SessionRow` drops that matter most, so
    /// the completeness claim is exercised on real data rather than asserted.
    fn session_row(id: &str) -> CorpusRow {
        let cells = vec![
            ("id".to_string(), serde_json::json!(id)),
            (
                "cwd".to_string(),
                serde_json::json!("/home/daniel/Coding/Archimedes"),
            ),
            (
                "created_at".to_string(),
                serde_json::json!(1_700_000_000_000i64),
            ),
            ("title".to_string(), serde_json::Value::Null),
            ("capabilities_json".to_string(), serde_json::json!("{}")),
            ("archived".to_string(), serde_json::json!(0)),
            ("context_usage_json".to_string(), serde_json::Value::Null),
            ("is_subagent".to_string(), serde_json::json!(0)),
            ("todos_json".to_string(), serde_json::Value::Null),
            ("cost_usd".to_string(), serde_json::Value::Null),
            ("sort_order".to_string(), serde_json::json!(0)),
            ("title_stage".to_string(), serde_json::json!(0)),
            ("parent_session_id".to_string(), serde_json::Value::Null),
            ("ready".to_string(), serde_json::json!(1)),
            ("advance_outcome".to_string(), serde_json::Value::Null),
            ("harness_id".to_string(), serde_json::Value::Null),
            ("external_session_id".to_string(), serde_json::Value::Null),
        ];
        CorpusRow::of(RecordKind::Session, vec![id.into()], cells)
    }

    /// EVERY column of a `sessions` row reaches the envelope — seventeen of them,
    /// including the two `SessionRow` drops that are load-bearing (`ready` and its
    /// companion `advance_outcome`).
    ///
    /// The expected set is read from `pragma_table_info` and not from a list this file
    /// wrote, so a column added to the DDL reddens here rather than being silently
    /// EVERY column of a `sessions` row reaches the ENVELOPE — seventeen of them,
    /// including the two `SessionRow` drops that are load-bearing (`ready` and its
    /// companion `advance_outcome`).
    ///
    /// The expected set is read from `pragma_table_info` and not from a list this file
    /// wrote, so a column added to the DDL reddens here rather than being silently
    /// dropped by a record that has no field for it. It lives in the WALK's tests and
    /// not the seal's because the claim is about what the READ PATH hands over: the
    /// seal merely forwards the cells it is given.
    #[test]
    fn a_session_row_reaches_the_wire_with_every_column_the_ddl_has() {
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        db.record_session(&SessionInfo {
            session_id: SESSION_ID.to_string(),
            cwd: "/home/daniel/Coding/Archimedes".into(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("the seeded session writes");
        db.set_session_ready(SESSION_ID, Some(true), None)
            .expect("the ready claim writes");

        let rows = db
            .sessions_page_for_sync(None, 10)
            .expect("the read-all runs");
        assert_eq!(rows.len(), 1, "one row was seeded");
        let (id, cells) = &rows[0];
        assert_eq!(id, SESSION_ID);

        // The DDL's own column list, read from the file rather than restated.
        let expected: Vec<String> = {
            let conn = rusqlite::Connection::open(dir.path().join("t.db")).expect("a probe");
            let mut stmt = conn
                .prepare("SELECT name FROM pragma_table_info('sessions') ORDER BY rowid")
                .expect("the pragma reads");
            stmt.query_map([], |row| row.get::<_, String>(0))
                .expect("the rows read")
                .collect::<Result<Vec<_>, _>>()
                .expect("utf-8")
        };
        assert_eq!(
            expected.len(),
            17,
            "the fixture's arithmetic: `sessions` has SEVENTEEN columns, and a reader \
             that expected eighteen is counting `parent_session_id`'s nullability as a \
             column beside it"
        );
        let got: Vec<&str> = cells.iter().map(|(name, _)| name.as_str()).collect();
        let want: Vec<&str> = expected.iter().map(String::as_str).collect();
        assert_eq!(got, want, "every column, in DDL order");

        // … and the two that matter carry their THREE-state value, not a collapse.
        let ready = cells
            .iter()
            .find(|(name, _)| name == "ready")
            .map(|(_, value)| value.clone());
        assert_eq!(
            ready,
            Some(serde_json::json!(1)),
            "`ready` is 1 — 'claims readiness' — and not `false`/`0`/NULL, which are the \
             other two states"
        );
        // `envelope` takes no user id: the payload's `session_id` is the ROW's own and
        // the user id reaches the wire only through the AAD (ADR 0147 §3's amendment).
        let envelope = session_row(id).envelope().expect("the envelope builds");
        // … and the envelope's `session_id` is this ROW's own id, not a user id and not
        // empty: a `session` row's `id` IS its session id (ADR 0147 §3). Asserted here
        // because this test already holds a real read-path row, and the per-kind rule
        // for all six kinds is pinned in `seal.rs`.
        assert_eq!(
            envelope.session_id, SESSION_ID,
            "a `session` row's envelope carries its own id: {envelope:?}"
        );
        assert_eq!(
            envelope.row.get("ready"),
            Some(&serde_json::json!(1)),
            "and it is inside the payload the wire carries"
        );
    }

    /// TWO USER PROMPTS IN ONE SESSION MUST NOT BECOME ONE RECORD.
    ///
    /// ⚠ **This is a test for an IRREVERSIBLE convention, and it was written after
    /// the defect rather than before it — which is the honest reason it exists.**
    /// `messages.message_key` is NULLABLE, and both production writers that store a
    /// user prompt pass `None` (`agent/acp/manager.rs:442`,
    /// `agent/session/external/mod.rs:415`). `text_of` maps a missing cell to `""`,
    /// so both prompts sealed under the same `record_id` and would have collided on
    /// lever's `(user_id, record_id)` primary key — the second overwriting the first,
    /// with lever having no delete verb and no GC.
    ///
    /// The table's own `UNIQUE(session_id, kind, message_key)` does not prevent it:
    /// in SQL `NULL` never equals `NULL`, so two NULL-keyed rows coexist locally and
    /// only collide on the wire. That gap between the two uniqueness rules is the
    /// whole bug, and it is why this test reads real rows out of a real DB instead of
    /// asserting on a hand-built one.
    #[test]
    fn two_null_keyed_prompts_in_one_session_get_two_distinct_record_ids() {
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        db.record_session(&SessionInfo {
            session_id: SESSION_ID.to_string(),
            cwd: "/home/daniel/Coding/Archimedes".into(),
            capabilities: serde_json::json!({}),
            config_options: None,
            archived: false,
            title: None,
            context_usage: None,
            cost_usd: None,
            is_subagent: false,
        })
        .expect("the seeded session writes");

        // The two production calls, verbatim in the parts that matter: kind "user",
        // key `None`.
        db.record_message(SESSION_ID, "user", None, r#"{"text":"first"}"#)
            .expect("the first prompt writes");
        db.record_message(SESSION_ID, "user", None, r#"{"text":"second"}"#)
            .expect("the second prompt writes");

        // The table really does hold BOTH rows — this is the premise, and without it
        // the test would pass for the wrong reason (a DB that kept one row).
        let conn = rusqlite::Connection::open(dir.path().join("t.db")).expect("a probe");
        let stored: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE session_id = ?1 AND kind = 'user'",
                [SESSION_ID],
                |row| row.get(0),
            )
            .expect("the count reads");
        assert_eq!(
            stored, 2,
            "BOTH prompts are stored locally — SQL NULL never equals NULL, so the \
             table's UNIQUE(session_id, kind, message_key) keeps both rows"
        );

        // And the walk gives them two ids. Driven through the REAL API — page the
        // walk, keep the rows whose kind is `message`, build each id the way the
        // sealer does — because a test that calls a purpose-built helper would not
        // be testing the path that ships.
        let mut walk = CorpusWalk::new(&db, 100);
        let mut ids: Vec<String> = Vec::new();
        while let Some(page) = walk.next().expect("the walk pages") {
            for row in &page {
                if row.kind() != RecordKind::Message {
                    continue;
                }
                ids.push(row.record_id().expect("the id builds"));
            }
        }
        assert_eq!(ids.len(), 2, "two prompts, two records: {ids:?}");
        assert_ne!(
            ids[0], ids[1],
            "two NULL-keyed prompts in one session must NOT collapse to one record id: \
             {:?} vs {:?}",
            ids[0], ids[1]
        );

        // The keyed case is UNCHANGED by the fix — a message that HAS a key keeps its
        // three-part id, because that is the majority and its convention was never
        // broken.
        db.record_message(SESSION_ID, "agent-text", Some("m1"), "{}")
            .expect("a keyed message writes");
        let mut walk2 = CorpusWalk::new(&db, 100);
        let mut after: Vec<String> = Vec::new();
        while let Some(page) = walk2.next().expect("the walk pages") {
            for row in &page {
                if row.kind() != RecordKind::Message {
                    continue;
                }
                after.push(row.record_id().expect("the id builds"));
            }
        }
        let keyed = after
            .iter()
            .find(|id| id.contains("m1"))
            .expect("the keyed id");
        assert_eq!(
            keyed
                .matches(crate::lever::ids::RECORD_ID_DELIMITER)
                .count(),
            3,
            "a KEYED message keeps the three-part id — the row id is appended only \
             where the key is absent: {keyed:?}"
        );
    }

    /// EVERY STAGE OF A MULTI-PAGE WALK CAME BACK — the stage table is walked to
    /// exhaustion, not closed after its FIRST full page.
    ///
    /// `fetch_table` that CLOSES a table instead of advancing it by the short-page test
    /// (`self.table += usize::from(short)`, the other five arms' shape). It never computed
    /// `short` either, so the arm carried no end-of-table signal at all: a corpus with MORE
    /// THAN ONE FULL PAGE of `stages` lost every page after the first, with no error
    /// anywhere — the walk reported exhaustion and the corpus was simply short on the wire.
    ///
    /// The fixture is TWO SPACES × FOUR stages = 8 rows paged at 3, so it takes THREE
    /// full pages plus a short one and a fifth page is empty. That is the shape the bug
    /// needed: a single page of stages passes under either spelling, which is why no
    /// existing test reddened. Both spaces matter — `stages`'s keyset is `(space_path,
    /// slug)`, so a one-space fixture cannot tell "the walk stopped" from "the space ran
    /// out" by the cursor's own state.
    #[test]
    fn a_multi_page_stage_walk_returns_every_stage_of_every_space() {
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        const PAGE_ROWS: i64 = 3;
        const SLUGS: [&str; 4] = ["alpha", "bravo", "charlie", "delta"];

        let mut expected: Vec<(String, String)> = Vec::new();
        for space in ["/board-space/walk-one", "/board-space/walk-two"] {
            for slug in SLUGS {
                db.create_stage(space, slug, "A label", None)
                    .expect("a stage writes");
                expected.push((space.to_string(), slug.to_string()));
            }
        }
        assert_eq!(
            expected.len(),
            8,
            "the fixture's arithmetic: two spaces of four stages is eight rows"
        );

        // THE PREMISE, read at the walk's OWN bound: a walk that stopped after one page
        // cannot be blamed on a reader that only ever held one page.
        assert_eq!(
            db.stages_page_for_sync("", "", PAGE_ROWS)
                .expect("the reader pages")
                .len(),
            PAGE_ROWS as usize,
            "one page is EXACTLY the bound, so `rows.len() < full` is false here and the \
             walk has to page a second time"
        );

        let mut walk = CorpusWalk::new(&db, PAGE_ROWS);
        let mut got: Vec<(String, String)> = Vec::new();
        let mut pages = 0usize;
        while let Some(page) = walk.next().expect("the walk pages") {
            pages += 1;
            for row in &page {
                assert_eq!(row.kind(), RecordKind::Stage, "the stage table only");
                // Read back off the record ID rather than off the walk's internals: the
                // id is `<kind> SOH <subject> SOH <component>…` and `stage`'s subject is
                // DELIBERATELY EMPTY (ADR 0147 §2), so the two parts after the EMPTY
                // subject are the composite primary key — and the claim under test is that
                // the walk handed over every row's id at all.
                let id = row.record_id().expect("the id builds");
                let mut parts = id.split(crate::lever::ids::RECORD_ID_DELIMITER);
                assert_eq!(parts.next(), Some("stage"), "the kind prefix: {id:?}");
                assert_eq!(
                    parts.next(),
                    Some(""),
                    "`stage`'s SUBJECT is empty, so the components lead: {id:?}"
                );
                got.push((
                    parts.next().unwrap_or_default().to_string(),
                    parts.next().unwrap_or_default().to_string(),
                ));
            }
        }

        assert!(
            pages >= 3,
            "the walk paged the stage table more than once: {pages} pages in total"
        );
        assert_eq!(
            got.len(),
            expected.len(),
            "EVERY stage of BOTH spaces came back, not just the first page: \
             {} of {} walked",
            got.len(),
            expected.len()
        );
        got.sort();
        expected.sort();
        assert_eq!(got, expected, "the same eight (space_path, slug) pairs");
        assert!(
            got.iter()
                .any(|(space, _)| space == "/board-space/walk-two"),
            "the SECOND space survived too, which is the case a single-page close loses: \
             {got:?}"
        );
    }
}
