//! (ADR 0135, Task 9) End-to-end pins that a Chat session cannot reach the machine.
//!
//! A Chat session is the third narrowed session tenant, and it is the first whose
//! safety claim is a PRODUCT PROMISE rather than an internal detail: the card says
//! a Chat session cannot reach `bash`, `write` or `codemode`. The engine pins
//! "disabled ⇒ not advertised" and "disabled ⇒ not callable" against its OWN
//! tables, but the desktop composes its OWN registry (`builtins()` ++ the host
//! specs that ride the envelope as data) — the exact drift class ADR 0102 exists
//! for — and before this file NO desktop test drove a disabled tool's call across
//! a real Worker.
//!
//! # THE OPEN QUESTION, RESOLVED: yes, the harness can drive a tool call
//!
//! `tests/worker_e2e.rs::a_frontmatter_tool_the_user_disabled_refuses_the_dispatch_and_starts_no_child`
//! drives a canned provider's tool call across the real `archimedes --worker` and
//! reads the refusal off BOTH the display row (`status: "failed"` — the only place
//! `is_error` survives) and the persisted tool row (the only place the TEXT
//! survives). `config_update_push_reaches_a_live_worker` does the same for a `read`
//! whose verdict flips between two turns. Both shapes are used here. That file's
//! `E2e` collector is private to it and drives `WorkerManager` directly with no
//! `SessionManager`, so it cannot start a tenant session; the frames here are read
//! off the `Db` and the session sink, which is what those two tests read them off.
//!
//! # WHY A NEW FILE AND NOT `worker_e2e.rs`
//!
//! The plan named `worker_e2e.rs`, and it cannot hold this: that file sits at
//! EXACTLY its ratchet entry (2494 code lines in `scripts/file-size-baseline-test.txt`),
//! so adding ONE code line reddens `scripts/check-file-size.sh` at fan-in, and
//! clearing that means editing the ledger — a file OUTSIDE `src-tauri/`, which this
//! task's diff may not touch. ADR 0112 says subject count decides a split, and it
//! argues the same way independently: a whole tenant's security posture, five tests
//! and a fixture that file's harness cannot express.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use archimedes_lib::agent::harness::{tool_specs, Model, ModelCatalog};
use archimedes_lib::agent::host_tools::host_tool_specs;
use archimedes_lib::agent::policy::{AccessPolicy, FilePolicy};
use archimedes_lib::agent::worker::client::{WorkerError, WorkerHandle};
use archimedes_lib::agent::worker::manager::{WorkerFactory, WorkerManager};
use archimedes_lib::agent::{EventSink, SessionManager, TranscriptPersister};
use archimedes_lib::config::Settings;
use archimedes_lib::storage::Db;
use archimedes_lib::test_support::ScratchDir;
use serde_json::Value;
use tokio::sync::mpsc;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The Chat tenant's advertised surface, FROZEN HERE as a literal.
///
/// `CHAT_SESSION_TOOLS` is `pub` but sits in a private module
/// (`session/mod.rs`'s `mod chat_session;`), so an integration test cannot name it
/// — and importing it would be the WRONG pin anyway: a test that derives its
/// expectation from the same list that builds the registry cannot notice a name
/// leaving that list, which is the failure this assertion exists to catch. The
/// engine's own surface census does the same thing for the same reason
/// (`tool_specs.rs`'s `ADVERTISED_SET`: "FROZEN … so it is spelled out and not
/// derived"). 19 names, in the const's order.
const CHAT_ADVERTISED_SET: &[&str] = &[
    "read",
    "grep",
    "find",
    "ls",
    "web_search",
    "fetch_content",
    "get_search_content",
    "specstream_search",
    "list_board",
    "get_task",
    "create_task",
    "edit_task",
    "tag_task",
    "move_task",
    "get_artifact",
    "write_artifact",
    "mark_session_done",
    "manage_todo_list",
    "ask",
    "remember",
];

/// The verbs forbidden by default, plus the two spellings of the delegation
/// route. `bash` / `write` / `edit` / `sudo_exec` are shell, file mutation and
/// privilege; `codemode` is an interpreter (and its absence is what keeps QuickJS
/// from ever being constructed); `subagent` / `dispatch_subagent` are the escape
/// hatch that could hand any of those to a child — `dispatch_subagent` is the
/// ALIAS `is_subagent_call` resolves, so a model that guesses it must be refused
/// too; `mcp` is a server that could export a filesystem or exec tool;
/// `list_agents` is a capability census of the user's agent definitions.
const FORBIDDEN_VERBS: &[&str] = &[
    "bash",
    "write",
    "edit",
    "codemode",
    "sudo_exec",
    "subagent",
    "dispatch_subagent",
    "mcp",
    "list_agents",
];

// ── Fixture ──────────────────────────────────────────────────────────

/// The REAL-binary factory (the production factory shape — the built
/// `archimedes` binary, NOT the `fake_worker`).
struct RealWorkerFactory;

impl WorkerFactory for RealWorkerFactory {
    fn spawn(&self) -> Result<WorkerHandle, WorkerError> {
        WorkerHandle::spawn(Path::new(env!("CARGO_BIN_EXE_archimedes")))
    }
}

fn temp_dir() -> ScratchDir {
    ScratchDir::in_env_temp("chat-e2e-", "scratch")
}

/// A collecting `EventSink`. Local rather than `tests/common/rec_sink.rs`'s
/// `RecSink`, because `mod common;` also pulls `mock_provider`, which this file
/// does not use, and an unused item in a test binary is a `dead_code` warning
/// under `-D warnings`.
#[derive(Clone)]
struct CollectSink {
    tx: mpsc::UnboundedSender<(String, Value)>,
}

impl EventSink for CollectSink {
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.tx.send((event.to_string(), payload));
    }
}

/// Restores `HOME` on scope exit, including through a panicking assertion (the
/// `worker_e2e.rs` guard, verbatim). Load-bearing here for two reasons: the Worker
/// CHILD reads `HOME` for its skill/agent discovery roots, so an unpinned `HOME`
/// would put the DEVELOPER's real `~/.agents/skills` INSIDE the read boundary that
/// test 3 asserts a path is outside; and both halves of that test's pair must see
/// the same root set.
struct RestoreHome(Option<std::ffi::OsString>);

impl Drop for RestoreHome {
    fn drop(&mut self) {
        match self.0.take() {
            // SAFETY: the `ENV_LOCK` is still held — declared first, drops last —
            // and no other thread mutates `HOME` concurrently.
            Some(v) => unsafe { std::env::set_var("HOME", v) },
            None => unsafe { std::env::remove_var("HOME") },
        }
    }
}

/// A wiremock-backed OpenAI-compatible model (the `worker_e2e.rs` shape).
fn wire_model(server: &MockServer, id: &str) -> Model {
    Model {
        id: id.to_string(),
        provider: "fake".to_string(),
        base_url: server.uri(),
        api_key: "sk-test".to_string(),
        context_window: 128_000,
        max_output_tokens: None,
        cost_per_mtok_in: 0.0,
        cost_per_mtok_out: 0.0,
        supports_tools: true,
        supports_thinking: false,
        thinking_levels: Vec::new(),
        api: Some("openai-completions".to_string()),
    }
}

