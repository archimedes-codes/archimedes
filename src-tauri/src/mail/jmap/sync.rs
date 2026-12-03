//! Read-side JMAP operations: mailboxes, identities, bootstrap/delta sync,
//! thread fetch, and search.

use chrono::{DateTime, SecondsFormat};
use serde_json::{json, Value};

use super::client::{method, reference, response_args, JmapClient, CORE, SUBMISSION};
use super::parse::{
    email_properties, parse_emails, parse_identity, parse_mailbox, parse_threads, string_list,
};
use crate::mail::error::MailError;
use crate::mail::provider::{SyncChangesOutcome, SyncDelta};
use crate::mail::types::{MailIdentity, Mailbox, RawMailMessage, SearchHit};

const MAX_SYNC_CHANGE_PAGES: usize = 5;

fn rfc3339(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn state(v: &Value, key: &str) -> Result<String, MailError> {
    v[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| MailError::Protocol(format!("response lacks {key}")))
}

fn mailboxes_of(list: &Value, account: &str) -> Vec<Mailbox> {
    list.as_array()
        .map(|a| a.iter().filter_map(|m| parse_mailbox(m, account)).collect())
        .unwrap_or_default()
}

impl JmapClient {
    pub async fn mailbox_get(&self) -> Result<(String, Vec<Mailbox>), MailError> {
        let acc = self.account_id()?;
        let r = self
            .mail_call(vec![method(
                "Mailbox/get",
                json!({"accountId": acc, "ids": null}),
                "c0",
            )])
            .await?;
        let a = response_args(&r, "c0")?;
        Ok((
            state(a, "state")?,
            mailboxes_of(&a["list"], &self.local_account_id),
        ))
    }

    pub async fn identities(&self) -> Result<Vec<MailIdentity>, MailError> {
        if !self.session.supports_submission() {
            return Ok(Vec::new());
        }
        let acc = self.session.submission_account_id()?;
        let r = self
            .call_jmap(
                &[CORE, SUBMISSION],
                vec![method(
                    "Identity/get",
                    json!({"accountId": acc, "ids": null}),
                    "c0",
                )],
            )
            .await?;
        let list = &response_args(&r, "c0")?["list"];
        Ok(list
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| parse_identity(i, &self.local_account_id))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// `Email/get` with full properties, chunked by `maxObjectsInGet`.
    pub async fn fetch_emails(&self, ids: &[String]) -> Result<Vec<RawMailMessage>, MailError> {
        let acc = self.account_id()?;
        let mut out = vec![];
        for chunk in self.get_chunks(ids) {
            let args = json!({
                "accountId": acc, "ids": chunk, "properties": email_properties(),
                "fetchAllBodyValues": true,
            });
            let r = self
                .mail_call(vec![method("Email/get", args, "c0")])
                .await?;
            out.extend(parse_emails(&response_args(&r, "c0")?["list"])?);
        }
        Ok(out)
    }

    /// Pages `Email/query` with `collapseThreads` up to `max_threads` ids.
    ///
    /// `maxObjectsInGet` caps the ids in ONE `/get` call (RFC 8620 §2) — it never
    /// capped a query total, and conflating the two is what made bootstrap
    /// silently stop at one page. A server MAY clamp a `limit` it finds too large
    /// and echo the smaller value back (§5.5), so the total is requested and then
    /// walked by `position` until a page comes back empty.
    async fn query_thread_ids(
        &self,
        acc: &str,
        since_ms: i64,
        max_threads: u32,
    ) -> Result<Vec<String>, MailError> {
        let want = (max_threads as usize).max(1);
        let mut ids = Vec::new();
        let mut position = 0usize;
        // A non-empty page always advances `ids` by at least one, so `want`
        // iterations is the worst case: the loop cannot spin on a server that
        // ignores `position` and replays the same window.
        for _ in 0..want {
            if ids.len() >= want {
                break;
            }
            let r = self
                .mail_call(vec![method(
                    "Email/query",
                    json!({
                        "accountId": acc,
                        "filter": {"after": rfc3339(since_ms)},
                        "sort": [{"property": "receivedAt", "isAscending": false}],
                        "collapseThreads": true,
                        "position": position,
                        "limit": want - ids.len(),
                    }),
                    "c1",
                )])
                .await?;
            let page = string_list(&response_args(&r, "c1")?["ids"]);
            if page.is_empty() {
                break;
            }
            position += page.len();
            ids.extend(page);
        }
        ids.truncate(want);
        Ok(ids)
    }

    pub async fn bootstrap_sync(
        &self,
        since_ms: i64,
        max_threads: u32,
    ) -> Result<SyncDelta, MailError> {
        let acc = self.account_id()?;
        // Captured BEFORE the query so a change that races it lands in the next delta.
        let head = self
            .mail_call(vec![
                method(
                    "Email/get",
                    json!({"accountId": acc, "ids": [], "properties": ["id"]}),
                    "c4",
                ),
                method("Mailbox/get", json!({"accountId": acc, "ids": null}), "c0"),
            ])
            .await?;
        let mbx = response_args(&head, "c0")?;
        let email_state = state(response_args(&head, "c4")?, "state")?;

        let thread_ids = self.query_thread_ids(acc, since_ms, max_threads).await?;
        // Thread/get is where maxObjectsInGet DOES apply, so the ids are chunked.
        // The empty case keeps its single call: the state it returns is the
        // `sinceState` of the next delta sync and must not be an empty string.
        let chunks: Vec<Vec<String>> = if thread_ids.is_empty() {
            vec![Vec::new()]
        } else {
            self.get_chunks(&thread_ids)
                .map(<[String]>::to_vec)
                .collect()
        };
        let mut thread_email_map = Vec::new();
        let mut thread_state = String::new();
        for chunk in chunks {
            let r = self
                .mail_call(vec![
                    method(
                        "Email/get",
                        json!({"accountId": acc, "ids": chunk, "properties": ["threadId"]}),
                        "c2",
                    ),
                    method(
                        "Thread/get",
                        json!({"accountId": acc,
                               "#ids": reference("c2", "Email/get", "/list/*/threadId")}),
                        "c3",
                    ),
                ])
                .await?;
            let threads = response_args(&r, "c3")?;
            thread_state = state(threads, "state")?;
            thread_email_map.extend(parse_threads(&threads["list"]));
        }

        let ids: Vec<String> = thread_email_map
            .iter()
            .flat_map(|(_, e)| e.clone())
            .collect();
        let upserted_messages = self.fetch_emails(&ids).await?;
        Ok(SyncDelta {
            mailbox_state: state(mbx, "state")?,
            thread_state,
            email_state,
            upserted_mailboxes: mailboxes_of(&mbx["list"], &self.local_account_id),
            destroyed_mailbox_ids: vec![],
            upserted_messages,
            destroyed_email_ids: vec![],
            thread_email_map,
        })
    }

    pub async fn sync_changes(
        &self,
        mailbox_state: &str,
        thread_state: &str,
        email_state: &str,
    ) -> Result<SyncChangesOutcome, MailError> {
        let acc = self.account_id()?;
        let max_changes = self.session.max_objects_in_get().max(1);
        let mut cur_mb = mailbox_state.to_string();
        let mut cur_th = thread_state.to_string();
        let mut cur_em = email_state.to_string();

        let mut upserted_mailboxes = Vec::new();
        let mut destroyed_mailbox_ids = Vec::new();
        let mut upserted_messages = Vec::new();
        let mut destroyed_email_ids = Vec::new();
        let mut thread_email_map = Vec::new();

        for page in 0..MAX_SYNC_CHANGE_PAGES {
            let get = |name: &str, src: &str, kind: &str, path: &str, props: Option<Value>| {
                let mut a = json!({"accountId": acc, "#ids": reference(src, kind, path)});
                if let Some(p) = props {
                    a["properties"] = p;
                }
                method(name, a, "")
            };
            let ch = |name: &str, since: &str| {
                method(
                    name,
                    json!({"accountId": acc, "sinceState": since, "maxChanges": max_changes}),
                    "",
                )
            };
            let mut calls = vec![
                ("c0", ch("Mailbox/changes", &cur_mb)),
                (
                    "c1",
                    get("Mailbox/get", "c0", "Mailbox/changes", "/created", None),
                ),
                (
                    "c2",
                    get("Mailbox/get", "c0", "Mailbox/changes", "/updated", None),
                ),
                ("c3", ch("Thread/changes", &cur_th)),
                (
                    "c4",
                    get("Thread/get", "c3", "Thread/changes", "/created", None),
                ),
                (
                    "c5",
                    get("Thread/get", "c3", "Thread/changes", "/updated", None),
                ),
                ("c6", ch("Email/changes", &cur_em)),
            ];
            let props = Some(email_properties());
            for (id, p) in [("c7", "/created"), ("c8", "/updated")] {
                let mut c = get("Email/get", "c6", "Email/changes", p, props.clone());
                c[1]["fetchAllBodyValues"] = json!(true);
                calls.push((id, c));
            }
            let calls = calls
                .into_iter()
                .map(|(id, mut c)| {
                    c[2] = json!(id);
                    c
                })
                .collect();
            let r = self.mail_call(calls).await?;
            let cannot = r
                .iter()
                .any(|x| x[0] == "error" && x[1]["type"] == "cannotCalculateChanges");
            if cannot {
                return Ok(SyncChangesOutcome::NeedsFullResync);
            }
            let (mc, tc, ec) = (
                response_args(&r, "c0")?,
                response_args(&r, "c3")?,
                response_args(&r, "c6")?,
            );
            let changed = ["created", "updated"]
                .iter()
                .map(|k| ec[*k].as_array().map_or(0, Vec::len))
                .sum::<usize>();
            if changed > max_changes {
                return Ok(SyncChangesOutcome::NeedsFullResync);
            }
            upserted_mailboxes.extend(mailboxes_of(
                &response_args(&r, "c1")?["list"],
                &self.local_account_id,
            ));
            upserted_mailboxes.extend(mailboxes_of(
                &response_args(&r, "c2")?["list"],
                &self.local_account_id,
            ));
            destroyed_mailbox_ids.extend(string_list(&mc["destroyed"]));
            upserted_messages.extend(parse_emails(&response_args(&r, "c7")?["list"])?);
            upserted_messages.extend(parse_emails(&response_args(&r, "c8")?["list"])?);
            destroyed_email_ids.extend(string_list(&ec["destroyed"]));
            thread_email_map.extend(parse_threads(&response_args(&r, "c4")?["list"]));
            thread_email_map.extend(parse_threads(&response_args(&r, "c5")?["list"]));

            let next_mb = state(mc, "newState")?;
            let next_th = state(tc, "newState")?;
            let next_em = state(ec, "newState")?;
            let has_more = [mc, tc, ec].iter().any(|c| c["hasMoreChanges"] == true);
            let stalled = next_mb == cur_mb && next_th == cur_th && next_em == cur_em;
            cur_mb = next_mb;
            cur_th = next_th;
            cur_em = next_em;

            if !has_more {
                return Ok(SyncChangesOutcome::Delta(SyncDelta {
                    mailbox_state: cur_mb,
                    thread_state: cur_th,
                    email_state: cur_em,
                    upserted_mailboxes,
                    destroyed_mailbox_ids,
                    upserted_messages,
                    destroyed_email_ids,
                    thread_email_map,
                }));
            }
            if stalled || page + 1 == MAX_SYNC_CHANGE_PAGES {
                return Ok(SyncChangesOutcome::NeedsFullResync);
            }
        }
        Ok(SyncChangesOutcome::NeedsFullResync)
    }

    pub async fn fetch_thread(&self, thread_id: &str) -> Result<Vec<RawMailMessage>, MailError> {
        let acc = self.account_id()?;
        let r = self
            .mail_call(vec![method(
                "Thread/get",
                json!({"accountId": acc, "ids": [thread_id]}),
                "c0",
            )])
            .await?;
        let threads = parse_threads(&response_args(&r, "c0")?["list"]);
        let ids = threads
            .into_iter()
            .next()
            .map(|(_, e)| e)
            .ok_or_else(|| MailError::NotFound(format!("thread {thread_id}")))?;
        self.fetch_emails(&ids).await
    }

    pub async fn search(
        &self,
        query: &str,
        mailbox_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<SearchHit>, MailError> {
        let acc = self.account_id()?;
        let clamped_limit = (limit as usize).clamp(1, self.session.max_objects_in_get().max(1));
        let mut filter = json!({"text": query});
        if let Some(m) = mailbox_id {
            filter["inMailbox"] = json!(m);
        }
        let calls = vec![
            method(
                "Email/query",
                json!({"accountId": acc, "filter": filter, "limit": clamped_limit, "collapseThreads": true,
                       "sort": [{"property": "receivedAt", "isAscending": false}]}),
                "c0",
            ),
            method(
                "SearchSnippet/get",
                json!({"accountId": acc, "filter": filter,
                       "#emailIds": reference("c0", "Email/query", "/ids")}),
                "c1",
            ),
            method(
                "Email/get",
                json!({"accountId": acc, "#ids": reference("c0", "Email/query", "/ids"),
                       "properties": ["threadId"]}),
                "c2",
            ),
        ];
        let r = self.mail_call(calls).await?;
        let ids = string_list(&response_args(&r, "c0")?["ids"]);
        let snippets = &response_args(&r, "c1")?["list"];
        let emails = &response_args(&r, "c2")?["list"];
        let find = |list: &Value, key: &str, id: &str| -> Value {
            list.as_array()
                .and_then(|a| a.iter().find(|x| x[key] == id).cloned())
                .unwrap_or(Value::Null)
        };
        Ok(ids
            .into_iter()
            .map(|id| {
                let sn = find(snippets, "emailId", &id);
                SearchHit {
                    thread_id: find(emails, "id", &id)["threadId"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    subject_snippet: sn["subject"].as_str().map(str::to_string),
                    preview_snippet: sn["preview"].as_str().map(str::to_string),
                    email_id: id,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::client::test_support::*;
    use super::super::mock_server::{method_args, mount_paging, recorded_method_calls, MockJmap};
    use super::*;
    use wiremock::matchers::{body_string_contains, method as http_method, path};
    use wiremock::{Mock, MockServer};

    fn email(id: &str, thread: &str) -> Value {
        json!({"id": id, "threadId": thread, "mailboxIds": {"inbox": true},
               "keywords": {"$seen": true}, "from": [{"name": "A", "email": "a@x.com"}],
               "subject": "Hi", "receivedAt": "2024-01-02T03:04:05Z", "preview": "p",
               "bodyValues": {"1": {"value": "body"}}, "textBody": [{"partId": "1", "type": "text/plain"}],
               "header:List-Id:asText": "<l.x.com>"})
    }

    #[tokio::test]
    async fn bootstrap_chains_result_references_and_respects_since_and_limit() {
        let server = MockServer::start().await;
        // Harness session advertises maxObjectsInGet = 2; the request below asks
        // for 500 threads, so `"limit":500` is the proof the capability no longer
        // caps the query total.
        let c = client(&server, FakeTokens::new()).await;
        // since_ms 1_700_000_000_000 = 2023-11-14T22:13:20Z
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Mailbox/get"))
            .respond_with(api_ok(json!([
                ["Email/get", {"state": "e-s1", "list": []}, "c4"],
                ["Mailbox/get", {"state": "m1", "list": [{"id": "inbox", "name": "Inbox", "role": "inbox", "sortOrder": 1, "totalEmails": 3}]}, "c0"]
            ])))
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"position\":0"))
            .and(body_string_contains("2023-11-14T22:13:20Z"))
            .and(body_string_contains("\"collapseThreads\":true"))
            .and(body_string_contains("\"limit\":500"))
            .respond_with(api_ok(json!([
                ["Email/query", {"queryState": "q1", "ids": ["e1"]}, "c1"]
            ])))
            .expect(1)
            .mount(&server)
            .await;
        // Second page is empty: the query is exhausted at one thread.
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"position\":1"))
            .respond_with(api_ok(json!([
                ["Email/query", {"queryState": "q1", "ids": []}, "c1"]
            ])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Thread/get"))
            .and(body_string_contains("\"resultOf\":\"c2\""))
            .respond_with(api_ok(json!([
                ["Email/get", {"list": [{"id": "e1", "threadId": "t1"}]}, "c2"],
                ["Thread/get", {"state": "t-s1", "list": [{"id": "t1", "emailIds": ["e1", "e2"]}]}, "c3"]
            ])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("fetchAllBodyValues"))
            .respond_with(api_ok(json!([
                ["Email/get", {"state": "e-s1", "list": [email("e1", "t1"), email("e2", "t1")]}, "c0"]
            ])))
            .mount(&server)
            .await;
        let d = c.bootstrap_sync(1_700_000_000_000, 500).await.unwrap();
        assert_eq!(
            (d.mailbox_state.as_str(), d.thread_state.as_str()),
            ("m1", "t-s1")
        );
        assert_eq!(d.email_state, "e-s1");
        assert_eq!(d.upserted_mailboxes[0].account_id, "acc");
        assert_eq!(d.upserted_messages.len(), 2);
        assert_eq!(d.upserted_messages[0].list_id.as_deref(), Some("<l.x.com>"));
        assert_eq!(d.upserted_messages[0].text_body.as_deref(), Some("body"));
        assert!(d.upserted_messages[0].is_seen);
        assert_eq!(
            d.thread_email_map,
            vec![("t1".to_string(), vec!["e1".to_string(), "e2".to_string()])]
        );
    }

    fn empty_get(name: &str, id: &str) -> Value {
        json!([name, {"list": []}, id])
    }

    /// The paging shape: `maxObjectsInGet` (which caps one `/get` call) is 100
    /// while the user asked for 500 threads. The two numbers are unrelated, and
    /// conflating them is what silently truncated bootstrap to one page.
    const QUERY_PAGE: usize = 100;
    const BOOTSTRAP_TOTAL: usize = 500;

    /// A server that clamps every `Email/query` `limit` to [`QUERY_PAGE`] ids, as
    /// RFC 8620 §5.5 permits, and windows by the `position` argument.
    #[tokio::test]
    async fn bootstrap_requests_configured_total_and_pages_until_exhausted() {
        let server = MockServer::start().await;
        // maxObjectsInGet caps the ids in ONE /get call; it is not a ceiling on
        // how many threads the user asked to bootstrap.
        let c = mount_paging(
            &server,
            QUERY_PAGE,
            MockJmap::new(BOOTSTRAP_TOTAL, QUERY_PAGE),
        )
        .await;

        let d = c.bootstrap_sync(1_700_000_000_000, 500).await.unwrap();

        // The whole configured total arrives, not one clamped page of it.
        assert_eq!(d.thread_email_map.len(), BOOTSTRAP_TOTAL);
        assert_eq!(d.upserted_messages.len(), BOOTSTRAP_TOTAL);
        assert_eq!(
            (d.email_state.as_str(), d.thread_state.as_str()),
            ("e-s1", "t-s1")
        );

        let calls = recorded_method_calls(&server).await;
        let queries: Vec<(u64, u64)> = method_args(&calls, "Email/query")
            .iter()
            .map(|a| {
                (
                    a["position"].as_u64().unwrap_or(u64::MAX),
                    a["limit"].as_u64().unwrap_or(0),
                )
            })
            .collect();
        // The FIRST page already asks for the configured 500, not the capability's
        // 100, and every later page resumes where the previous one stopped.
        assert_eq!(queries[0], (0, 500));
        assert_eq!(queries.len(), BOOTSTRAP_TOTAL / QUERY_PAGE);
        assert!(
            queries
                .windows(2)
                .all(|w| w[1].0 == w[0].0 + QUERY_PAGE as u64),
            "every page must resume at the previous page's end: {queries:?}"
        );
        // Thread/get IS governed by maxObjectsInGet, so it runs once per chunk and
        // each chunk's literal id list stays inside the capability. (Thread/get
        // itself carries a `#ids` reference, so the chunk size is read from the
        // Email/get whose /list/*/threadId it consumes; the leading zero-id probe
        // that captures email_state is not a chunk.)
        let thread_gets = method_args(&calls, "Thread/get").len();
        // The chunked lookup is the Email/get that asks for threadId WITHOUT
        // fetching bodies; the state probe (empty ids) and the final full fetch
        // (fetchAllBodyValues) are both something else.
        let is_thread_id_chunk = |a: &Value| {
            !a["fetchAllBodyValues"].is_boolean()
                && a["properties"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|v| v == "threadId"))
        };
        let chunks: Vec<usize> = method_args(&calls, "Email/get")
            .iter()
            .filter(|a| is_thread_id_chunk(a))
            .map(|a| a["ids"].as_array().map_or(0, Vec::len))
            .collect();
        assert_eq!(chunks.iter().sum::<usize>(), BOOTSTRAP_TOTAL);
        assert!(
            chunks.iter().all(|n| *n <= QUERY_PAGE),
            "the threadId lookup must stay under maxObjectsInGet: {chunks:?}"
        );
        assert_eq!(
            thread_gets,
            chunks.len(),
            "one Thread/get per chunk, each within the capability"
        );
    }

    #[tokio::test]
    async fn sync_changes_merges_delta() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Email/changes"))
            .respond_with(api_ok(json!([
                ["Mailbox/changes", {"newState": "m2", "destroyed": ["old"], "hasMoreChanges": false}, "c0"],
                empty_get("Mailbox/get", "c1"), empty_get("Mailbox/get", "c2"),
                ["Thread/changes", {"newState": "t2", "hasMoreChanges": false}, "c3"],
                ["Thread/get", {"list": [{"id": "t9", "emailIds": ["e9"]}]}, "c4"],
                empty_get("Thread/get", "c5"),
                ["Email/changes", {"newState": "e2", "destroyed": ["gone"], "hasMoreChanges": false}, "c6"],
                ["Email/get", {"list": [email("e9", "t9")]}, "c7"],
                empty_get("Email/get", "c8")
            ])))
            .mount(&server)
            .await;
        let SyncChangesOutcome::Delta(d) = c.sync_changes("m1", "t1", "e1").await.unwrap() else {
            panic!("expected delta");
        };
        assert_eq!(
            (
                d.mailbox_state.as_str(),
                d.thread_state.as_str(),
                d.email_state.as_str()
            ),
            ("m2", "t2", "e2")
        );
        assert_eq!(d.destroyed_mailbox_ids, vec!["old"]);
        assert_eq!(d.destroyed_email_ids, vec!["gone"]);
        assert_eq!(d.upserted_messages[0].id, "e9");
        assert_eq!(d.thread_email_map[0].0, "t9");
    }

    #[tokio::test]
    async fn sync_changes_cannot_calculate_changes_needs_full_resync() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .respond_with(api_ok(json!([
                ["Mailbox/changes", {"newState": "m2", "hasMoreChanges": false}, "c0"],
                ["error", {"type": "cannotCalculateChanges"}, "c6"]
            ])))
            .mount(&server)
            .await;
        assert_eq!(
            c.sync_changes("m1", "t1", "e1").await.unwrap(),
            SyncChangesOutcome::NeedsFullResync
        );
    }

    #[tokio::test]
    async fn search_pairs_ids_with_snippets_and_threads() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"inMailbox\":\"inbox\""))
            .and(body_string_contains("SearchSnippet/get"))
            .respond_with(api_ok(json!([
                ["Email/query", {"ids": ["e1"]}, "c0"],
                ["SearchSnippet/get", {"list": [{"emailId": "e1", "subject": "<mark>Hi</mark>", "preview": null}]}, "c1"],
                ["Email/get", {"list": [{"id": "e1", "threadId": "t1"}]}, "c2"]
            ])))
            .mount(&server)
            .await;
        let hits = c.search("hi", Some("inbox"), 10).await.unwrap();
        assert_eq!(hits[0].thread_id, "t1");
        assert_eq!(hits[0].subject_snippet.as_deref(), Some("<mark>Hi</mark>"));
        assert_eq!(hits[0].preview_snippet, None);
    }

    #[tokio::test]
    async fn identities_uses_submission_capability_and_parses_fields() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("urn:ietf:params:jmap:submission"))
            .and(body_string_contains("Identity/get"))
            .respond_with(api_ok(json!([
                ["Identity/get", {"list": [{
                    "id": "id1",
                    "name": "Alice",
                    "email": "alice@example.com",
                    "replyTo": [{"name": "Reply", "email": "reply@example.com"}],
                    "textSignature": "-- Alice",
                    "htmlSignature": "<p>Alice</p>",
                    "mayDelete": true
                }]}, "c0"]
            ])))
            .mount(&server)
            .await;
        let ids = c.identities().await.unwrap();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].id, "id1");
        assert_eq!(ids[0].account_id, "acc");
        assert_eq!(ids[0].name, "Alice");
        assert_eq!(ids[0].email, "alice@example.com");
        assert_eq!(ids[0].reply_to.len(), 1);
        assert!(ids[0].may_delete);
    }

    #[tokio::test]
    async fn fetch_thread_chunks_emails_by_max_objects_in_get() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Thread/get"))
            .respond_with(api_ok(json!([
                ["Thread/get", {"list": [{"id": "t1", "emailIds": ["e1", "e2", "e3"]}]}, "c0"]
            ])))
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"ids\":[\"e1\",\"e2\"]"))
            .respond_with(api_ok(json!([
                ["Email/get", {"list": [email("e1", "t1"), email("e2", "t1")]}, "c0"]
            ])))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"ids\":[\"e3\"]"))
            .respond_with(api_ok(json!([
                ["Email/get", {"list": [email("e3", "t1")]}, "c0"]
            ])))
            .expect(1)
            .mount(&server)
            .await;
        let msgs = c.fetch_thread("t1").await.unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[2].id, "e3");
    }

    #[tokio::test]
    async fn sync_changes_paginates_has_more_changes_and_search_clamps_limit() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        // Page 1: hasMoreChanges = true
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"sinceState\":\"e1\""))
            .respond_with(api_ok(json!([
                ["Mailbox/changes", {"newState": "m2", "hasMoreChanges": false}, "c0"],
                empty_get("Mailbox/get", "c1"), empty_get("Mailbox/get", "c2"),
                ["Thread/changes", {"newState": "t2", "hasMoreChanges": false}, "c3"],
                empty_get("Thread/get", "c4"), empty_get("Thread/get", "c5"),
                ["Email/changes", {"newState": "e2", "hasMoreChanges": true}, "c6"],
                ["Email/get", {"list": [email("e10", "t10")]}, "c7"],
                empty_get("Email/get", "c8")
            ])))
            .expect(1)
            .mount(&server)
            .await;
        // Page 2: hasMoreChanges = false
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"sinceState\":\"e2\""))
            .respond_with(api_ok(json!([
                ["Mailbox/changes", {"newState": "m2", "hasMoreChanges": false}, "c0"],
                empty_get("Mailbox/get", "c1"), empty_get("Mailbox/get", "c2"),
                ["Thread/changes", {"newState": "t3", "hasMoreChanges": false}, "c3"],
                empty_get("Thread/get", "c4"), empty_get("Thread/get", "c5"),
                ["Email/changes", {"newState": "e3", "hasMoreChanges": false}, "c6"],
                ["Email/get", {"list": [email("e11", "t11")]}, "c7"],
                empty_get("Email/get", "c8")
            ])))
            .expect(1)
            .mount(&server)
            .await;
        let SyncChangesOutcome::Delta(d) = c.sync_changes("m1", "t1", "e1").await.unwrap() else {
            panic!("expected paginated delta");
        };
        assert_eq!(d.email_state, "e3");
        assert_eq!(d.upserted_messages.len(), 2);

        // Search clamps limit=999 to maxObjectsInGet=2.
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"limit\":2"))
            .and(body_string_contains("SearchSnippet/get"))
            .respond_with(api_ok(json!([
                ["Email/query", {"ids": []}, "c0"],
                ["SearchSnippet/get", {"list": []}, "c1"],
                ["Email/get", {"list": []}, "c2"]
            ])))
            .expect(1)
            .mount(&server)
            .await;
        assert!(c.search("clamp", None, 999).await.unwrap().is_empty());

        // > 5 pages of hasMoreChanges falls back to NeedsFullResync.
        let overflow_server = MockServer::start().await;
        let c2 = client(&overflow_server, FakeTokens::new()).await;
        for i in 1..=6 {
            Mock::given(http_method("POST"))
                .and(path("/api"))
                .and(body_string_contains(format!("\"sinceState\":\"e{i}\"")))
                .respond_with(api_ok(json!([
                    ["Mailbox/changes", {"newState": "m1", "hasMoreChanges": false}, "c0"],
                    empty_get("Mailbox/get", "c1"), empty_get("Mailbox/get", "c2"),
                    ["Thread/changes", {"newState": "t1", "hasMoreChanges": false}, "c3"],
                    empty_get("Thread/get", "c4"), empty_get("Thread/get", "c5"),
                    ["Email/changes", {"newState": format!("e{}", i + 1), "hasMoreChanges": true}, "c6"],
                    empty_get("Email/get", "c7"), empty_get("Email/get", "c8")
                ])))
                .mount(&overflow_server)
                .await;
        }
        assert_eq!(
            c2.sync_changes("m1", "t1", "e1").await.unwrap(),
            SyncChangesOutcome::NeedsFullResync
        );
    }
}
