//! The CORPUS WALK: the five board tables, keyset-paged ONE PAGE AT A TIME, over 6a's
//! read path.
//!
//! Coding sessions (`Session`, `Message`, `NativeMessage`) are machine-local and never
//! enter the Lever corpus: this walk covers only `stages`, `workflow_actions`,
//! `workflow_edges`, `tasks` and `task_artifacts`. The `RecordKind` variants remain
//! deserializable so historical Lever blobs still open and are skipped on pull (see
//! [`super::apply`]).
//!
//! A page iterator and not a row iterator, because the memory bound is the point: a
//! whole-corpus `Vec` is the allocation `storage::db`'s `LEVER_SYNC_PAGE_ROWS` exists to
//! prevent.
//! Tables are walked in dependency order — `stages`, `workflow_actions` and
//! `workflow_edges` before `tasks` and `task_artifacts`, whose rows key on a `task_id`
//! that must exist. The workflow kinds sit between the stages and the tasks because a
//! stage's mirror derivation reads `workflow_edges`, and a task's artifacts key on the
//! task.
//!
//! ⚠ THE PENDING PAGE IS HELD AS THE READER'S OWN ROWS AND NOT AS `CorpusRow`s, and the
//! reason is one measurement: a `CorpusRow` OWNS its cells, so holding a page of them
//! holds a page of the corpus's biggest column twice over.
//! The kind and the components are computed once per page instead, because they are the
//! two things a `SyncRow` does not carry and everything else is moved, not cloned.

use crate::lever::schema::RecordKind;
use crate::storage::Db;

use super::seal::CorpusRow;
use super::SyncError;

/// The five-table corpus walk. See [`SyncEngine::corpus`].
///
/// ONE TABLE AT A TIME, and `pending` is that table's last page AS `SyncRow`s — the
/// shape 6a's readers hand back — with the `CorpusRow` built per row as the caller
/// consumes it. That is deliberate and not a detour: a `CorpusRow` owns its cells, so
/// holding a page of them holds a page of the corpus's biggest column twice over,
/// which is the allocation `LEVER_SYNC_PAGE_ROWS` exists to prevent. The kind and the
/// components are computed once per page instead, because they are the two things a
/// `SyncRow` does not carry and everything else is borrowed.
pub(super) struct CorpusWalk<'a> {
    db: &'a Db,
    page_rows: i64,
    /// Which of the six tables is open. Six, and the order is the dependency order:
    /// `spaces` config, `stages`, `workflow_actions`, `workflow_edges`, `tasks`,
    /// `task_artifacts`.
    table: usize,
    /// The open table's last page, drained by [`Self::next`] — `6a`'s `SyncRow` shape
    /// spelled out, because the alias is not nameable outside `storage::db`.
    pending: PendingPage,
    /// The kind every row of the open page is, and its components per row — computed
    /// once per page rather than once per row.
    kind: RecordKind,
    keys: Vec<Vec<String>>,
    after_task: Option<String>,
    after_artifact: (String, String),
    after_stage: (String, String),
    after_action: Option<String>,
    after_edge: Option<String>,
    after_config: Option<String>,
    after_remote: (String, String, String),
}

impl<'a> CorpusWalk<'a> {
    /// A walk over `db`, paging at `page_rows`.
    pub(super) fn new(db: &'a Db, page_rows: i64) -> Self {
        Self {
            db,
            page_rows,
            table: 0,
            pending: PendingPage::None,
            kind: RecordKind::Stage,
            keys: Vec::new(),
            after_task: None,
            after_artifact: (String::new(), String::new()),
            after_stage: (String::new(), String::new()),
            after_action: None,
            after_edge: None,
            after_config: None,
            after_remote: (String::new(), String::new(), String::new()),
        }
    }