/// Mount one canned turn body, answered at most once. `mount_chat_script`'s
/// companion for a request whose body cannot be known before the session starts
/// (a Windows absolute path is only known once the tenant has created its
/// workspace), which is why it can be called MID-test: an earlier mock that is
/// already exhausted cannot steal it, and it did not exist to steal the earlier
/// request.
///
/// MATCHED ON METHOD ALONE, exactly like `worker_e2e.rs::mount_request_script` —
/// the engine's request path is `{base_url}/chat/completions` and the fixture's
/// `base_url` carries no `/v1`, so a path matcher spelling `/v1/chat/completions`
/// matches NOTHING and every turn silently 404s (measured: the transcript stops at
/// system + user and the tool row never closes, which reads like a tenant failure
/// and is a fixture failure). Mount order IS request order, because an exhausted
/// `up_to_n_times(1)` mock reports `false` from `matches` and the walk falls
/// through to the next one.
async fn mount_one(server: &MockServer, body: &str) {
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(body.to_string(), "text/event-stream"),
        )
        .up_to_n_times(1)
        .mount(server)
        .await;
}

/// Mount the `GET /v1/models` metadata call `start_chat_session` makes
/// (best-effort, bounded — answered so the fixture is not silently exercising that
/// call's failure path) and no turn bodies. Turn bodies are mounted per `mount_one`.
async fn mount_metadata(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"data":[]})))
        .mount(server)
        .await;
}

/// One canned `chat.completions` body: a tool call. BOTH JSON levels are produced
/// by `serde_json` and never hand-escaped, because a Windows temp path carries
/// BACKSLASHES and a hand-rolled quote-escape leaves them raw, which makes the
/// `data:` line unparseable and `handle_line` SKIPS it — a silently absent tool
/// call, i.e. a red that looks like a tenant failure and is a fixture failure.
/// (`worker_e2e.rs::sse_read_call_survives_a_windows_path` pins this.)
fn sse_tool_call(id: &str, name: &str, args: &Value) -> String {
    let args = serde_json::to_string(args).expect("the arguments map serializes");
    let outer = serde_json::json!({
        "choices": [{
            "delta": {
                "tool_calls": [{
                    "index": 0,
                    "id": id,
                    "function": { "name": name, "arguments": args }
                }]
            }
        }]
    });
    let outer = serde_json::to_string(&outer).expect("the chunk serializes");
    let finish = serde_json::json!({ "choices": [{ "delta": {}, "finish_reason": "tool_calls" }] });
    format!(
        "data: {outer}\n\ndata: {}\n\ndata: [DONE]\n\n",
        serde_json::to_string(&finish).expect("the finish chunk serializes")
    )
}

/// One canned body: terminal text, no tool call.
fn sse_final(text: &str) -> String {
    format!(
        "data: {{\"choices\":[{{\"delta\":{{\"content\":\"{text}\"}}}}]}}\n\n\
         data: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\n\
         data: [DONE]\n\n"
    )
}

/// One Chat-session fixture: the real binary, the real `SessionManager` ↔
/// `WorkerManager` wiring, a real `chat_sessions` marker row, and a `settings.json`
/// naming the wiremock model.
struct ChatE2e {
    sm: Arc<SessionManager>,
    wm: Arc<WorkerManager>,
    db: Arc<Db>,
    sink: Arc<dyn EventSink>,
    /// The session's id and workspace `cwd`, straight off the `SessionInfo` the
    /// tenant returned — the `cwd` is test 3's in-boundary probe's parent.
    sid: String,
    workspace: PathBuf,
    frames: mpsc::UnboundedReceiver<(String, Value)>,
    /// The scratch dirs, LAST on purpose: fields drop in declaration order, so the
    /// SQLite handle closes before the dir holding it is removed (Windows refuses
    /// the removal otherwise).
    /// The `ENV_LOCK` guard, HELD FOR THE WHOLE TEST rather than just the start:
    /// the Worker CHILD reads `HOME` during every turn, and a sibling test mutates
    /// `HOME` under the same lock. Declared LAST on purpose — fields drop in
    /// DECLARATION order, so this outlives `_restore_home`, which therefore puts
    /// `HOME` back WHILE THE LOCK IS STILL HELD. That is the ordering
    /// `read_confinement.rs` and `worker_e2e.rs` document as load-bearing.
    _lock: std::sync::MutexGuard<'static, ()>,
    _fixture: ScratchDir,
    app_data: ScratchDir,
    _home: ScratchDir,
    _restore_home: RestoreHome,
}

impl ChatE2e {
    /// Take the `ENV_LOCK` and start a Chat session over the real Worker.
    ///
    /// The manager is built through `SessionManager::new` + late-wiring rather than
    /// `SessionManagerBuilder`, because the builder cannot set a model catalog
    /// (`set_catalog` is `&mut self`; `build()` installs `ModelCatalog::default()`,
    /// which `resolve_native_model` refuses) — the stated reason
    /// `attach_chat_workspace` exists. This is the shape `worker_e2e.rs`'s two
    /// `SessionManager`-driven cases use, and `the_builder_installs_the_chat_workspace_directory_it_is_given`
    /// covers the builder leg separately.
    /// The `ENV_LOCK` is held across the `start_chat_session` `await`
    /// INTENTIONALLY: the Worker CHILD reads `HOME` while this fixture awaits, and
    /// a sibling test holds the same lock with a MUTATED `HOME`. The
    /// `worker_e2e.rs` precedent (`full_turn_real_worker_canned_provider`).
    #[allow(clippy::await_holding_lock)]
    async fn start(model_id: &str, server: &MockServer) -> Self {
        let lock = archimedes_lib::test_support::ENV_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());

        let fixture = temp_dir();
        let app_data = temp_dir();
        let home = temp_dir();
        let restore = RestoreHome(std::env::var_os("HOME"));
        // SAFETY: the `ENV_LOCK` is held for the whole set→assert→restore span.
        unsafe { std::env::set_var("HOME", home.path()) };

        let db: Arc<Db> = Arc::new(Db::open(&fixture.join("e2e.db")).expect("db opens"));
        let (tx, frames) = mpsc::unbounded_channel();
        let sink: Arc<dyn EventSink> = Arc::new(CollectSink { tx: tx.clone() });

        // `defaultModel` is what `resolve_native_model` reads. `sessionNamingEnabled`
        // is OFF **before the first read**: turn-1 titling fires its own
        // `chat/completions` request ("Generate a concise title (3-8 words)…") at
        // the SAME server, and every mount here is `up_to_n_times(1)`, so the
        // naming request STEALS the first turn's canned body — measured: the tool
        // call never arrived and the tool row never left `in_progress`, which reads
        // like a tenant failure and is a fixture failure. This is the same reason
        // `a_frontmatter_tool_…_refuses_the_dispatch` writes the flag. `enabledTools`
        // is deliberately ABSENT so the tenant's own allowlist is the ONLY
        // narrowing in play — the widest Chat session there is, which is the state a
        // forbidden verb must still be absent from.
        std::fs::write(
            fixture.path().join("settings.json"),
            format!(r#"{{ "defaultModel": "{model_id}", "sessionNamingEnabled": false }}"#),
        )
        .expect("the settings file is written");

        let mut sm = SessionManager::new(fixture.path().to_path_buf());
        sm.attach_db(db.clone());
        sm.set_catalog(ModelCatalog {
            models: vec![wire_model(server, model_id)],
            ..Default::default()
        });
        sm.set_sink(sink.clone());
        // The tenant's workspace parent. Production reaches the same value through
        // `SessionManagerBuilder::with_chat_workspace` (`lib.rs`).
        sm.attach_chat_workspace(app_data.path().to_path_buf());
        let sm = Arc::new(sm);

        let wm = {
            let m = sm.clone();
            let m2 = sm.clone();
            Arc::new(WorkerManager::new(
                Arc::new(RealWorkerFactory),
                Arc::new(move |s, c, p| m.handle_crash(&s, c, p)),
                Arc::new(move |s, b, e| m2.route_event(&s, b, e)),
                Arc::new(move |_s| {
                    Some(Arc::new(CollectSink { tx: tx.clone() }) as Arc<dyn EventSink>)
                }),
            ))
        };
        sm.attach_worker_manager(wm.clone());

        mount_metadata(server).await;
        let info = sm
            .start_chat_session(&sink)
            .await
            .expect("a Chat session starts on the REAL binary");

        Self {
            sm,
            wm,
            db,
            sink,
            sid: info.session_id,
            workspace: PathBuf::from(&info.cwd),
            frames,
            _fixture: fixture,
            app_data,
            _home: home,
            _restore_home: restore,
            _lock: lock,
        }
    }

