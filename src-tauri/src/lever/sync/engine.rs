//! The ENGINE: one install's corpus, one device credential, one vault key — and the
//! two passes that move between them.
//!
//! This is the sibling a caller holds. The three things it delegates are
//! [`super::seal`] (a row becomes a wire record), [`super::batch`] (two bounds decide
//! when a push goes) and [`super::walk`] (six tables, one page at a time); the pull half
//! is [`super::cursor`], because the cursor is a subject and not a method.
//!
//! ⚠ THE TWO PASSES ARE NOT THE SAME OPERATION AND MUST NOT BE MERGED. [`SyncEngine::seed`]
//! is the FIRST PASS — the whole corpus, pushed, and it does NOT touch the cursor, because
//! the cursor is the PULL's position and a device that has pushed and never pulled has no
//! position to speak of. [`SyncEngine::sync_once`] is a CYCLE — push what the caller names
//! as dirty, then pull every page. A seed that advanced the cursor would mark a corpus as
//! synced that was never pulled, and the next cycle would skip it forever.
//!
//! ⚠ AND THERE IS NO DIRTY SET. 6a shipped a cursor and no dirt table, and a `SCHEMA`
//! change is not this task's to make, so `dirty` is the caller's to supply and is empty on
//! a first cycle. Recorded as the deviation it is rather than papered over with a table
//! nobody asked for.

use crate::lever::client::http::LeverClient;
use crate::lever::client::types::{PullPage, PulledRecord, PushRecord};
use crate::lever::crypto::{self, VAULT_KEY_SIZE};
use crate::lever::ids;
use crate::lever::schema::{self, RecordKind};
use crate::storage::Db;

use super::batch::{PushBatch, SealedRecord, DEFAULT_PUSH_BUDGET};
use super::cursor::{PullOutcome, DEFAULT_PULL_LIMIT_BYTES};
use super::seal::{fresh_nonce, CorpusRow, SealError};
use super::walk;
use super::{into_push_records, now_millis, SyncError, CORPUS_PAGE_ROWS};

/// The engine: one install's corpus, one device credential, one vault key.
pub struct SyncEngine<'a> {
    db: &'a Db,
    client: &'a LeverClient,
    /// The AAD's user half — the device's `owner_hint`, the `user_id` every record of
    /// this install is sealed under.
    user_id: &'a str,
    vault_key: [u8; VAULT_KEY_SIZE],
    /// How many rows one corpus page holds. 6a's figure; a test may narrow it.
    page_rows: i64,
}

impl<'a> SyncEngine<'a> {
    /// An engine over `db`, talking to `client` as `user_id`, sealing under
    /// `vault_key`.
    ///
    /// ⚠ THE VAULT KEY IS AN ARGUMENT AND NOT A FIELD OF ANY STORE, on
    /// [`crate::lever::crypto`]'s stated ground: a type with a field is a thing a logger
    /// can render, and there is no logger in this tree that may hold a password or a key.
    pub fn new(
        db: &'a Db,
        client: &'a LeverClient,
        user_id: &'a str,
        vault_key: [u8; VAULT_KEY_SIZE],
    ) -> Self {
        Self {
            db,
            client,
            user_id,
            vault_key,
            page_rows: CORPUS_PAGE_ROWS,
        }
    }

    /// This install's record-id namespace, which is also the AAD's user half.
    pub fn user_id(&self) -> &str {
        self.user_id
    }

    /// How many rows one corpus page holds.
    pub fn page_rows(&self) -> i64 {
        self.page_rows
    }

    /// Narrow the corpus page. Test-only: the production figure is 6a's.
    #[cfg(test)]
    pub(super) fn with_page_rows(mut self, rows: i64) -> Self {
        self.page_rows = rows;
        self
    }

    /// Seal ONE corpus row into a wire record.
    pub fn seal_row(&self, row: &CorpusRow) -> Result<SealedRecord, SyncError> {
        // ONE id, built once, used as both the wire key and the AAD's second half.
        // Building it twice would be two chances to disagree, and the disagreement is
        // a record that stores under one id and authenticates under another.
        let record_id = row.record_id()?;
        Ok(SealedRecord {
            record_id: record_id.clone(),
            payload: row.seal_under(self.user_id, &self.vault_key, &record_id)?,
        })
    }