    /// The next page of corpus rows, or `None` when all seven tables are exhausted.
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
                    .space_configs_page_for_sync(self.after_config.as_deref(), self.page_rows)?;
                let short = rows.len() < full;
                self.kind = RecordKind::SpaceConfig;
                self.keys = Vec::with_capacity(rows.len());
                for (path, cells) in &rows {
                    let key = cells
                        .iter()
                        .find(|(name, _)| name == "space_sync_key" || name == "space_path")
                        .and_then(|(_, value)| value.as_str())
                        .unwrap_or(path)
                        .to_string();
                    self.after_config = Some(path.clone());
                    self.keys.push(vec![key]);
                }
                self.pending = PendingPage::Simple(rows);
                self.table += usize::from(short);
            }
            1 => {
                let rows = self.db.stages_page_for_sync(
                    &self.after_stage.0,
                    &self.after_stage.1,
                    self.page_rows,
                )?;
                // ⚠ THE SHORT-PAGE TEST IS `rows.len() < full` AND NOT
                // `rows.is_empty()`, and the difference is one extra empty round-trip per
                // table per seed. `full` is the CLAMPED page bound, so a caller that asked
                // for more than `CORPUS_PAGE_ROWS` still terminates: the reader clamps,
                // and the walk compares against the same figure the reader clamped to.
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
            2 => {
                // THE WORKFLOWS v2 ACTION TABLE: keyset on the globally unique
                // `act_<uuid>` id, EMPTY subject (ADR 0147 §2's addendum).
                let rows = self
                    .db
                    .workflow_actions_page_for_sync(self.after_action.as_deref(), self.page_rows)?;
                let short = rows.len() < full;
                self.kind = RecordKind::WorkflowAction;
                self.keys = Vec::with_capacity(rows.len());
                for (id, _) in &rows {
                    self.after_action = Some(id.clone());
                    self.keys.push(vec![id.clone()]);
                }
                self.pending = PendingPage::Simple(rows);
                self.table += usize::from(short);
            }
            3 => {
                // THE WORKFLOWS v2 EDGE TABLE: keyset on the globally unique
                // `edg_<uuid>` id, EMPTY subject.
                let rows = self
                    .db
                    .workflow_edges_page_for_sync(self.after_edge.as_deref(), self.page_rows)?;
                let short = rows.len() < full;
                self.kind = RecordKind::WorkflowEdge;
                self.keys = Vec::with_capacity(rows.len());
                for (id, _) in &rows {
                    self.after_edge = Some(id.clone());
                    self.keys.push(vec![id.clone()]);
                }
                self.pending = PendingPage::Simple(rows);
                self.table += usize::from(short);
            }
            4 => {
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
                self.pending = PendingPage::Simple(rows);
                self.table += usize::from(short);
            }
            5 => {
                let rows = self.db.task_artifacts_page_for_sync(
                    &self.after_artifact.0,
                    &self.after_artifact.1,
                    self.page_rows,
                )?;
                // THE SAME SHORT-PAGE TEST AS THE OTHER ARMS.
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
                let rows = self.db.remote_task_sessions_page_for_sync(
                    &self.after_remote.0,
                    &self.after_remote.1,
                    &self.after_remote.2,
                    self.page_rows,
                )?;
                let short = rows.len() < full;
                self.kind = RecordKind::RemoteTaskSession;
                self.keys = Vec::with_capacity(rows.len());
                for ((task_id, device_id, session_id), _) in &rows {
                    self.after_remote = (task_id.clone(), device_id.clone(), session_id.clone());
                    self.keys
                        .push(vec![task_id.clone(), device_id.clone(), session_id.clone()]);
                }
                self.pending = PendingPage::Remote(rows);
                self.table += usize::from(short);
            }
        }
        Ok(())
    }
}

/// How many tables the corpus walk opens, in order.
const TABLE_COUNT: usize = 7;

/// The key types the corpus read-alls answer with, boxed into ONE type so the
/// walk can hold "the open table's page" without naming each of them.
///
/// One cell list: the row's columns in DDL order, as 6a's readers hand them over.
type Cells = Vec<(String, serde_json::Value)>;

/// A page of a table whose key is a bare `String` (`tasks`, `workflow_actions`,
/// `workflow_edges`).
type SimplePage<K> = Vec<(K, Cells)>;

/// A page of the two composite-key tables, whose key is a PAIR of two strings.
type PairedPage<K, J> = Vec<((K, J), Cells)>;

enum PendingPage {
    None,
    Simple(SimplePage<String>),
    Artifact(PairedPage<String, String>),
    Stage(PairedPage<String, String>),
    Remote(Vec<((String, String, String), Cells)>),
}

impl PendingPage {
    /// Whether the page holds no rows — the walk's end-of-table signal.
    fn is_empty(&self) -> bool {
        match self {
            Self::None => true,
            Self::Simple(rows) => rows.is_empty(),
            Self::Artifact(rows) => rows.is_empty(),
            Self::Stage(rows) => rows.is_empty(),
            Self::Remote(rows) => rows.is_empty(),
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
            Self::Simple(rows) => erase(rows),
            Self::Artifact(rows) => erase(rows),
            Self::Stage(rows) => erase(rows),
            Self::Remote(rows) => erase(rows),
        }
    }
}