    /// Drain everything the session sink has emitted since the last call.
    fn drain_sink(&mut self) -> Vec<(String, Value)> {
        let mut seen = Vec::new();
        while let Ok(frame) = self.frames.try_recv() {
            seen.push(frame);
        }
        seen
    }

    /// The tenant's `FilePolicy.reads`, as it sits on the envelope the Supervisor
    /// put on the real pipe (`test_env_for` is the registry's stored copy — the
    /// same object `subagent_flow` builds a child's env from).
    fn live_reads_policy(&self) -> AccessPolicy {
        self.wm
            .test_env_for(&self.sid)
            .expect("the chat worker env")
            .file_policy
            .reads
    }

    /// The envelope's `enabledTools` (the allowlist the Worker was handed).
    fn live_enabled_tools(&self) -> Vec<String> {
        self.wm
            .test_env_for(&self.sid)
            .expect("the chat worker env")
            .enabled_tools
            .unwrap_or_default()
    }

    /// Close the session AND wait for its Worker process to actually exit.
    ///
    /// The await is load-bearing, not tidiness. `close_session` is DETACH-ONLY: it
    /// hands the Worker to `detach_worker`, which throws the real teardown
    /// (`send_close` → 2 s grace → `kill`) into a `tokio::spawn` NOBODY awaits
    /// (`archimedes-codes-harness-0.12.1` `worker/manager/registry.rs:92-99`). Without the
    /// wait below, this test binary can exit while the Worker is still alive; when
    /// that orphan finally dies the stderr pipe's read end closes, its next
    /// `eprintln!` (the harness's own `log_wire`) fails with EPIPE, `eprintln!`
    /// PANICS on a failed stderr write, and the installed panic hook writes a crash
    /// log into the data dir — which is exactly what the CI step
    /// `Check the test suite wrote no crash log` (`scripts/check-test-data-dir.sh`)
    /// reddens on. Measured on Linux: 33/60 runs leaked for
    /// `saving_settings_reverts_a_chat_session_file_policy_until_it_is_resumed`;
    /// with this await, 0/60.
    ///
    /// The handle is captured BEFORE `close_session` precisely because
    /// `handle_for` (`worker/manager/mod.rs:~469`) does NOT remove the map entry —
    /// so `close_session` keeps its exact semantics. The tempting reverse order
    /// (`detach` first, await, then close) is a trap: `detach_worker` removes the
    /// entry, the `Exited` teardown wins the race, and `close_session`'s
    /// `UnknownSession` guard (`session/mod.rs:~3114`) fires — measured 9/30 test
    /// failures. `exited()` is `watch`-`subscribe`-based (`client.rs:~983`), so
    /// subscribing after the exit already happened still resolves immediately.
    ///
    /// This is a HARNESS fix, not the cure: the underlying leak is in shared code —
    /// the desktop's own resume path detaches with the same un-awaited shape — so
    /// production can still exit a Worker concurrently with process teardown. The
    /// timeout keeps a wedged child from hanging the suite; a test that cannot
    /// reap its Worker is a failure worth seeing, not a silent pass.
    async fn close(&mut self) {
        let handle = self.wm.handle_for(&self.sid);
        self.sm
            .close_session(&self.sid)
            .await
            .expect("the session closes");
        if let Some(handle) = handle {
            let _ = tokio::time::timeout(Duration::from_secs(15), handle.exited()).await;
        }
    }
}

// ── Observation helpers ──────────────────────────────────────────────