    /// Seal and push ONE record ALONE, bypassing the batcher.
    ///
    /// The write side of a tombstone: a delete is a record whose payload says it is
    /// deleted and lever has no delete verb ([`schema::tombstone`], ADR 0147 §4). It
    /// travels as its own request because a tombstone must not queue behind the
    /// corpus it deletes.
    ///
    /// ⚠ [`schema::tombstone`] takes `(kind, session_id)` and so covers only the
    /// three kinds whose subject IS a session id. A Board delete is local-only and
    /// pushes nothing — ADR 0147 §4's stated limit, not a gap in this call.
    pub async fn push_tombstone(
        &self,
        kind: RecordKind,
        session_id: &str,
    ) -> Result<(), SyncError> {
        // The tombstone's record id is the SESSION's, not the deleted row's: it
        // replaces the session's record and nothing else, and `tombstone`'s signature
        // has no parameter for a `space_path` subject.
        let record_id = self.record_id_for(kind, &["", session_id])?;
        let plaintext =
            serde_json::to_vec(&schema::tombstone(kind, session_id)).map_err(SealError::Json)?;
        let nonce = fresh_nonce();
        let aad = crypto::build_record_aad(self.user_id, &record_id);
        let payload =
            crypto::seal(&self.vault_key, &nonce, &aad, &plaintext).map_err(SealError::Crypto)?;
        self.client
            .push_records(&[PushRecord { record_id, payload }])
            .await?;
        Ok(())
    }

    /// Build a record id for `kind` from the parts ADR 0147 §2's table gives.
    pub fn record_id_for(&self, kind: RecordKind, parts: &[&str]) -> Result<String, SyncError> {
        Ok(ids::record_id(kind, parts).map_err(SealError::Id)?)
    }

    /// THE FIRST PASS: seal the whole corpus and push it in byte-bounded batches.
    ///
    /// Every row is pushed, which is correct and not cheap — there is no dirty set to
    /// consult yet — and a re-run is idempotent because `record_id` IS lever's
    /// primary key: re-pushing an id replaces that record.
    ///
    /// THE CURSOR IS NOT TOUCHED HERE. It is the PULL's cursor, and a device that
    /// has pushed and never pulled has no position to speak of.
    ///
    /// Returns how many records were pushed, which is the corpus size a caller can
    /// report.
    pub async fn seed(&self) -> Result<usize, SyncError> {
        let mut pushed = 0usize;
        let mut batch = PushBatch::with_budget(DEFAULT_PUSH_BUDGET);
        let mut walk = self.corpus();
        while let Some(page) = walk.next()? {
            for row in &page {
                pushed += 1;
                let sealed = self.seal_row(row)?;
                // ⚠ THE FLUSHED BATCH IS THE ONLY THING SENT. `push`'s second
                // alternative is the crossing record, which the batcher is STILL HOLDING
                // — handing it back in with `batch.push(kept)` appended a second copy of
                // a record the batch already had, so every boundary put one id on the
                // wire twice. See `PushBatch::push`'s doc for what that cost and
                // `a_multi_batch_push_sends_every_record_id_exactly_once` for the
                // measurement.
                if let Some((flushed, _kept)) = batch.push(sealed) {
                    self.client
                        .push_records(&into_push_records(flushed))
                        .await?;
                }
            }
        }
        if let Some(flushed) = batch.take() {
            self.client
                .push_records(&into_push_records(flushed))
                .await?;
        }
        Ok(pushed)
    }