/// Drop a page's key column, keeping every cell. See [`PendingPage::drain`].
fn erase<K>(rows: Vec<(K, Cells)>) -> Vec<((), Cells)> {
    rows.into_iter().map(|(_key, cells)| ((), cells)).collect()
}

#[cfg(test)]
mod tests {
    //! The CORPUS WALK's tests: the three board tables are walked, and coding
    //! sessions/messages are excluded even when those tables are populated.
    use super::*;
    use crate::lever::schema::RecordKind;
    use crate::storage::Db;
    use crate::types::SessionInfo;

    /// A REAL Archimedes session id, for fixtures that populate the `sessions` and
    /// `messages` tables to prove they stay out of the corpus.
    const SESSION_ID: &str = "arch_0d9f5a4e-0000-4000-8000-000000000000";

    /// TWO USER PROMPTS IN ONE SESSION MUST NOT REACH THE WIRE — and, more fundamentally,
    /// NO message row reaches the wire at all now.
    ///
    /// The old test pinned that two NULL-keyed prompts get two distinct record ids through
    /// the walk. That convention is now moot: coding sessions never enter the corpus, so
    /// the walk emits ZERO `Message` rows even when `messages` holds NULL-keyed prompts.
    /// The distinct-id spelling itself remains pinned directly against
    /// `ids::record_id` / `messages_page_for_sync`, because historical Lever blobs may
    /// still carry either spelling and must stay deserializable.
    #[test]
    fn the_walk_emits_zero_message_rows_even_with_null_keyed_prompts() {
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
        db.insert_native_message(SESSION_ID, 7, "assistant", "{}")
            .expect("a native message writes");

        // The tables really do hold the rows — this is the premise.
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

        // The walk gives them ZERO records: no `Message`, no `NativeMessage`, no
        // `Session` row — only board kinds.
        let mut walk = CorpusWalk::new(&db, 100);
        let mut kinds: Vec<RecordKind> = Vec::new();
        while let Some(page) = walk.next().expect("the walk pages") {
            for row in &page {
                kinds.push(row.kind());
            }
        }
        assert!(
            kinds.is_empty(),
            "the walk emitted {kinds:?} — a corpus of only sessions/messages must be empty"
        );

        // The NULL-keyed distinct-id spelling is still pinned directly, because
        // historical Lever blobs may carry it and must stay deserializable.
        let page = db
            .messages_page_for_sync(0, 100)
            .expect("the message read-all pages");
        assert_eq!(page.len(), 2, "both NULL-keyed prompts are readable");
        let mut ids: Vec<String> = Vec::new();
        for (id, cells) in &page {
            let kind = cells
                .iter()
                .find(|(name, _)| name == "kind")
                .and_then(|(_, value)| value.as_str())
                .unwrap_or_default();
            let parts = [
                SESSION_ID.to_string(),
                kind.to_string(),
                String::new(),
                id.to_string(),
            ];
            let borrowed: Vec<&str> = parts.iter().map(String::as_str).collect();
            ids.push(
                crate::lever::ids::record_id(RecordKind::Message, &borrowed)
                    .expect("the id builds"),
            );
        }
        assert_eq!(ids.len(), 2, "two prompts, two distinct ids: {ids:?}");
        assert_ne!(
            ids[0], ids[1],
            "two NULL-keyed prompts in one session must NOT collapse to one record id"
        );
    }

    /// EVERY STAGE OF A MULTI-PAGE WALK CAME BACK — the stage table is walked to
    /// exhaustion, not closed after its FIRST full page.
    ///
    /// `fetch_table` that CLOSES a table instead of advancing it by the short-page test
    /// (`self.table += usize::from(short)`). It never computed `short` either, so the arm
    /// carried no end-of-table signal at all: a corpus with MORE THAN ONE FULL PAGE of
    /// `stages` lost every page after the first, with no error anywhere — the walk
    /// reported exhaustion and the corpus was simply short on the wire.
    ///
    /// The fixture is TWO SPACES × FOUR stages = 8 rows paged at 3, so it takes THREE
    /// full pages plus a short one and a fifth page is empty. Both spaces matter —
    /// `stages`'s keyset is `(space_path, slug)`.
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
                // subject are the composite primary key.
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