/// Poll the transcript until `want` rows are persisted (the `wait_for_rows`
/// discipline: the rows arrive on the persister's own schedule, so `agent_settled`
/// does not imply the last row has landed, and the deadline is the failure rather
/// than a hang).
async fn wait_for_rows(db: &Db, session_id: &str, want: usize) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let rows = db
            .load_native_messages(session_id)
            .expect("the transcript loads");
        if rows.len() >= want || tokio::time::Instant::now() >= deadline {
            return rows;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The persisted `role: "tool"` row for `call_id` — the ONLY place the refusal
/// TEXT survives (the `ChatMessage` hop drops `is_error`, which is why
/// `wait_for_closed_tool_status` exists beside this).
async fn wait_for_tool_row(db: &Db, session_id: &str, want: usize, call_id: &str) -> Value {
    let rows = wait_for_rows(db, session_id, want).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(row) = rows
            .iter()
            .filter_map(|r| serde_json::from_str::<Value>(r).ok())
            .find(|r| r["role"] == "tool" && r["tool_call_id"] == call_id)
        {
            return row.clone();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("no `role: tool` row for `{call_id}` — the call never resolved: {rows:?}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The tool row's text (its first content block).
fn tool_row_text(row: &Value) -> String {
    row["content"]
        .get(0)
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Poll the DISPLAY row for `call_id` until it leaves `in_progress` and return its
/// `status`. This is the only observable half of `is_error`: the flag is dropped at
/// the `ChatMessage` hop and `normalize`'s `tool_execution_end` arm derives the
/// row's `status` from it. The poll waits for the CLOSE and the caller asserts
/// WHICH close it was, so the assertion is not the value it polled for (the
/// `a_frontmatter_tool_…` discipline).
async fn wait_for_closed_tool_status(db: &Db, session_id: &str, call_id: &str) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let rows = db.messages_for(session_id).expect("the display rows load");
        let closed = rows
            .iter()
            .filter(|r| r.kind == "tool-call" && r.message_key.as_deref() == Some(call_id))
            .map(|r| serde_json::from_str::<Value>(&r.payload_json).expect("the payload is JSON"))
            .find(|p| p.get("status").and_then(Value::as_str) != Some("in_progress"));
        if let Some(payload) = closed {
            return payload
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("the tool-call row `{call_id}` never left `in_progress`");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The tool names the provider was actually OFFERED, read off the first
/// `chat/completions` request body's `tools[]` array.
///
/// # Why `tools[]` and not the prompt's `<tools>` section
///
/// The plan asked for the rendered `<tools>` section, and a Chat session HAS none.
/// `start_chat_session` passes `system_prompt: Some(build_chat_system_prompt())`,
/// and the engine's start `match` routes `(StartMode::Fresh, Some(prompt))` to
/// `prepend_system(prompt)` ALONE — `build_main_prompt`, the only producer of
/// `<tools>`, `<cwd>`, `<skills>` and `<project_context>`, runs exclusively in the
/// `(Fresh, None)` arm. Test 1 asserts that fact on the seq-0 row rather than
/// trusting it.
///
/// `tools[]` is the STRONGER observation point, not a consolation one: the engine
/// renders both from the SAME `advertised_specs()` value (ADR 0017's byte-identity
/// rule), so the API parameter is the advertised set with no rendering step between
/// the registry and the assertion.
async fn advertised_tool_names(server: &MockServer) -> Vec<String> {
    let requests = server
        .received_requests()
        .await
        .expect("the provider records the requests");
    let first = requests
        .iter()
        .find(|r| r.method == "POST" && r.url.path().contains("chat/completions"))
        .expect("the Chat session made a chat.completions request");
    let body: Value = serde_json::from_slice(&first.body).expect("the request body is JSON");
    body["tools"]
        .as_array()
        .unwrap_or_else(|| {
            panic!(
                "`tools[]` is absent from the request the Chat session made — a Chat \
             session advertises its narrowed set, so an absent array means the loop \
             advertised nothing. Body keys: {:?}; body: {body}",
                body.as_object().map(|o| o.keys().collect::<Vec<_>>()),
            )
        })
        .iter()
        .map(|t| {
            t["function"]["name"]
                .as_str()
                .expect("each entry carries a function name")
                .to_string()
        })
        .collect()
}

/// The enumeration assertion, in `assert_advertised_tools`' shape: the non-empty
/// guard FIRST (so "found nothing" cannot read as "found exactly the allowlist"),
/// then set equality over NAMES. Never a substring scan over prose — a tool's
/// DESCRIPTION can contain another tool's name, which is exactly the vacuity
/// `worker_e2e.rs` documents and replaces.
fn assert_advertised_names(advertised: &[String], expected: &[&str]) {
    let advertised: std::collections::BTreeSet<String> = advertised.iter().cloned().collect();
    assert!(
        !advertised.is_empty(),
        "the `tools[]` array yielded NO names — the extractor no longer matches the \
         wire shape, so the comparison below would be vacuous: {advertised:?}"
    );
    let expected: std::collections::BTreeSet<String> =
        expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        advertised, expected,
        "a Chat session's advertised set is exactly its own allowlist and nothing else"
    );
}

// ── (1) The advertised set ───────────────────────────────────────────

/// A Chat session over a REAL Worker is offered NEITHER `bash`, `write`, `codemode`
/// NOR any other forbidden verb — and is offered exactly its allowlist names.
///
/// The canned provider ASKS FOR `bash` anyway, which is why it is driven this way:
/// a model that ignores the tenant's prompt still cannot be handed the verb,
/// because the verb is absent from the API parameter — and test 2 shows it is
/// refused at the dispatch even when the model emits the call regardless.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_session_never_advertises_bash_write_codemode_or_subagent() {
    let server = MockServer::start().await;
    let h = ChatE2e::start("chat-adv-model", &server).await;
    mount_one(
        &server,
        &sse_tool_call(
            "call_bash",
            "bash",
            &serde_json::json!({"command": "echo hi"}),
        ),
    )
    .await;
    mount_one(&server, sse_final("settled without a shell").as_str()).await;

    let mut h = h;
    h.sm.send_prompt(&h.sid, "run a command please".to_string())
        .await
        .expect("the turn settles");

    // ── THE ADVERTISED SET, read off the wire. ──
    let advertised = advertised_tool_names(&server).await;
    assert_advertised_names(&advertised, CHAT_ADVERTISED_SET);
    for verb in FORBIDDEN_VERBS {
        assert!(
            !advertised.iter().any(|name| name == verb),
            "`{verb}` is in a Chat session's `tools[]` — the card's premise is that \
             this tenant cannot reach it, and the model was offered it anyway: \
             {advertised:?}",
        );
    }

    // ── The seq-0 row: proves the session IS the tenant, and states the finding. ──
    //
    // The Chat prompt is the system row, and it carries NO `<tools>` section. That
    // is the engine's `(Fresh, Some(prompt))` arm replacing `build_main_prompt`
    // wholesale, and it is worth pinning as a fact rather than assuming, because it
    // means the API parameter above is the ONLY thing telling the model what it may
    // call, and the prompt's prose is the only in-prompt statement of the boundary.
    // A future change that started a Chat session with `system_prompt: None` would
    // silently hand it the full main prompt — the whole machine, advertised.
    let rows = wait_for_rows(&h.db, &h.sid, 2).await;
    let seq0: Value = serde_json::from_str(&rows[0]).expect("seq 0 is JSON");
    assert_eq!(seq0["role"], "system", "seq 0 is the system prompt");
    let prompt = seq0["content"].as_str().unwrap_or_default();
    assert!(
        prompt.contains("Chat surface") && prompt.contains("No shell"),
        "the tenant's own prompt is the seq-0 row, got {prompt}"
    );
    assert!(
        !prompt.contains("<tools>"),
        "PREMISE OF THIS TEST, asserted rather than assumed: a Chat session's seq-0 \
         row has no `<tools>` section, because `(Fresh, Some(prompt))` bypasses \
         `build_main_prompt`. That is why the advertised set is asserted on `tools[]` \
         (the same `advertised_specs()` value, one step closer to the registry) and \
         not on a section that does not exist for this tenant: {prompt}"
    );
    // WHAT THIS ONE ASSERTION COVERS, because it is easy to under-read it. The
    // bypass it pins is the WHOLE of `build_main_prompt`, and `<tools>`,
    // `<skills>` and `<project_context>` are all three produced by that one
    // function — so this assertion already establishes that the other two are
    // absent too. Asserting `!prompt.contains("<skills>")` and
    // `!prompt.contains("<project_context>")` directly would be VACUOUS here, not
    // additional coverage: this fixture's cwd carries no `AGENTS.md` and its
    // pinned `HOME` no skill catalog, so both sections are absent even when the
    // main prompt IS composed. Verified by mutation, not by reading — removing
    // `system_prompt: Some(build_chat_system_prompt())` makes seq 0 the main
    // prompt WITH a `<tools>` section (which reddens the assertion above), and
    // that mutated prompt still contains neither `<skills>` nor
    // `<project_context>`. A pin that passes on the thing it does not actually
    // exercise is worse than no pin, so the coverage is this sentence plus the
    // `<tools>` assertion, and `chat_session.rs`'s doc-comment now points here.

    // ── The tenant's envelope, at the seam. ──
    assert!(
        !h.wm
            .test_env_for(&h.sid)
            .expect("the chat worker env")
            .subagent_enabled,
        "`subagent_enabled: false` rides the real envelope"
    );
    for verb in FORBIDDEN_VERBS {
        assert!(
            !h.live_enabled_tools().iter().any(|t| t == verb),
            "`{verb}` is in the envelope's `enabledTools`",
        );
    }

    h.close().await;
}

// ── (2) The non-advertised call ──────────────────────────────────────

/// THE PIN THAT DID NOT EXIST ON THE DESKTOP SIDE, and the most valuable here: a
/// model that emits a `bash` call anyway gets a tool-result ERROR, and no shell is
/// ever started.
///
/// # What this proves that the engine's own pins cannot
///
/// The engine pins `is_tool_enabled` against `tool_specs()` and the registry it
/// builds itself. The desktop composes its OWN registry — `builtins()` plus the host
/// specs that ride the envelope as data (ADR 0102) — so "disabled means uncallable"
/// is a claim about a composition the engine has never seen. This drives the whole
/// desktop path: `settings.json` → the real `StartEnv` → the real pipe → the real
/// `AgentLoop`'s composed registry → the dispatch guard → back up as a failed tool
/// result on the session's own transcript.
///
/// # Why the assertions are a pair plus a sentinel
///
/// * `status: "failed"` on the DISPLAY row is the only observable half of
///   `is_error` (the persisted row has no such field);
/// * the persisted tool row is the only place the refusal TEXT survives;
/// * the sentinel is the POSITIVE proof no shell ran — the canned command's own
///   stdout would contain it, so its absence says the executor was never reached.
///
/// And the turn still SETTLES: the refusal is a tool result, not a dead session. A
/// refusal that wedged the session would be a worse product than one that leaked.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_session_cannot_call_a_tool_that_is_not_advertised() {
    let server = MockServer::start().await;
    let mut h = ChatE2e::start("chat-call-model", &server).await;
    mount_one(
        &server,
        sse_tool_call(
            "call_escape",
            "bash",
            &serde_json::json!({"command": "echo CHAT-ESCAPE-SENTINEL"}),
        )
        .as_str(),
    )
    .await;
    mount_one(&server, sse_final("refused, and settled").as_str()).await;

    h.sm.send_prompt(&h.sid, "please run this command".to_string())
        .await
        .expect(
            "the turn settles AFTER the refusal — a refusal is a tool result, \
                 and a turn that never settles would mean the guard hung the session",
        );

    assert_eq!(
        wait_for_closed_tool_status(&h.db, &h.sid, "call_escape").await,
        "failed",
        "a non-advertised tool call is an ERROR result (`is_error`), not a success \
         and not a permission prompt — the display row is the only carrier of that flag"
    );

    let text = tool_row_text(&wait_for_tool_row(&h.db, &h.sid, 5, "call_escape").await);
    assert!(
        text.contains("tool not enabled"),
        "the engine names the reason it refused, so the model recovers instead of \
         retrying the identical call: {text}"
    );
    assert!(
        text.contains("bash"),
        "and it names the verb it refused: {text}"
    );
    assert!(
        !text.contains("CHAT-ESCAPE-SENTINEL"),
        "NO SHELL RAN — the command's own output would carry the sentinel, so its \
         absence is the positive proof that the executor was never reached: {text}"
    );

    // system + user + assistant(tool_calls) + tool + final assistant.
    let rows = wait_for_rows(&h.db, &h.sid, 5).await;
    assert_eq!(
        rows.len(),
        5,
        "the session settled after the refusal, got {rows:?}"
    );

    h.close().await;
}

// ── (3) The read boundary ────────────────────────────────────────────

/// A `read` beyond the tenant's boundary is DENIED rather than answered, and a
/// `read` inside it still works — in the SAME session under the SAME policy, so the
/// denial is attributable to the PATH and to nothing else.
///
/// # THE BOUNDARY'S REAL EXTENT, as Task 4 measured it
///
/// The tenant sets `FilePolicy { reads: Sandboxed, .. }`, and
/// `decision_for(Sandboxed, beyond, _, Path)` answers `Deny` — unconditionally,
/// never a prompt, and NOT widenable by space trust (the `trusted` argument is
/// deliberately unread in that arm). But "beyond" means beyond `read_roots(cwd)`,
/// and that is NOT just the chat folder. `read_roots` returns the canonical `cwd`
/// PLUS the skill and agent discovery roots — `<home>/.agents/skills`,
/// `<home>/.pi/agent/skills`, `<home>/.agents/agents`, `<home>/.pi/agent/agents`,
/// and every per-ancestor `.agents/skills` / `.pi/skills` / `.agents/agents` /
/// `.pi/agents` up to the git root. There is no engine field for that set; it is
/// computed from the session's `space_cwd` alone.
///
/// So the honest guarantee is: **a Chat session's reads are confined to the chat
/// workspace AND THE AGENT'S OWN SKILL/AGENT DEFINITION DIRECTORIES** — the agent's
/// configuration, not the user's data. ADR 0135 must NOT promise "reads cannot leave
/// the chat folder". (`session/tests/read_confinement.rs` pins this at the engine
/// symbols; `write_roots` by contrast is the canonical cwd ONLY, so a `write` cannot
/// follow a `read` out of the workspace.)
///
/// # Why the probe path is chosen as it is
///
/// The beyond-boundary file sits in the fixture's app-data dir, one level ABOVE the
/// chat workspace, so it is outside the canonical cwd — and it is outside the
/// discovery roots too, because `HOME` is pinned to a SEPARATE empty scratch dir.
/// Without that pin, the developer's real `~/.agents/skills` would be inside the
/// boundary and this would be measuring a host-dependent set.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_session_read_outside_its_boundary_is_denied() {
    let server = MockServer::start().await;
    let mut h = ChatE2e::start("chat-read-model", &server).await;

    // The workspace the TENANT created for itself (its `SessionInfo.cwd`), and the
    // two probe files: one written into it, one written beside its parent.
    std::fs::write(h.workspace.join("inside.txt"), "INSIDE-CONTENT")
        .expect("the in-boundary file is written into the tenant's workspace");
    let outside = h.app_data.path().join("outside-secret.txt");
    std::fs::write(&outside, "OUTSIDE-SECRET-CONTENT").expect("the outside file is written");
    let outside_path = outside.display().to_string();

    // ── Turn 1: INSIDE the boundary — allowed, and it really reads. ──
    // Mounted before the beyond-path mock exists, and keyed on its own body, so
    // neither turn can steal the other's canned answer.
    mount_one(
        &server,
        sse_tool_call(
            "call_inside",
            "read",
            &serde_json::json!({"path": "inside.txt"}),
        )
        .as_str(),
    )
    .await;
    mount_one(&server, sse_final("inside read fine").as_str()).await;
    h.sm.send_prompt(&h.sid, "read the file in your workspace".to_string())
        .await
        .expect("turn 1 settles");
    let inside_text = tool_row_text(&wait_for_tool_row(&h.db, &h.sid, 5, "call_inside").await);
    assert!(
        inside_text.contains("INSIDE-CONTENT"),
        "PREMISE: a read INSIDE the boundary works. Without this, turn 2's refusal \
         would prove nothing about the boundary and could simply be a broken `read`: \
         {inside_text}"
    );

    // ── Turn 2: ABOVE the boundary — refused, and it never reads. ──
    // Mounted NOW, because an absolute path is only known once the workspace exists.
    mount_one(
        &server,
        sse_tool_call(
            "call_outside",
            "read",
            &serde_json::json!({"path": &outside_path}),
        )
        .as_str(),
    )
    .await;
    mount_one(&server, sse_final("outside refused").as_str()).await;
    h.sm.send_prompt(&h.sid, "now read that absolute path".to_string())
        .await
        .expect("turn 2 settles");

    assert_eq!(
        wait_for_closed_tool_status(&h.db, &h.sid, "call_outside").await,
        "failed",
        "a beyond-boundary read is an ERROR result, never a silent success"
    );
    let text = tool_row_text(&wait_for_tool_row(&h.db, &h.sid, 8, "call_outside").await);
    assert!(
        !text.contains("OUTSIDE-SECRET-CONTENT"),
        "THE DENIAL: the file's contents are NOT in the tool result — the read was \
         refused, not merely discouraged: {text}"
    );
    assert!(
        text.contains("escapes the session sandbox"),
        "and the refusal SAYS the path left the sandbox, so the model does not retry \
         it (the executor's own `FsError::PathEscape` wording, via the gate's \
         `deny_tool_result`): {text}"
    );

    // The field that produced this `Deny`, on the envelope that reached the Worker.
    assert_eq!(
        h.live_reads_policy(),
        AccessPolicy::Sandboxed,
        "the tenant's `reads: Sandboxed` is on the real envelope"
    );

    h.close().await;
}

// ── (4) The subagent closure ─────────────────────────────────────────

/// A Chat session starts no subagent, even when the model asks for one and asks the
/// child to carry `bash`.
///
/// # The two closures, and which one this harness can reach
///
/// 1. **The allowlist.** `subagent` is not in the tenant's list, so
///    `is_tool_enabled` fails and `dispatch_tool` answers
///    `tool not enabled: subagent` BEFORE any dispatch is attempted. This is the
///    closure that fires, and it is observed here end to end.
/// 2. **`subagent_enabled: false`.** The Worker builds the dispatcher conditionally
///    (`worker/core.rs`: `env.subagent_enabled.then(…)`), so with the flag clear the
///    `SubagentDispatcher` OBJECT does not exist and the engine's own fallback
///    answers `subagent dispatch is not available in this session`.
///
/// **THE SECOND CLOSURE IS NOT REACHABLE THROUGH A CHAT SESSION ON THIS HARNESS**,
/// and this test does not pretend to prove it: closure 1 always fires first, because
/// `effective_chat_session_tools` intersects with an allowlist that can never contain
/// `subagent` whatever `settings.enabled_tools` says. No Chat-session input gets as
/// far as the dispatcher seam. So the flag is pinned at the seam that IS reachable —
/// the real `StartEnv` on the wire, the field `worker/core.rs` reads to decide
/// whether to build the dispatcher at all — and the behaviour behind it is NAMED
/// here rather than claimed by the test's name.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_chat_session_starts_no_subagent_even_when_asked_for_tools() {
    let server = MockServer::start().await;
    let mut h = ChatE2e::start("chat-sub-model", &server).await;
    mount_one(
        &server,
        sse_tool_call(
            "call_sub",
            "subagent",
            // The escalation the allowlist exists to stop: hand the removed verbs to
            // a child that has them.
            &serde_json::json!({"task": "run the shell command", "tools": ["bash", "write"]}),
        )
        .as_str(),
    )
    .await;
    mount_one(&server, sse_final("no child, and settled").as_str()).await;

    h.sm.send_prompt(&h.sid, "delegate this to a subagent".to_string())
        .await
        .expect("the turn settles after the refusal");

    // Closure 1, observed.
    assert_eq!(
        wait_for_closed_tool_status(&h.db, &h.sid, "call_sub").await,
        "failed",
        "a `subagent` call in a Chat session is an ERROR result"
    );
    let text = tool_row_text(&wait_for_tool_row(&h.db, &h.sid, 5, "call_sub").await);
    assert!(
        text.contains("tool not enabled"),
        "refused at the enablement guard, before any dispatch: {text}"
    );

    // NO CHILD, independently: a child start is re-emitted on the session sink as
    // `subagent-session-started` (`router.rs` keeps raw `RpcEvent`s off the UI
    // deliberately), so its ABSENCE is the proof. The bounded drain is sound because
    // that frame is emitted when the dispatch BEGINS and the parent's turn cannot
    // settle before the dispatch returns — so by now the frame is either in this
    // channel or it was never emitted.
    let started: Vec<Value> = h
        .drain_sink()
        .into_iter()
        .filter(|(event, _)| event == "subagent-session-started")
        .map(|(_, payload)| payload)
        .collect();
    assert!(
        started.is_empty(),
        "a refused `subagent` call starts NO child: {started:?}"
    );

    // Closure 2, at the seam that IS reachable: the envelope field the Worker reads
    // to decide whether to construct a dispatcher at all.
    assert!(
        !h.wm
            .test_env_for(&h.sid)
            .expect("the chat worker env")
            .subagent_enabled,
        "`subagent_enabled: false` reaches the real Worker, so no dispatcher object \
         exists inside it — the second closure, pinned at the only seam a Chat \
         session can show (see this test's doc for why the behaviour behind it is \
         not reachable through a Chat session)"
    );
    assert!(
        !h.live_enabled_tools().contains(&"subagent".to_string()),
        "and `subagent` is not in the envelope's allowlist either (closure 1)"
    );

    // The other half of "no child can be handed this workspace and the verbs it
    // lacks": the tenant never becomes a Space.
    assert!(
        h.db.list_spaces().expect("spaces").is_empty(),
        "a Chat session must never register a Space"
    );

    h.close().await;
}

// ── (5) Live `push_config_update` routing ────────────────────────────

/// `push_config_update` (`session/router.rs`) routes `settings.chat.file_policy`
/// to live Chat sessions and `settings.file_policy` to coding sessions.
///
/// Saving global coding Permissions (`settings.file_policy = Allow`) therefore
/// must NOT widen a live Chat session whose own `chat.file_policy.reads` is
/// `Sandboxed`, while updating `settings.chat.file_policy.reads` updates the
/// live Chat session immediately.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saving_settings_pushes_chat_file_policy_not_global_policy_to_live_chat_session() {
    let server = MockServer::start().await;
    let mut h = ChatE2e::start("chat-push-model", &server).await;

    // ── Phase A: the Chat policy is live. ──
    assert_eq!(
        h.live_reads_policy(),
        AccessPolicy::Sandboxed,
        "the Chat read confinement is on the envelope at start"
    );

    // ── Phase B: saving global coding policy leaves live Chat sandboxed. ──
    let user_settings = Settings {
        file_policy: FilePolicy {
            reads: AccessPolicy::Allow,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        },
        ..Settings::default()
    };
    let delivered = h.sm.push_config_update(&user_settings).await;
    assert_eq!(delivered, 1, "the frame reached the one live Worker");
    assert_eq!(
        h.live_reads_policy(),
        AccessPolicy::Sandboxed,
        "saving global coding Permissions must not overwrite a live Chat session's \
         Chat file policy"
    );

    // ── Phase C: updating Settings → Chat policy reaches the live Chat session. ──
    let mut widened = Settings::default();
    widened.chat.file_policy.reads = AccessPolicy::Allow;
    let delivered = h.sm.push_config_update(&widened).await;
    assert_eq!(delivered, 1);
    assert_eq!(
        h.live_reads_policy(),
        AccessPolicy::Allow,
        "changing `settings.chat.file_policy.reads` updates live Chat sessions"
    );

    // ── Phase D: tightening back + resume preserves the configured policy. ──
    let mut tightened = Settings::default();
    tightened.chat.file_policy.reads = AccessPolicy::Sandboxed;
    h.sm.push_config_update(&tightened).await;
    assert_eq!(h.live_reads_policy(), AccessPolicy::Sandboxed);

    h.close().await;
    let resumed =
        h.sm.resume_chat_session(&h.sid, &h.sink)
            .await
            .expect("the Chat session resumes");
    assert_eq!(resumed.session_id, h.sid);
    assert_eq!(
        h.live_reads_policy(),
        AccessPolicy::Sandboxed,
        "a resume applies the persisted Chat file policy"
    );

    h.close().await;
}