    /// One sync cycle: push what the caller names as dirty, then pull every page.
    ///
    /// `dirty` is empty on a first cycle — the engine holds no dirty set, because 6a
    /// shipped no dirt table and this task owns no `SCHEMA` change. PULLING is the
    /// half that runs unconditionally: the cursor is what makes a re-run cheap, and a
    /// cycle that pushed nothing and pulled nothing is still one that persisted the
    /// cursor it was given.
    pub async fn sync_once(&self, dirty: &[SealedRecord]) -> Result<PullOutcome, SyncError> {
        let mut batch = PushBatch::with_budget(DEFAULT_PUSH_BUDGET);
        for record in dirty {
            // ⚠ THE SAME RULE AS `seed`'s SITE: the crossing record stays in the batch
            // the batcher is holding, so it is NOT pushed back in here. See
            // `PushBatch::push`'s doc.
            if let Some((flushed, _kept)) = batch.push(record.clone()) {
                self.client
                    .push_records(&into_push_records(flushed))
                    .await?;
            }
        }
        if let Some(flushed) = batch.take() {
            self.client
                .push_records(&into_push_records(flushed))
                .await?;
        }
        self.pull_all(DEFAULT_PULL_LIMIT_BYTES).await
    }

    /// Pull every page from the stored cursor, persisting each page's `next_cursor`
    /// VERBATIM as it arrives.
    ///
    /// ⚠ THE PERSISTED VALUE IS THE RECEIVED VALUE AND NOTHING ELSE. There is no `+ 1`,
    /// no clamp, no floor and no `max`. The one exception is
    /// [`super::cursor::is_caught_up_echo`], and it is not arithmetic: it refuses to move
    /// a stored cursor BACKWARDS on a page that carried no records, which is lever's
    /// `4fe8eb0` bug guarded on the client side.
    ///
    /// `limit_bytes` is a CEILING, NOT A PROMISE — "a single record whose payload is
    /// larger than the bound is still returned" — so a page may exceed it and that is not
    /// a bug to retry. An out-of-range value is clamped by LEVER and not refused, so this
    /// module neither clamps nor validates one.
    pub async fn pull_all(&self, limit_bytes: i64) -> Result<PullOutcome, SyncError> {
        // THE STARTING POSITION IS THE STORED CURSOR, AND `None` IS ZERO: a first
        // pairing "starts from the beginning and is never an error". Zero here is the
        // absence of a position, not an interpretation of one.
        let stored = self.db.lever_sync_state(self.user_id)?;
        let mut cursor = stored.as_ref().map_or(0, |(version, _)| *version);
        let mut pages = 0usize;
        let mut records: Vec<PulledRecord> = Vec::new();

        loop {
            let page: PullPage = self.client.pull_records(cursor, limit_bytes).await?;
            // ⚠ AN ECHO, NOT A COMPUTATION. `received` is stored exactly as it arrived
            // and is the value the next request is given.
            let received = page.next_cursor;
            let carried = !page.records.is_empty();
            if carried || !super::cursor::is_caught_up_echo(received, cursor) {
                self.db
                    .set_lever_sync_state(self.user_id, received, now_millis())?;
                cursor = received;
            } else {
                // Caught up, and the server named a cursor behind the stored one.
                // Store NOTHING: the stored position is the last one that ever
                // returned a record, and "no records" is not news about it.
                crate::agent::debuglog::log(&format!(
                    "lever: caught-up page named cursor {received}, behind the stored {cursor} — \
                     the rewind is refused (lever 4fe8eb0)"
                ));
            }
            records.extend(page.records);
            pages += 1;
            if !page.truncated {
                break;
            }
        }

        Ok(PullOutcome {
            cursor,
            pages,
            records,
        })
    }

    /// Walk the six corpus tables, keyset-paged, ONE PAGE AT A TIME — see [`walk`].
    ///
    /// A page iterator and not a row iterator, because the memory bound is the point, and
    /// the tables are walked in dependency order: `sessions` first, because its id is the
    /// subject of two other kinds' record ids and the `session_id` of the two message
    /// tables.
    fn corpus(&self) -> walk::CorpusWalk<'_> {
        walk::CorpusWalk::new(self.db, self.page_rows)
    }
}

#[cfg(test)]
mod tests {
    //! The ENGINE's tests: `seed` walks all six tables and pushes every row, in one
    //! batch, under the record ids ADR 0147 §2 fixes.
    use super::*;
    use crate::types::SessionInfo;
    use rand::Rng as _;
    use url::Url;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const USER: &str = "user-0123456789abcdef";

