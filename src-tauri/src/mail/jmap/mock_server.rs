//! A scripted JMAP server double shared by the bootstrap tests in `sync.rs`.
//!
//! Bootstrap now issues a DIFFERENT call sequence per page, which a per-request
//! static mock cannot express, so these tests drive a responder instead. It
//! answers the methods bootstrap sends (`Email/query`, `Email/get`,
//! `Thread/get`, `Mailbox/get`), expands `#ids` result references the way a
//! server does (against the responses already produced in the same request,
//! since RFC 8620 §3.10 executes `methodCalls` in order), and clamps every
//! `Email/query` `limit` to `page` — the clamp-a-server-MAY-apply behavior of
//! §5.5 that the paging loop exists to survive.

use std::collections::HashMap;

use serde_json::{json, Value};
use wiremock::{Request, ResponseTemplate};

use super::client::test_support::api_ok;

/// `e12` → `t12`: with `collapseThreads` each query result stands for one thread.
fn thread_of(email_id: &str) -> String {
    email_id.replacen('e', "t", 1)
}

/// `t12` → `e12`, the inverse of [`thread_of`].
fn email_of(thread_id: &str) -> String {
    thread_id.replacen('t', "e", 1)
}

fn string_ids(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Scripted JMAP server: `total` collapsed threads on offer, every query page
/// clamped to `page` ids.
pub struct MockJmap {
    total: usize,
    page: usize,
    /// How many `Email/query` responses have been produced. `Respond::respond`
    /// takes `&self`, so the script's position is interior-mutable.
    queries: std::sync::atomic::AtomicUsize,
    /// Delete the OLDEST email after this many query responses (0 = never), which
    /// is what shifts every later `position` and makes one unchanged thread
    /// invisible to the walk.
    delete_after_query: usize,
}

impl MockJmap {
    pub fn new(total: usize, page: usize) -> Self {
        Self {
            total,
            page,
            queries: std::sync::atomic::AtomicUsize::new(0),
            delete_after_query: 0,
        }
    }

    /// Simulates a SECOND CLIENT deleting a message mid-paging: after the nth
    /// `Email/query` response, the oldest email is gone from the result set and
    /// `queryState` moves on (RFC 8620 §5.1 — the state changes when the results
    /// a `position` walks over are no longer the ones that were there before).
    pub fn with_deletion_after_query(mut self, n: usize) -> Self {
        self.delete_after_query = n;
        self
    }

    /// Expands a `#ids` reference against the responses already produced, or
    /// reads a literal `ids` array.
    fn ids_for(&self, done: &HashMap<String, Value>, args: &Value) -> Vec<String> {
        match args["#ids"].as_object() {
            Some(r) => {
                let (name, want) = (
                    r["name"].as_str().unwrap_or(""),
                    r["resultOf"].as_str().unwrap_or(""),
                );
                let resp = match done.get(want) {
                    Some(v) => v,
                    None => return Vec::new(),
                };
                match name {
                    "Email/get" => resp["list"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|e| e["threadId"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    _ => string_ids(&resp["ids"]),
                }
            }
            None => string_ids(&args["ids"]),
        }
    }

    fn respond_one(&self, call: &Value, done: &HashMap<String, Value>) -> Value {
        let (name, args, id) = (&call[0], &call[1], &call[2]);
        let ids = self.ids_for(done, args);
        match name.as_str().unwrap_or("") {
            "Email/query" => {
                let position = args["position"].as_u64().unwrap_or(0) as usize;
                // `served` counts the responses produced BEFORE this one, so a
                // deletion scheduled after the nth response is already in force
                // for response n+1.
                let served = self
                    .queries
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let deleted = self.delete_after_query > 0 && served >= self.delete_after_query;
                let universe: Vec<String> = (1..=self.total)
                    .map(|i| format!("e{i}"))
                    .filter(|id| !(deleted && id == "e1"))
                    .collect();
                let take = args["limit"]
                    .as_u64()
                    .map_or(self.page, |l| (l as usize).min(self.page))
                    .min(universe.len().saturating_sub(position));
                let page: Vec<String> =
                    universe.iter().skip(position).take(take).cloned().collect();
                json!(["Email/query",
                       {"queryState": if deleted { "q2" } else { "q1" },
                        "canCalculateChanges": true,
                        "position": position, "ids": page}, id])
            }
            // A full fetch (bodies) versus a threadId-only lookup.
            "Email/get" if args["fetchAllBodyValues"].is_boolean() => {
                let list: Vec<Value> = ids
                    .iter()
                    .map(|e| {
                        json!({"id": e, "threadId": thread_of(e),
                               "mailboxIds": {"inbox": true}, "subject": "Hi",
                               "receivedAt": "2024-01-02T03:04:05Z"})
                    })
                    .collect();
                json!(["Email/get", {"state": "e-s1", "list": list}, id])
            }
            "Email/get" => {
                let list: Vec<Value> = ids
                    .iter()
                    .map(|e| json!({"id": e, "threadId": thread_of(e)}))
                    .collect();
                json!(["Email/get", {"state": "e-s1", "list": list}, id])
            }
            "Thread/get" => {
                let list: Vec<Value> = ids
                    .iter()
                    .map(|t| json!({"id": t, "emailIds": [email_of(t)]}))
                    .collect();
                json!(["Thread/get", {"state": "t-s1", "list": list}, id])
            }
            "Mailbox/get" => json!(["Mailbox/get", {"state": "m1", "list": []}, id]),
            other => json!(["error",
                            {"type": "unknownMethod",
                             "description": format!("MockJmap: unexpected {other}")},
                            id]),
        }
    }
}

impl wiremock::Respond for MockJmap {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let calls = body["methodCalls"].as_array().cloned().unwrap_or_default();
        let mut done: HashMap<String, Value> = HashMap::new();
        let mut out = Vec::with_capacity(calls.len());
        for call in &calls {
            let resp = self.respond_one(call, &done);
            // Keyed by callId, storing the ARGS object (resp[1]) — that is what a
            // later `#ids` path like `/list/*/threadId` walks into.
            if let (Some(id), Some(args)) = (resp.get(2).and_then(Value::as_str), resp.get(1)) {
                done.insert(id.to_string(), args.clone());
            }
            out.push(resp);
        }
        api_ok(json!(out))
    }
}

/// Mounts `script` at `/api` and connects a client whose session advertises
/// `max_objects_in_get` — the capability under test, which the default harness
/// session pins at 2 and which bootstrap must NOT treat as a query ceiling.
pub async fn mount_paging(
    server: &wiremock::MockServer,
    max_objects_in_get: usize,
    script: MockJmap,
) -> super::client::JmapClient {
    use super::client::test_support::{session_json, FakeTokens};
    use super::client::CORE;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};

    let mut session = session_json(&server.uri());
    session["capabilities"][CORE]["maxObjectsInGet"] = json!(max_objects_in_get);
    Mock::given(method("GET"))
        .and(path("/paging-session"))
        .respond_with(ResponseTemplate::new(200).set_body_json(session))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(script)
        .mount(server)
        .await;
    super::client::JmapClient::connect(
        "acc",
        crate::mail::auth::fastmail::no_redirect_client().unwrap(),
        FakeTokens::new(),
        &format!("{}/paging-session", server.uri()),
    )
    .await
    .unwrap()
}

/// Every method call the server received, flattened across requests.
pub async fn recorded_method_calls(server: &wiremock::MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .expect("recorded")
        .iter()
        .filter(|r| r.url.path() == "/api")
        .flat_map(|r| {
            let body: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
            body["methodCalls"].as_array().cloned().unwrap_or_default()
        })
        .collect()
}

/// The arguments of every received call to `name`, in arrival order.
pub fn method_args(calls: &[Value], name: &str) -> Vec<Value> {
    calls
        .iter()
        .filter(|c| c[0] == name)
        .map(|c| c[1].clone())
        .collect()
}