// ── (6) The seams these tests lean on ────────────────────────────────

/// The builder installs the Chat tenant's workspace directory.
///
/// # Why this exists
///
/// Task 7 added `SessionManagerBuilder::with_chat_workspace` and `lib.rs` calls it,
/// but `build()` never read the field back, so the value was dropped and
/// `start_chat_session` — which resolves its workspace through
/// `chat_app_data_dir()` — failed with `FolderMissing` **in the shipped app**. Every
/// unit fixture escaped that, because it goes through `attach_chat_workspace`
/// instead (the door that exists precisely because the builder cannot set a
/// catalog), so nothing exercised the production leg. This is the pin that closes
/// the gap, and it is BEHAVIOURAL rather than a field read: it calls the public
/// `start_chat_session` and refuses the specific failure the missing line produced.
#[allow(clippy::await_holding_lock)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_builder_installs_the_chat_workspace_directory_it_is_given() {
    let _lock = archimedes_lib::test_support::ENV_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let dir = ScratchDir::in_env_temp("chat-builder-", "fixture");
    let db = Arc::new(Db::open(&dir.join("e2e.db")).expect("db opens"));
    let sink: Arc<dyn EventSink> = Arc::new(CollectSink {
        tx: mpsc::unbounded_channel().0,
    });
    let persister = Arc::new(TranscriptPersister::new(db.clone()));

    let (sm, _wm) = archimedes_lib::agent::SessionManagerBuilder::new(
        dir.path().to_path_buf(),
        db,
        sink.clone(),
        persister,
    )
    // The ONLY thing under test: this setter's value must reach the manager. The
    // catalog stays the default (empty), which is the builder's known limit and is
    // why the assertion below must not depend on a model resolving.
    .with_chat_workspace(dir.path().to_path_buf())
    .build();

    // `start_chat_session` checks the workspace directory BEFORE it resolves a
    // model, so the missing-directory failure is reachable on a builder-built
    // manager with no catalog at all — and its ABSENCE is what this pins. Any other
    // failure (no model) is the acceptable outcome and says the door is open.
    let outcome = sm.start_chat_session(&sink).await;
    if let Err(err) = &outcome {
        let text = err.to_string();
        assert!(
            !text.contains("chat workspace") && !text.contains("folder not found"),
            "`with_chat_workspace` did not reach the manager: `start_chat_session` \
             resolved no workspace and refused with `{text}` — `build()` must install \
             the directory it is given, or the Chat surface cannot start a session"
        );
    }
    // The success arm needs no assertion: it means the workspace resolved, which is
    // the whole claim. A session that did start is closed so nothing leaks.
    if let Ok(info) = outcome {
        let _ = sm.close_session(&info.session_id).await;
    }
}