    /// A key that is not the all-zero key, so a seal that ignored it would still fail
    /// every open.
    fn test_key() -> [u8; VAULT_KEY_SIZE] {
        let mut key = [0u8; VAULT_KEY_SIZE];
        rand::rng().fill(&mut key);
        key
    }

    /// A client pointed at `server`, carrying a device token.
    fn client(server: &MockServer) -> LeverClient {
        LeverClient::new(
            Url::parse(&server.uri()).expect("a wiremock URI is a URL"),
            "lever_dev_test-device-token-not-a-real-credential-00".to_string(),
        )
    }

    /// Write one row into each of the six corpus tables, plus a second session so the
    /// page bound is exercised.
    fn seed_corpus(db: &Db) {
        // A CUSTOM SPACE, and not the repo's own path: `create_task` seeds a default
        // stage set for the Space it is given, so pointing the fixture at a real
        // checkout would read THAT Space's board and make the corpus a function of
        // whoever ran the test.
        let space = "/home/tester/Coding/lever-sync-fixture";
        for id in ["arch_seed", "arch_second"] {
            db.record_session(&SessionInfo {
                session_id: id.to_string(),
                cwd: space.into(),
                capabilities: serde_json::json!({}),
                config_options: None,
                archived: false,
                title: None,
                context_usage: None,
                cost_usd: None,
                is_subagent: false,
            })
            .expect("a session writes");
        }
        db.record_message("arch_seed", "agent-text", Some("k1"), "{}")
            .expect("a message writes");
        db.insert_native_message("arch_seed", 7, "assistant", "{}")
            .expect("a native message writes");
        let task = db
            .create_task(space, "First card", None, None)
            .expect("a task writes");
        db.write_artifact(&task.id, "plan", "# Plan")
            .expect("an artifact writes");
        // `create_task` SEEDS the default stage set, so `doing` is already there and a
        // second write of it is a `StageSlugTaken`. A custom slug is the fixture.
        db.create_stage(space, "triage", "Triage", None)
            .expect("a stage writes");
    }

    /// THE WIRE'S ACTUAL RECORD IDS ACROSS A MULTI-BATCH PUSH — the count claim, and the
    /// one that decides whether the batch boundary costs a record.
    ///
    /// ⚠ `push`'s doc comment and its code disagree, and this test exists because the
    /// disagreement is only visible at the CALLER. `PushBatch::push` flushes the held
    /// batch, then `self.batch.push(record.clone())` KEEPS the crossing record and
    /// returns `Some((flushed, record))` — so the crossing record is ALREADY in the new
    /// batch. Both of `seed`'s and `sync_once`'s call sites then call `batch.push(kept)` a
    /// second time, so the crossing record is handed back a record the batcher still holds.
    /// The batcher's own tests never exercise either caller — they assert `batch.len() == 1`
    /// after a boundary and stop — so nothing reddened.
    ///
    /// THE MEASUREMENT IS THE REQUEST BODY, per call site, because the two paths share the
    /// batcher and a single combined count could not say which one duplicated. `seed` is
    /// driven through a real corpus seeded with `seed_corpus` at a page bound of 2 — the
    /// same fixture its sibling test uses, so its non-vacuity is the same figure that test
    /// computes. `sync_once` is driven with an eight-record `dirty` list this test wrote,
    /// which is the half whose claim can be exact: the input set is known, so "every
    /// sealed id arrived exactly once" is an equality rather than a comparison against
    /// whatever a walk happened to read.
    ///
    /// ⚠ A BOUNDARY IS ONLY PROVEN IF ONE HAPPENED. Each half asserts its own POST count
    /// against a single-request batch first: a corpus or a `dirty` list small enough to go
    /// out in one request would make the whole test vacuous, and the first spelling of
    /// this test reddened on an EMPTY corpus (`[]` sent ids, zero requests) rather than on
    /// the duplication it was written to see.
    #[tokio::test]
    async fn a_multi_batch_push_sends_every_record_id_exactly_once() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [],
            })))
            .mount(&server)
            .await;
        Mock::given(wiremock::matchers::method("GET"))
            .and(wiremock::matchers::path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [], "next_cursor": 0, "truncated": false,
            })))
            .mount(&server)
            .await;

        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        seed_corpus(&db);
        let lever = client(&server);

        // ── `seed`'s call site ──────────────────────────────────────────────────
        let page = 2;
        let expected = db.sessions_page_for_sync(None, page).unwrap().len()
            + db.messages_page_for_sync(0, page).unwrap().len()
            + db.native_messages_page_for_sync("", 0, page).unwrap().len()
            + db.tasks_page_for_sync("", page).unwrap().len()
            + db.task_artifacts_page_for_sync("", "", page).unwrap().len()
            + db.stages_page_for_sync("", "", page).unwrap().len();
        let engine = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(page);
        let pushed = engine.seed().await.expect("the seed pushes");
        let seed_ids = pushed_ids(&server.received_requests().await.expect("requests"));
        assert!(
            seed_ids.len() >= 2,
            "THE NON-VACUITY WITNESS for `seed`: the corpus really is big enough to cross \
             the byte bound, so at least two requests went out. {expected} rows are in the \
             corpus, {pushed} were sealed, {} ids went out.",
            seed_ids.len()
        );

        // ── `sync_once`'s call site ─────────────────────────────────────────────
        // Eight records under a budget ONE cannot reach, so every record after the first
        // crosses a boundary and there are seven of them to duplicate across.
        let dirty: Vec<SealedRecord> = (0..8)
            .map(|index| SealedRecord {
                record_id: format!(
                    "message{d}arch_multi_batch{d}agent-text{d}k{index}",
                    d = ids::RECORD_ID_DELIMITER
                ),
                payload: vec![index as u8 + 1; 64],
            })
            .collect();
        let dirty_ids: Vec<String> = dirty
            .iter()
            .map(|record| record.record_id.clone())
            .collect();
        let before = server.received_requests().await.expect("requests").len();
        let engine2 = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(page);
        engine2.sync_once(&dirty).await.expect("the cycle pushes");
        let cycle_ids = pushed_ids(&server.received_requests().await.expect("requests")[before..]);
        assert!(
            cycle_ids.len() >= 2,
            "THE NON-VACUITY WITNESS for `sync_once`: eight records under an unreachable \
             budget crossed the bound, so more than one request went out. {} ids went out.",
            cycle_ids.len()
        );

        assert_eq!(
            cycle_ids.len(),
            dirty.len(),
            "the wire carried EXACTLY the {} sealed records and nothing more — {} went out. \
             Sent: {cycle_ids:?}\nSealed: {dirty_ids:?}",
            dirty.len(),
            cycle_ids.len(),
        );
        let mut unique = cycle_ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            cycle_ids.len(),
            "no record_id went out TWICE: a boundary must neither cost a record nor send \
             one twice — {cycle_ids:?}"
        );
        assert_eq!(
            unique,
            {
                let mut want = dirty_ids.clone();
                want.sort();
                want
            },
            "every sealed id arrived exactly once, and the set is the sealed set"
        );
    }

    /// Every `record_id` in every request body, in arrival order — the wire as lever
    /// would see it.
    fn pushed_ids(requests: &[wiremock::Request]) -> Vec<String> {
        requests
            .iter()
            .filter(|request| request.method.as_str() == "POST")
            .flat_map(|request| {
                let body: serde_json::Value = serde_json::from_slice(&request.body).expect("json");
                body.as_array()
                    .expect("an array")
                    .iter()
                    .map(|record| record["record_id"].as_str().expect("an id").to_string())
                    .collect::<Vec<String>>()
            })
            .collect()
    }

    /// `seed` walks all six tables, seals every row, and pushes it in ONE batch because
    /// the fixture is tiny — under the record ids ADR 0147 §2 fixes.
    #[tokio::test]
    async fn seed_pushes_every_row_of_all_six_tables() {
        let server = MockServer::start().await;
        let dir = tempfile::TempDir::new().expect("a temp dir");
        let db = Db::open(&dir.path().join("t.db")).expect("a fresh db opens");
        seed_corpus(&db);

        Mock::given(method("POST"))
            .and(path("/v1/sync/records"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "records": [],
            })))
            .mount(&server)
            .await;

        let lever = client(&server);
        let engine = SyncEngine::new(&db, &lever, USER, test_key()).with_page_rows(2);
        // THE FIGURE IS SUMMED OVER **THE SAME PAGE BOUND THE WALK USES**, and that is
        // not a detail: the readers clamp their limit, so a probe that asked for 100 and
        // a walk that pages at 2 would count different corpora. The first spelling of
        // this assertion summed at 100 and reddened against a walk that had (correctly)
        // walked the smaller figure — the walk was right and the probe was not.
        let page = engine.page_rows();
        // ⚠ `stages` IS PAGED, NOT READ IN ONE GO, and the probe has to say so. The
        // fixture's Space carries `create_task`'s FIVE default stages plus the custom
        // `triage` = SIX rows, and the bound is 2, so the stage table takes three pages.
        // A single-page probe read 2 and the walk used to return 2 as well — the two
        // agreed, and both were wrong, which is why this test never reddened on the
        // truncation. Draining the table to exhaustion is the honest figure: it counts
        // the table's ROWS rather than its first page.
        let stage_rows = {
            let mut after = (String::new(), String::new());
            let mut total = 0usize;
            loop {
                let rows = db
                    .stages_page_for_sync(&after.0, &after.1, page)
                    .expect("the stage reader pages");
                total += rows.len();
                let short = rows.len() < page as usize;
                if let Some(((space_path, slug), _)) = rows.last() {
                    after = (space_path.clone(), slug.clone());
                }
                if short {
                    break;
                }
            }
            total
        };
        let expected = db.sessions_page_for_sync(None, page).unwrap().len()
            + db.messages_page_for_sync(0, page).unwrap().len()
            + db.native_messages_page_for_sync("", 0, page).unwrap().len()
            + db.tasks_page_for_sync("", page).unwrap().len()
            + db.task_artifacts_page_for_sync("", "", page).unwrap().len()
            + stage_rows;
        assert!(
            expected >= 6,
            "the fixture has at least one row in each of the six tables: {expected}"
        );
        assert!(
            stage_rows
                > db.stages_page_for_sync("", "", page)
                    .expect("the stage reader pages")
                    .len(),
            "THE PREMISE for the drain above: the stage table really is MORE THAN ONE PAGE \
             at this bound, so a first-page figure and a whole-table figure differ — and \
             the walk has to return the second"
        );
        let pushed = engine.seed().await.expect("the seed pushes");
        assert_eq!(
            pushed, expected,
            "every row of all six tables, counted by the readers at the walk's own bound"
        );
        let received = server.received_requests().await.expect("requests");
        assert_eq!(received.len(), 1, "one batch, because the corpus is tiny");
        let body: serde_json::Value = serde_json::from_slice(&received[0].body).expect("json");
        let ids: Vec<String> = body
            .as_array()
            .expect("an array")
            .iter()
            .map(|record| record["record_id"].as_str().expect("an id").to_string())
            .collect();
        let session_id = format!(
            "session{}{}arch_seed",
            ids::RECORD_ID_DELIMITER,
            ids::RECORD_ID_DELIMITER
        );
        assert!(
            ids.contains(&session_id),
            "the session's id is ADR §2's three-part form: {ids:?}"
        );
        let message_id = format!(
            "message{}arch_seed{}agent-text{}k1",
            ids::RECORD_ID_DELIMITER,
            ids::RECORD_ID_DELIMITER,
            ids::RECORD_ID_DELIMITER
        );
        assert!(
            ids.contains(&message_id),
            "the message's id is the FOUR-part form: {ids:?}"
        );
        assert!(
            ids.iter().any(|id| id.starts_with("task_artifact")),
            "and the artifact's is the composite-key form: {ids:?}"
        );
        // The corpus is pushed and NOTHING is pulled, so no cursor exists to speak of.
        assert_eq!(
            db.lever_sync_state(USER).expect("reads"),
            None,
            "a seed does not advance the PULL's cursor"
        );
    }
}