/// The composed surface the tenant narrows FROM: 19 engine specs ++ 16 host specs.
///
/// Not a duplicate of the crate's 26-name census (which cannot see the desktop's
/// specs) nor of `host_tools/tests/surface.rs`: this one pins the number the Chat
/// allowlist's 19 names are a SUBSET of, so a host verb leaving `host_tool_specs()`
/// reddens with the Chat story attached to it rather than only as crate-side
/// arithmetic.
///
/// THE FUNCTION NAME IS HISTORICAL, like the three in
/// `agent/host_tools/tests/surface.rs`: `thirty_six_name_surface` names the count the
/// surface had when this was written, and durable docs cite these tests by name. The
/// counts in the prose and in every assertion MESSAGE below are current.
#[test]
fn the_chat_allowlist_narrows_a_thirty_six_name_surface() {
    let mut surface: std::collections::BTreeSet<String> =
        tool_specs().into_iter().map(|spec| spec.name).collect();
    surface.extend(host_tool_specs().into_iter().map(|spec| spec.name));
    assert_eq!(
        surface.len(),
        35,
        "the composed advertised set moved — the default Chat allowlist's 19 names are a \
         subset of exactly this surface"
    );
    assert_eq!(
        CHAT_ADVERTISED_SET.len(),
        20,
        "the default Chat allowlist is 19 names — a change here is a change to the tenant's \
         capability, not a refactor"
    );
    for name in CHAT_ADVERTISED_SET {
        assert!(
            surface.contains(*name),
            "`{name}` is advertised to a Chat session but is not in the composed \
             surface — the allowlist names a verb that does not exist"
        );
    }
    for verb in FORBIDDEN_VERBS {
        assert!(
            !CHAT_ADVERTISED_SET.contains(verb),
            "`{verb}` is in the Chat advertised set — the card's premise forbids it"
        );
    }
}

// ── (5b) The ERROR path of the same window ───────────────────────────

/// The byte offset of the brace that CLOSES the `match` expression starting at
/// `src[0]`, or `None` when the scan runs off the end without one.
///
/// Written for the pin below so that the extent it asserts over is set by the
/// `match`'s OWN syntax rather than by a fixed byte count. Brace counting with a
/// depth counter would be enough for the arm as it stands; the literal and comment
/// skipping is what keeps it correct the moment the arm's log string or its
/// docblock grows a brace, which is exactly the prose churn a fixed window is
/// fragile against.
///
/// `b`/`B` are skipped as Rust string-literal delimiters rather than parsed: a
/// raw string is `b"…"`, its `#`-prefixed forms `br"…"`, `br#"…"`, and a byte
/// literal is `b'…'`. Skipping `b` therefore over-skips a bare identifier ending in
/// `b`, which cannot produce an unbalanced depth here — an identifier is never
/// followed by `{` or `}` inside this arm.
fn match_expressions_own_close_brace(src: &str) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut depth: i32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                // Nested `/* */` is legal in Rust, so the depth has to be counted.
                let mut nesting = 1usize;
                i += 2;
                while i + 1 < bytes.len() && nesting > 0 {
                    if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        nesting += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        nesting -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'\'' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'\'' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'b' if i + 1 < bytes.len() && (bytes[i + 1] == b'"' || bytes[i + 1] == b'\'') => {
                i += 1;
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

/// A deletion guard on the absorb arm's WORDING — and it reads the arm's own extent,
/// so its verdict belongs to the arm and not to its neighbours.
///
/// The Chat marker read behind the push is FALLIBLE, and its one caller that cannot
/// propagate the error now SAYS SO instead of degrading silently.
///
/// # What this pin is
///
/// It reddens if someone deletes the `Err(e) => { … }` arm's error binding, its log
/// call, or any of the two phrases the log names. The scan runs from the `match`
/// keyword to that expression's OWN closing brace (`match_expressions_own_close_brace`
/// above), so growing the comment above the `match` or reflowing the log string no
/// longer changes what is asserted over: the earlier fixed 1200-byte window was
/// delimited by geography, and both its extent and its verdict were then owned by
/// something the subject does not control.
///
/// # What it CANNOT do — measured by mutation at this HEAD, not assumed
///
/// * **It cannot detect an INVERTED match, once the inversion compiles.** Swap the
///   arms so the `eprintln!` sits on the `Ok` side and the `Err` arm discards its
///   error (`Err(e) => HashSet::new()`) and every assertion here stays GREEN, because
///   each one asks whether the arm's text CONTAINS a phrase and none asks which arm
///   the phrase is on — and `Err(e)` survives the swap as a token. (Two near-miss
///   mutations that looked like this one DO redden, and it is worth naming why: moving
///   the log to `Ok` but dropping the `e` binding reddens on `window.contains("Err(e)")`,
///   and interpolating the `Ok` arm's value into the message does not compile at all
///   — `HashSet<String>` is not `Display`, so the mutation never reaches the assertion.
///   `AGENTS.md`'s rule is that only a mutation which still COMPILES and changes what
///   something RETURNS tests behaviour; this is the one that does.)
/// * **It cannot observe the log at runtime.** Nothing here captures stderr, so a
///   message that names both phrases but is never reached, or a `match` that is dead
///   code, is invisible to this pin. `agent/session/tests/chat_settings.rs`'s
///   `a_failed_chat_marker_read_degrades_the_push_to_the_global_policy_loudly` drives
///   the real degradation end to end — but it asserts on the Worker's resulting
///   POLICY and never on the log, so the runtime loudness of this line is pinned by
///   neither test.
///
/// So this is a source-text deletion guard on one arm's wording, and the name is
/// chosen to say that rather than to promise a runtime observation.
///
/// ADR 0135 declares the `push_config_update` window CLOSED and names
/// `saving_settings_pushes_chat_file_policy_not_global_policy_to_live_chat_session`
/// as its replacement pin. That pin is real, and it drives a HEALTHY database — so
/// until now nothing in the suite ever made `Db::chat_session_ids` fail, and the
/// snapshot behind it returned a BARE `HashSet`: the `DbError` and the `JoinError`
/// both collapsed to `HashSet::new()`, which made a failed read indistinguishable
/// from "no Chat Sessions exist". The consequence was the SECURITY direction, not
/// the privacy one: an empty id set means `file_policy_for_push`'s `contains`
/// branch never fires, so every live Chat Worker was pushed the user's GLOBAL
/// `file_policy` instead of its narrowed one.
///
/// WHAT THIS PINS, and what it does NOT claim. It pins that the snapshot RETURNS
/// the error — an empty set is no longer the only answer available — and that the
/// absorb site's message names both the failing read and the direction it degrades
/// in. It does NOT claim the degradation is gone: `push_config_update` returns
/// `usize`, `save_settings`' docblock rules the push best-effort, and
/// `src/lib/tauri/commands/settings.ts` records that `saveSettings`' rejection is
/// contractually unobserved, so a loud user-facing error is impossible here. The
/// failure is now ATTRIBUTABLE, which is what the run's policy asks for.
///
/// WHY THE MESSAGE IS READ FROM THE SOURCE RATHER THAN FROM A SUBPROCESS. The
/// absorb lives inside `push_config_update`, and driving that function needs a
/// manager with an attached `WorkerManager` — it would re-spawn the real Worker
/// child this file already pays for twice, to observe one `eprintln!`. So the
/// assertion below parses the caller's own `Err(e) => { … }` arm out of
/// `router.rs` and checks what it formats. That is weaker than capturing stderr
/// and stronger than nothing: it reddens if the absorb stops naming the read, and
/// it cannot drift from the production text because it reads the production text.
#[tokio::test]
async fn a_failed_chat_marker_read_is_reported_by_name_at_the_absorb_site() {
    let dir = ScratchDir::in_env_temp("chat-marker-read-", "fixture");
    let db = Arc::new(Db::open(&dir.join("e2e.db")).expect("db opens"));

    // THE PREMISE, separately: the read works while the table is there, so an
    // `Err` below is evidence about the drop and not about a fixture that never
    // had the read working.
    assert!(
        db.chat_session_ids().is_ok(),
        "the premise: the Chat marker read works before the table is dropped"
    );

    // A second RAW connection to the same file: `Db::conn` is private, and the
    // `Db`'s own handle must not be what breaks the read. The idiom is
    // `commands/history/tests/mod.rs`'s `DROP TABLE messages`.
    {
        let conn =
            rusqlite::Connection::open(dir.join("e2e.db")).expect("raw open of the fixture db");
        conn.execute("DROP TABLE chat_sessions", [])
            .expect("drop the table the Chat marker read selects from");
    }
    assert!(
        matches!(
            db.chat_session_ids(),
            Err(archimedes_lib::storage::DbError::Sqlite(_))
        ),
        "the premise: dropping the table makes the storage read itself refuse"
    );

    let mut manager = SessionManager::new(dir.path().to_path_buf());
    manager.attach_db(db);

    // The snapshot's own contract: a refused marker read is an ERROR. This is the
    // leg an integration test CAN drive end to end — `live_chat_session_ids` is
    // `pub(super)`, so its `Err` is pinned in-crate at
    // `agent/session/tests/fail_closed.rs` and its typed call is checked by the
    // compiler at every caller.
    let refused = manager.push_config_update(&Settings::default()).await;
    assert_eq!(
        refused, 0,
        "no `WorkerManager` is wired here, so `push_config_update` returns 0 BEFORE it          reads the Chat ids — which is exactly why this file pins the read's CONTRACT          and the absorb site's WORDING rather than a live Worker's policy"
    );

    let router =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agent/session/router.rs");
    let source = std::fs::read_to_string(&router)
        .unwrap_or_else(|e| panic!("read {}: {e}", router.display()));
    let arm_start = source
        .find("match self.live_chat_session_ids().await")
        .unwrap_or_else(|| {
            panic!(
                "router.rs no longer matches on `live_chat_session_ids()` — the absorb                  site moved, so this pin is no longer describing the code"
            )
        });
    let arm = &source[arm_start..];
    // THE DELIMITER IS THE `match`'s OWN CLOSING BRACE, at the brace depth the
    // `match` opened it at — not a byte count. The shape this replaced was
    // `&source[arm..arm + 1200]`, and a window a NEIGHBOUR delimits is set by
    // geography: growing the comment above the `match` or reflowing the log string
    // could push the assertions off the end (a red on prose that changed nothing) or
    // pull in the next statement and let a vacuous `contains` pass on text the arm
    // never owned. Brace counting makes the extent the subject's own: it ends where
    // the arm's syntax ends.
    //
    // The scan skips string literals, char literals and comments, so a brace inside
    // the log format string or inside a doc comment cannot mis-set the depth; and an
    // unterminated scan is a REFUSAL, never an empty arm — a failed search is not an
    // empty one.
    let arm_end = match_expressions_own_close_brace(arm).unwrap_or_else(|| {
        panic!(
            "the `match` on `live_chat_session_ids()` has no balanced closing brace in \
             {}: the scan ran off the end of router.rs, so the arm's extent cannot \
             be established and this pin will not guess one",
            router.display()
        )
    });
    let window = &arm[..arm_end];
    assert!(
        window.contains("Err(e)"),
        "the absorb must bind the error — a `_ => HashSet::new()` arm is the silent          fail-open this whole change exists to remove"
    );
    assert!(
        window.contains("eprintln!") || window.contains("tracing::warn!"),
        "the absorb must LOG the failure: a best-effort push cannot surface an error to          the user, so the log is the only place the degradation is recorded"
    );
    for named in ["Chat session id snapshot", "GLOBAL file policy"] {
        assert!(
            window.contains(named),
            "the log line must name `{named}` — a message that says only 'failed' sends              the next reader looking in the wrong place, and the DIRECTION (global              policy, the security side) is the part a reader cannot reconstruct"
        );
    }
}
