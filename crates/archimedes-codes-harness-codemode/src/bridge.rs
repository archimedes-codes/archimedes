//! The decoupled `codemode` bridge: `tools.*` globals, the nested-call gate
//! corridor, live/final `details.calls` snapshots, and `searchTools` /
//! `describeTool`.
//!
//! All host interactions cross [`CodemodeHost`], so `archimedes-codes-harness-codemode`
//! isolates `rquickjs` depending ONLY on `archimedes-codes-harness-core` (no dependency
//! on `coding`, `mcp`, `web`, or `worker`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::engine::{race_turn, CodemodeEngine, EngineLimits, ScriptEnd, CODEMODE_MEMORY_LIMIT};
use archimedes_codes_harness_core::core_tool::{cancelled_tool_result, unknown_param_error};
use archimedes_codes_harness_core::core_types::{ContentBlock, ToolResult};
use archimedes_codes_harness_core::provider_types::{ToolCall, ToolSpec};

/// The script's wall-clock bound (spec §7.1's budget for one `codemode` call).
const WALL_CLOCK: Duration = Duration::from_secs(300);
/// The JS stack cap — C1's `EngineLimits` documents 256 KiB as the crate default.
const STACK_BYTES: usize = 256 * 1024;
/// The MCP request/list bound for the bridge's discovery paths.
const MCP_TIMEOUT: Duration = Duration::from_secs(60);
/// Post-script drain cap for unawaited nested calls.
const ORPHAN_DRAIN: Duration = Duration::from_secs(30);

/// The row's `args`. `request.headers` is a `Vec<(String, String)>`, which serde
/// serialises as an ARRAY OF PAIRS. Flatten it to a JSON object here so a
/// transcript reader sees `{"content-type": "text/html"}` rather than a list of
/// two-element arrays.
fn arguments_json(request: &FetchRequest) -> Value {
    let mut headers = serde_json::Map::new();
    for (k, v) in &request.headers {
        headers.insert(k.clone(), Value::String(v.clone()));
    }
    json!({
        "url": request.url,
        "method": request.method,
        "headers": Value::Object(headers),
    })
}

/// The row's `text`: status line, content type, then the body. Keep it terse.
///
/// Reached ONLY on the `Ok` half of [`CodemodeHost::dispatch_fetch`]; a refusal
/// arrives as `Err(String)` and becomes a `ToolResult::fail` before this runs.
fn render_fetch(value: &Value) -> String {
    let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
    let ctype = value
        .get("contentType")
        .and_then(Value::as_str)
        .unwrap_or("");
    let body = value.get("body").and_then(Value::as_str).unwrap_or("");
    format!("HTTP {status} {ctype}\n\n{body}")
}

/// Pure MCP tool metadata surfaced to `searchTools` and `describeTool` without
/// coupling `archimedes-codes-harness-codemode` to `archimedes-codes-harness-mcp`.
#[derive(Debug, Clone)]
pub struct CodemodeMcpTool {
    pub name: String,
    pub description: Option<String>,
    pub input_schema: Value,
}

/// One `fetch()` request from a script, spelled entirely in codemode-owned types so
/// `archimedes-codes-harness-codemode` keeps depending ONLY on `archimedes-codes-harness-core`
/// (bridge.rs:5-7). `headers` is a Vec, NOT a HashMap: a HashMap's iteration order
/// would make the header set non-deterministic across runs.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    pub url: String,
    pub method: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

/// Gate verdict returned by [`CodemodeHost::gate_nested`].
#[derive(Debug, Clone)]
pub enum CodemodeGateOutcome {
    Allow,
    Deny(ToolResult),
}

/// Host seam consumed by [`exec_codemode`].
pub trait CodemodeHost: Send + Sync {
    /// Advertised tool specs for the current session (already filtered by
    /// `enabled_tools` and child restrictions).
    fn advertised_specs(&self) -> Vec<ToolSpec>;

    /// Whether `name` passes the session's `enabled_tools` filter.
    fn is_tool_enabled(&self, name: &str) -> bool;

    /// Whether `name` is callable from inside a codemode script (`ScriptAccess::Allowed`).
    fn is_script_callable(&self, name: &str) -> bool;

    /// Which tool name the host uses to mean "a script may reach the network",
    /// or `None` when this host has no such notion.
    ///
    /// `fetch()` is a JS GLOBAL and not an advertised tool, so `is_tool_enabled("fetch")`
    /// has never heard of it and the enabled-tools filter cannot gate it by name. The
    /// name this returns is therefore the PROXY the filter uses: the global is honoured
    /// only while that tool is still on the session's allow-list.
    ///
    /// It answers `fetch_content` because that is the engine built-in whose `Mode::Raw`
    /// path already calls `safe_fetch` (`archimedes-codes-harness-web/src/extract/mod.rs`),
    /// and ADR 0146's whole argument for the global is that "a script can already reach
    /// the network today" THROUGH IT. When a user removes `fetch_content` from
    /// `enabled_tools` they have removed the network, and the global must go with it —
    /// otherwise a session configured `["codemode", "read"]` keeps a second, wider door
    /// (write methods, headers, a request body) open behind a tool the user disabled.
    /// ADR 0146 says `fetch` is ungated because the policy vocabulary (`POLICIED_TOOLS`,
    /// `PolicyDirection`) is path-shaped and cannot express egress; that is a claim about
    /// the POLICY gate, not about the ALLOW-LIST, and this is the allow-list half.
    fn network_gate_tool(&self) -> Option<&'static str> {
        None
    }

    /// Run the host's policy / permission gate for a nested call.
    fn gate_nested<'a>(
        &'a self,
        call: &'a ToolCall,
        turn: &'a CancellationToken,
    ) -> BoxFuture<'a, CodemodeGateOutcome>;

    /// Execute an already-gated nested call (registry entry or MCP proxy).
    fn dispatch_nested<'a>(
        &'a self,
        call: &'a ToolCall,
        turn: &'a CancellationToken,
    ) -> BoxFuture<'a, ToolResult>;

    /// Stream a live `tool_execution_update` snapshot for the parent `codemode`
    /// call.
    fn emit_live_update(&self, tool_call_id: &str, tool_name: &str, args: Value, partial: Value);

    /// Configured MCP server names for `searchTools` / `describeTool`.
    fn mcp_server_names(&self) -> Vec<String>;

    /// List tools served by one MCP server for `searchTools` / `describeTool`.
    fn mcp_list_tools<'a>(
        &'a self,
        server: &'a str,
        turn: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<Vec<CodemodeMcpTool>, String>>;

    /// Run one `fetch()` global request against the host's egress funnel.
    ///
    /// Returns the four-key contract `{status, url, contentType, body}` or the
    /// refusal sentence. The `Ok` half is a `serde_json::Value`, NOT a host type:
    /// this crate depends on neither `-web` nor `reqwest`, so the value crosses the
    /// seam as JSON and the caller's `-web` types stay theirs. `Err` is a REFUSAL
    /// that RESOLVES as `isError: true` in JS — it never throws (a throw would
    /// reject the script's top-level promise).
    ///
    /// Both lifetimes are named explicitly, as every other method on this trait
    /// does: with elision `'_` resolves to ONE lifetime and an impl body that holds
    /// `&self` past the `&Token` borrow fails to compile.
    fn dispatch_fetch<'a>(
        &'a self,
        request: FetchRequest,
        turn: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Value, String>>;
}

/// Argument-level script exclusion: `mcp` `action: "auth"` opens the user's
/// browser and blocks on a human consent flow.
pub fn interactive_args(name: &str, args: &Value) -> Option<String> {
    if name != "mcp" {
        return None;
    }
    let action = args.get("action").and_then(Value::as_str)?;
    if action == "auth" {
        return Some(
            "mcp action \"auth\" is not callable from a codemode script (it opens the \
             user's browser and waits on a human)"
                .to_string(),
        );
    }
    None
}

/// One nested call's status, in the frozen element shape (`running` / `ok` /
/// `error` / `denied`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum NestedStatus {
    Running,
    Ok,
    Error,
    Denied,
}

/// ONE nested call's row in the frozen `details.calls` contract.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NestedRow {
    pub tool_call_id: String,
    pub tool_name: String,
    pub args: Value,
    pub status: NestedStatus,
    pub text: String,
    pub is_error: bool,
    pub details: Value,
}

impl NestedRow {
    fn starting(tool_call_id: String, tool_name: String, args: Value) -> Self {
        Self {
            tool_call_id,
            tool_name,
            args,
            status: NestedStatus::Running,
            text: String::new(),
            is_error: false,
            details: json!({}),
        }
    }

    fn settle(&mut self, result: &ToolResult, denied: bool) {
        self.text = joined_text(result);
        self.is_error = result.is_error || denied;
        self.status = if denied {
            NestedStatus::Denied
        } else if result.is_error {
            NestedStatus::Error
        } else {
            NestedStatus::Ok
        };
        self.details = result.details.clone().unwrap_or_else(|| json!({}));
    }
}

fn joined_text(result: &ToolResult) -> String {
    let parts: Vec<&str> = result
        .content
        .iter()
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            ContentBlock::Image { .. } => None,
        })
        .collect();
    parts.join("\n")
}

fn uniform_json(row: &NestedRow) -> Value {
    json!({
        "text": row.text,
        "isError": row.is_error,
        "details": row.details,
    })
}

#[derive(Debug, Default)]
struct RowBook {
    settled: Vec<NestedRow>,
    running: Vec<NestedRow>,
}

impl RowBook {
    fn start(&mut self, row: NestedRow) {
        self.running.push(row);
    }

    fn finish(&mut self, row: NestedRow) {
        if let Some(at) = self
            .running
            .iter()
            .position(|r| r.tool_call_id == row.tool_call_id)
        {
            self.running.remove(at);
        }
        self.settled.push(row);
    }

    fn snapshot(&self) -> Vec<Value> {
        self.settled
            .iter()
            .chain(self.running.iter())
            .filter_map(|row| serde_json::to_value(row).ok())
            .collect()
    }
}

enum HostRequest {
    Call {
        name: String,
        arguments: Value,
        respond: oneshot::Sender<String>,
    },
    Search {
        query: String,
        limit: Option<usize>,
        respond: oneshot::Sender<String>,
    },
    Describe {
        name: String,
        respond: oneshot::Sender<String>,
    },
    /// A `fetch()` global request. Carries the SAME `oneshot::Sender<String>` as the
    /// three variants above — a JSON string, not a `Result` — so the JS side
    /// `JSON.parse`s it the way `searchTools` does.
    Fetch {
        request: FetchRequest,
        respond: oneshot::Sender<String>,
    },
}

struct WallClock {
    base: Instant,
    deadline_ns: Arc<AtomicU64>,
}

const NO_DEADLINE: u64 = u64::MAX;

impl WallClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            deadline_ns: Arc::new(AtomicU64::new(NO_DEADLINE)),
        }
    }
}

fn arm_deadline(base: &Instant, clock: &AtomicU64, wall_clock: Duration) -> u64 {
    let at = base.elapsed().as_nanos() as u64 + wall_clock.as_nanos() as u64;
    clock.store(at, Ordering::Release);
    at
}

fn clock_expired(base: &Instant, at: u64) -> bool {
    at != NO_DEADLINE && base.elapsed().as_nanos() as u64 >= at
}

/// Project `specs` down to the callable subset using `is_callable`.
pub fn callable_specs_with(specs: &[ToolSpec], is_callable: impl Fn(&str) -> bool) -> Vec<Value> {
    specs
        .iter()
        .filter(|spec| is_callable(&spec.name))
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "parameters": spec.parameters,
            })
        })
        .collect()
}

const PRELUDE: &str = r#"
globalThis.tools = {};
function __codemodeUniform(raw) {
  if (raw && typeof raw === "object") {
    return {
      text: typeof raw.text === "string" ? raw.text
          : (raw.text === undefined ? "" : String(raw.text)),
      isError: raw.isError === true,
      details: (raw.details && typeof raw.details === "object") ? raw.details : {},
    };
  }
  return { text: raw === undefined ? "" : String(raw), isError: true, details: {} };
}
function __codemodeBind(name) {
  return async function (args) {
    var payload;
    try {
      payload = (args === undefined || args === null) ? "{}" : JSON.stringify(args);
    } catch (e) {
      return { text: "args are not JSON-serializable: " + String(e), isError: true, details: {} };
    }
    if (typeof payload !== "string") {
      return { text: "args must be a plain object of JSON values", isError: true, details: {} };
    }
    return __codemodeUniform(JSON.parse(await __codemodeCall(name, payload)));
  };
}
for (var __i = 0; __i < ALL_TOOLS.length; __i++) {
  globalThis.tools[ALL_TOOLS[__i].name] = __codemodeBind(ALL_TOOLS[__i].name);
}
globalThis.searchTools = async function (query, opts) {
  var options;
  try {
    options = (opts === undefined || opts === null) ? "{}" : JSON.stringify(opts);
  } catch (e) {
    options = "{}";
  }
  if (typeof options !== "string") { options = "{}"; }
  return JSON.parse(await __codemodeSearchTools(String(query), options));
};
globalThis.describeTool = async function (name) {
  return JSON.parse(await __codemodeDescribeTool(String(name)));
};
// A real JS global, not a tool binding: `ALL_TOOLS` is the advertised spec set, and
// a global is not a spec, so `searchTools` / `describeTool` will never show this one
// (the discoverability cost is named in ADR 0146 and in codemode-known-gaps).
//
// It returns a PLAIN OBJECT with exactly four keys — `status`, `url`, `contentType`,
// `body` — and NOT the uniform `{text, isError, details}` triple, because that triple
// is the shape of a TOOL call's answer and this is not a tool: `Response` does not
// exist in the realm either, so faking one would drag `Headers` with it. No
// `truncated` (safe_fetch never truncates), no `byteLength` (bytes versus JS's
// UTF-16 code units diverge on any non-ASCII body), no `encoded` (the response header
// map does not exist, so `Content-Encoding` is discarded and the gap is undetectable).
//
// A refusal RESOLVES as an object carrying `isError: true` and the refusal sentence in
// `text` — it never throws. A throw would reject the script's top-level promise, which
// interacts badly with the `Promise.all` batching this crate's tests pin; and the
// host's answer is already the uniform triple as a JSON string, so a refusal arrives
// ready-formed and a success is the four keys re-wrapped into it.
globalThis.fetch = async function (url, opts) {
  var options;
  try {
    options = (opts === undefined || opts === null) ? "{}" : JSON.stringify(opts);
  } catch (e) {
    return { text: "fetch options are not JSON-serializable: " + String(e),
             isError: true, details: {} };
  }
  if (typeof options !== "string") { options = "{}"; }
  // `String(url)` so a non-string cannot silently become the literal "undefined"
  // and be requested as a relative path.
  var answer = JSON.parse(await __codemodeFetch(String(url), options));
  // A REFUSAL CARRIES `{text, isError, details}` AND NOT THE FOUR KEYS — so check
  // `isError` BEFORE reading `body`. `details` is `{}` on a refusal, which includes a
  // CANCELLED turn: `spawn_fetch`'s pre-await short-circuit settles with
  // `cancelled_tool_result()`, whose `details` is `None` and therefore serialises to
  // `json!({})`, so `await fetch(u)` on a torn-down turn resolves
  // `{text: "cancelled", isError: true, details: {}}`. A script doing `r.body.length`
  // without checking `isError` first gets a `TypeError`.
  //
  // That is DELIBERATE and is not a bug to fix here: every `tools.*` refusal has the
  // same three-key shape (the card's Decision 5 — a refusal is a sentence, not a
  // result), the turn is already being torn down, and inventing a four-key cancellation
  // object would make `fetch` the one door whose refusal lies about its shape. Recorded
  // in `codemode-known-gaps.md` §11.
  if (answer.isError === true) { return answer; }
  // THE FOUR KEYS COME OUT OF `answer.details`, NOT OFF `answer` ITSELF. The host
  // answers the uniform `{text, isError, details}` triple — the same envelope every
  // `tools.*` binding uses — and the four-key object the script sees is the row's
  // `details`, which is the fetch's own `{status, url, contentType, body}`.
  //
  // Reading `answer.status` instead of `answer.details.status` is NOT a type error and
  // NOT a silent `undefined` on the object's keys: it produces an object whose four
  // keys are all present and all `undefined`, which `JSON.stringify` then drops
  // entirely, so the script sees `{}`. Measured, and the reason this sentence exists.
  var result = answer.details;
  return { status: result.status, url: result.url, contentType: result.contentType,
           body: result.body };
};
globalThis.__codemodeStringify = function (value) {
  if (typeof value === "string") { return value; }
  if (value === undefined || value === null) { return ""; }
  try {
    var encoded = JSON.stringify(value);
    return encoded === undefined ? String(value) : encoded;
  } catch (e) {
    return String(value);
  }
};
"#;

fn install_world(
    ctx: rquickjs::Ctx<'_>,
    callable: &[Value],
    request_tx: mpsc::UnboundedSender<HostRequest>,
) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    let catalog: Vec<Value> = callable
        .iter()
        .map(|spec| json!({ "name": spec["name"], "description": spec["description"] }))
        .collect();
    let all: rquickjs::Value<'_> =
        ctx.json_parse(serde_json::to_string(&catalog).unwrap_or_else(|_| "[]".into()))?;
    globals.set("ALL_TOOLS", all)?;

    let tx = request_tx.clone();
    globals.set(
        "__codemodeCall",
        rquickjs::Function::new(
            ctx.clone(),
            rquickjs::function::Async(move |name: String, args_json: String| {
                let tx = tx.clone();
                async move {
                    let arguments = match serde_json::from_str::<Value>(&args_json) {
                        Ok(value) if value.is_object() => value,
                        _ => {
                            return rquickjs::Result::Ok(
                                json!({
                                    "text": "args must be a plain object of JSON values",
                                    "isError": true,
                                    "details": {},
                                })
                                .to_string(),
                            )
                        }
                    };
                    let (respond, answer) = oneshot::channel();
                    if tx
                        .send(HostRequest::Call {
                            name,
                            arguments,
                            respond,
                        })
                        .is_err()
                    {
                        return rquickjs::Result::Ok(
                            json!({
                                "text": "codemode: the script host is no longer running",
                                "isError": true,
                                "details": {},
                            })
                            .to_string(),
                        );
                    }
                    let text = answer.await.unwrap_or_else(|_| {
                        json!({"text": "cancelled", "isError": true, "details": {}}).to_string()
                    });
                    rquickjs::Result::Ok(text)
                }
            }),
        ),
    )?;

    let tx = request_tx.clone();
    globals.set(
        "__codemodeSearchTools",
        rquickjs::Function::new(
            ctx.clone(),
            rquickjs::function::Async(move |query: String, opts_json: String| {
                let tx = tx.clone();
                async move {
                    let limit = serde_json::from_str::<Value>(&opts_json)
                        .ok()
                        .and_then(|opts| {
                            opts.get("limit")
                                .and_then(Value::as_u64)
                                .map(|n| n as usize)
                        });
                    let (respond, answer) = oneshot::channel();
                    if tx
                        .send(HostRequest::Search {
                            query,
                            limit,
                            respond,
                        })
                        .is_err()
                    {
                        return rquickjs::Result::Ok("{}".to_string());
                    }
                    rquickjs::Result::Ok(answer.await.unwrap_or_else(|_| "{}".to_string()))
                }
            }),
        ),
    )?;
    let tx = request_tx.clone();
    globals.set(
        "__codemodeDescribeTool",
        rquickjs::Function::new(
            ctx.clone(),
            rquickjs::function::Async(move |name: String| {
                let tx = tx.clone();
                async move {
                    let (respond, answer) = oneshot::channel();
                    if tx.send(HostRequest::Describe { name, respond }).is_err() {
                        return rquickjs::Result::Ok("null".to_string());
                    }
                    rquickjs::Result::Ok(answer.await.unwrap_or_else(|_| "null".to_string()))
                }
            }),
        ),
    )?;

    // The `fetch` global's Rust half. It is a SECOND insertion site from the JS
    // wrapper in `PRELUDE`: this binding runs before `ctx.eval(PRELUDE)` below, and
    // the wrapper is what a script actually calls.
    //
    // It MUST be `function::Async` and must never become a blocking binding:
    // `run_script` drives the script through `engine.context().async_with(...)`, and
    // that future holds the runtime's inner lock across `Poll::Pending` — which is
    // why every host interaction here hands work to the tokio side over `mpsc` and
    // awaits a `oneshot` instead. Rust I/O inside the parked context deadlocks
    // against the runtime lock.
    //
    // The host's answer is the uniform `{text, isError, details}` triple as a JSON
    // STRING, so the wrapper can `JSON.parse` it exactly as `searchTools` does —
    // there is no second envelope for `fetch` to decode.
    let tx = request_tx;
    globals.set(
        "__codemodeFetch",
        rquickjs::Function::new(
            ctx.clone(),
            rquickjs::function::Async(move |url: String, opts_json: String| {
                let tx = tx.clone();
                async move {
                    // `opts` is a JSON OBJECT here: the wrapper already stringified
                    // it, so anything unparseable means the JS side was bypassed and
                    // the host must not invent an options set. Refuse loudly rather
                    // than fetching with silently-defaulted options.
                    let options = match serde_json::from_str::<Value>(&opts_json) {
                        Ok(value) if value.is_object() => value,
                        _ => {
                            return rquickjs::Result::Ok(
                                json!({
                                    "text": "fetch options must be a plain object of \
                                             JSON values",
                                    "isError": true,
                                    "details": {},
                                })
                                .to_string(),
                            )
                        }
                    };
                    let headers = match fetch_headers(&options) {
                        Ok(headers) => headers,
                        Err(refusal) => {
                            return rquickjs::Result::Ok(
                                json!({"text": refusal, "isError": true, "details": {}})
                                    .to_string(),
                            )
                        }
                    };
                    let request = FetchRequest {
                        url,
                        method: options
                            .get("method")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        headers,
                        body: match options.get("body") {
                            None | Some(Value::Null) => None,
                            // A body is text as JS spells it; the host turns it into
                            // bytes. A non-string is refused rather than stringified,
                            // so `{body: {}}` cannot become `"[object Object]"`.
                            Some(Value::String(text)) => Some(text.clone()),
                            Some(_) => {
                                return rquickjs::Result::Ok(
                                    json!({
                                        "text": "fetch `body` must be a string",
                                        "isError": true,
                                        "details": {},
                                    })
                                    .to_string(),
                                )
                            }
                        },
                    };
                    // THE ENVELOPE, spelled out rather than left to inference. The
                    // binding answers a JSON STRING, and every one of the four exits
                    // below produces one: a refusal, a dead host, a dropped sender, and
                    // the host's own reply. A missing `.to_string()` here would hand
                    // the `Row` to `IntoJs` instead — which serialises it as `{}` — and
                    // the script would see a four-key-shaped object whose every value is
                    // `undefined`, with no error anywhere. That failure is silent, so
                    // `fetch_returns_the_status_and_body_of_a_200` asserts the four
                    // VALUES and not merely the four key names.
                    let (respond, answer) = oneshot::channel();
                    if tx.send(HostRequest::Fetch { request, respond }).is_err() {
                        return rquickjs::Result::Ok(
                            json!({
                                "text": "codemode: the script host is no longer running",
                                "isError": true,
                                "details": {},
                            })
                            .to_string(),
                        );
                    }
                    match answer.await {
                        Ok(text) => rquickjs::Result::Ok(text),
                        Err(_) => rquickjs::Result::Ok(
                            json!({"text": "cancelled", "isError": true, "details": {}})
                                .to_string(),
                        ),
                    }
                }
            }),
        ),
    )?;

    ctx.eval::<(), _>(PRELUDE)?;
    Ok(())
}

/// Pull `opts.headers` down to a deterministic `Vec<(name, value)>`.
///
/// A `serde_json::Map` preserves the object's own key order when the `preserve_order`
/// feature is off (it is off here), so the pair vector the host receives is stable
/// for a given script. `Vec`, never a `HashMap`: a hash iteration order would make
/// the header SET non-deterministic across runs.
///
/// Values are coerced with `to_string()` on JSON scalars (`"text/html"` for a string,
/// `1` for a number, `true` for a boolean); an object or array value is a refusal,
/// because there is no header spelling for it that a caller would recognise.
fn fetch_headers(options: &Value) -> Result<Vec<(String, String)>, String> {
    let Some(raw) = options.get("headers") else {
        return Ok(Vec::new());
    };
    if raw.is_null() {
        return Ok(Vec::new());
    }
    let Some(object) = raw.as_object() else {
        return Err(
            "fetch `headers` must be a plain object of string values (or null for none)"
                .to_string(),
        );
    };
    let mut headers = Vec::with_capacity(object.len());
    for (name, value) in object {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            _ => {
                return Err(format!(
                    "fetch header `{name}` has a value that is not a string, number or \
                     boolean"
                ))
            }
        };
        headers.push((name.clone(), text));
    }
    Ok(headers)
}

/// Run `args.code` as a JavaScript program in a fresh QuickJS engine, routing
/// every nested `tools.<name>(args)`, `searchTools`, `describeTool` and `fetch`
/// call through [`CodemodeHost`].
pub async fn exec_codemode(
    host: &dyn CodemodeHost,
    parent_call_id: &str,
    args: &Value,
    turn: &CancellationToken,
) -> ToolResult {
    let empty_calls = || json!({ "calls": [] });
    let Some(code) = args.get("code").and_then(Value::as_str) else {
        return ToolResult::fail(
            "codemode: the `code` parameter must be a string of JavaScript".to_string(),
            Some(empty_calls()),
        );
    };
    if code.trim().is_empty() {
        return ToolResult::fail("codemode: script is empty".to_string(), Some(empty_calls()));
    }

    let limits = EngineLimits {
        memory_bytes: CODEMODE_MEMORY_LIMIT,
        stack_bytes: STACK_BYTES,
        wall_clock: WALL_CLOCK,
    };
    let engine = match CodemodeEngine::new(turn.clone(), limits).await {
        Ok(engine) => engine,
        Err(error) => {
            return ToolResult::fail(format!("codemode engine: {error}"), Some(empty_calls()))
        }
    };

    let specs = host.advertised_specs();
    let callable = callable_specs_with(&specs, |name| host.is_script_callable(name));
    let (request_tx, request_rx) = mpsc::unbounded_channel::<HostRequest>();
    let clock = WallClock::new();
    let handler_token = turn.clone();
    let handler_base = clock.base;
    let handler_clock = Arc::clone(&clock.deadline_ns);
    engine
        .runtime()
        .set_interrupt_handler(Some(Box::new(move || {
            handler_token.is_cancelled()
                || clock_expired(&handler_base, handler_clock.load(Ordering::Acquire))
        })))
        .await;

    if let Err(error) = engine
        .with_context(|ctx| install_world(ctx, &callable, request_tx.clone()))
        .await
    {
        return ToolResult::fail(format!("codemode world: {error}"), Some(empty_calls()));
    }
    drop(request_tx);

    let bridge = Bridge {
        host,
        specs: &specs,
        turn,
        parent_call_id: parent_call_id.to_string(),
        parent_args: args.clone(),
        book: Arc::new(StdMutex::new(RowBook::default())),
    };

    let outcome = race_turn(
        bridge.run_script(&engine, &clock, code, request_rx),
        turn,
        WALL_CLOCK,
    )
    .await;

    let end = match outcome {
        Ok(ScriptOutcome::Done(text)) => {
            return ToolResult::ok_text(text, Some(json!({ "calls": bridge.snapshot() })));
        }
        Ok(ScriptOutcome::Ended(end)) => end,
        Err(end) => end,
    };

    let details = json!({ "calls": bridge.snapshot() });
    match end {
        ScriptEnd::Done => ToolResult::ok_text("script completed".to_string(), Some(details)),
        ScriptEnd::Failed(message) => {
            ToolResult::fail(format!("codemode script failed: {message}"), Some(details))
        }
        ScriptEnd::Cancelled => ToolResult::fail("codemode: cancelled".to_string(), Some(details)),
        ScriptEnd::TimedOut => ToolResult::fail("codemode: timed out".to_string(), Some(details)),
    }
}

enum ScriptOutcome {
    Done(String),
    Ended(ScriptEnd),
}

type NestedFuture<'a> = BoxFuture<'a, NestedRow>;

struct Bridge<'a> {
    host: &'a dyn CodemodeHost,
    specs: &'a [ToolSpec],
    turn: &'a CancellationToken,
    parent_call_id: String,
    parent_args: Value,
    book: Arc<StdMutex<RowBook>>,
}

impl Bridge<'_> {
    fn snapshot(&self) -> Vec<Value> {
        self.book
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot()
    }

    async fn run_script(
        &self,
        engine: &CodemodeEngine,
        clock: &WallClock,
        code: &str,
        mut request_rx: mpsc::UnboundedReceiver<HostRequest>,
    ) -> ScriptOutcome {
        let code = code.to_string();
        let turn_in_engine = self.turn.clone();
        let engine_clock = Arc::clone(&clock.deadline_ns);
        let engine_base = clock.base;
        let parent = self.parent_call_id.clone();

        let script_future = engine.context().async_with(async move |ctx| {
            let deadline_at = arm_deadline(&engine_base, &engine_clock, WALL_CLOCK);
            let outcome: rquickjs::Result<String> = async {
                let promise = ctx.eval_promise(code.as_str())?;
                let resolved: rquickjs::Value<'_> =
                    promise.into_future::<rquickjs::Value<'_>>().await?;
                let completion: rquickjs::Value<'_> = match resolved.as_object() {
                    Some(object) => object.get("value").unwrap_or_else(|_| resolved.clone()),
                    None => resolved.clone(),
                };
                let stringify: rquickjs::Function<'_> = ctx.globals().get("__codemodeStringify")?;
                stringify.call::<_, String>((completion,))
            }
            .await;
            match outcome {
                Ok(text) => ScriptOutcome::Done(text),
                Err(error) => ScriptOutcome::Ended(exception_verdict(
                    ctx,
                    &turn_in_engine,
                    &engine_base,
                    deadline_at,
                    error,
                )),
            }
        });
        let mut script = Box::pin(script_future);
        let mut script_outcome: Option<ScriptOutcome> = None;

        let mut seq: u32 = 0;
        let mut inflight: FuturesUnordered<NestedFuture<'_>> = FuturesUnordered::new();

        loop {
            enum Step {
                Script(ScriptOutcome),
                Row(NestedRow),
                Request(Option<HostRequest>),
            }
            let step = tokio::select! {
                biased;
                outcome = &mut script => Step::Script(outcome),
                Some(row) = inflight.next(), if !inflight.is_empty() => Step::Row(row),
                maybe_request = request_rx.recv() => Step::Request(maybe_request),
            };

            match step {
                Step::Script(outcome) => {
                    script_outcome = Some(outcome);
                    self.drain_after_script(&mut inflight, &mut request_rx, &mut seq)
                        .await;
                    break;
                }
                Step::Row(row) => self.settle_row(row),
                Step::Request(Some(HostRequest::Call {
                    name,
                    arguments,
                    respond,
                })) => {
                    let id = format!("{parent}/{seq}");
                    seq += 1;
                    self.start_row(&id, &name, &arguments);
                    self.emit_live();
                    inflight.push(self.spawn_nested(id, name, arguments, respond));
                }
                // The `Call` arm's twin. Register the row HERE and emit the live
                // frame HERE, not inside `spawn_fetch` — that is the contract
                // `spawn_nested` already works under.
                Step::Request(Some(HostRequest::Fetch { request, respond })) => {
                    let id = format!("{parent}/{seq}");
                    seq += 1;
                    self.start_row(&id, "fetch", &arguments_json(&request));
                    self.emit_live();
                    inflight.push(self.spawn_fetch(id, request, respond));
                }
                Step::Request(Some(HostRequest::Search {
                    query,
                    limit,
                    respond,
                })) => {
                    let text = self.search_tools(&query, limit).await;
                    let _ = respond.send(text);
                }
                Step::Request(Some(HostRequest::Describe { name, respond })) => {
                    let text = self.describe_tool(&name).await;
                    let _ = respond.send(text);
                }
                Step::Request(None) => break,
            }
        }

        script_outcome.unwrap_or(ScriptOutcome::Ended(ScriptEnd::Cancelled))
    }

    async fn drain_after_script<'a>(
        &'a self,
        inflight: &mut FuturesUnordered<NestedFuture<'a>>,
        request_rx: &mut mpsc::UnboundedReceiver<HostRequest>,
        seq: &mut u32,
    ) {
        let parent = self.parent_call_id.clone();
        while let Ok(request) = request_rx.try_recv() {
            // EXHAUSTIVE, and the exhaustiveness is the point: the shape this replaces
            // was a `let … else { continue }`, which measured as a SILENT runtime drop
            // — a variant the drain did not name simply never reached the row book and
            // nothing (not even a warning on the dropped line) said so. Naming every
            // variant turns a fifth variant into `error[E0004]` instead.
            match request {
                HostRequest::Call {
                    name,
                    arguments,
                    respond,
                } => {
                    // UNCHANGED from the `let … else` it replaces: start a row, then
                    // push `spawn_nested`.
                    let id = format!("{parent}/{seq}");
                    *seq += 1;
                    self.start_row(&id, &name, &arguments);
                    inflight.push(self.spawn_nested(id, name, arguments, respond));
                }
                // Row-less host interactions. `run_script` answers these inline as
                // they arrive; after the script has ended nobody is awaiting the reply,
                // so the sender is already gone and there is nothing to do. Naming them
                // here (rather than a catch-all `else { continue }`) is what makes a
                // FUTURE variant a compile error instead of a silent drop.
                //
                // ⚠ Do NOT "fix" these by answering them the way `run_script` does:
                // `search_tools` awaits `mcp_list_tools` per server under a 60 s bound,
                // so inline bodies here would let ONE slow MCP server block this whole
                // orphan-drain tail, where today they are skipped.
                HostRequest::Search { respond, .. } | HostRequest::Describe { respond, .. } => {
                    let _ = respond;
                }
                HostRequest::Fetch { request, respond } => {
                    let id = format!("{parent}/{seq}");
                    *seq += 1;
                    self.start_row(&id, "fetch", &arguments_json(&request));
                    inflight.push(self.spawn_fetch(id, request, respond));
                }
            }
        }
        let deadline = tokio::time::Instant::now() + ORPHAN_DRAIN;
        while !inflight.is_empty() {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if let Some(row) = tokio::select! {
                biased;
                Some(row) = inflight.next() => Some(row),
                _ = tokio::time::sleep(remaining) => None,
                _ = self.turn.cancelled() => None,
            } {
                self.settle_row(row);
            } else {
                break;
            }
        }
    }

    fn start_row(&self, id: &str, name: &str, arguments: &Value) -> NestedRow {
        let row = NestedRow::starting(id.to_string(), name.to_string(), arguments.clone());
        self.book
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .start(row.clone());
        row
    }

    fn spawn_nested(
        &self,
        id: String,
        name: String,
        arguments: Value,
        respond: oneshot::Sender<String>,
    ) -> NestedFuture<'_> {
        let mut row = NestedRow::starting(id, name, arguments);
        Box::pin(async move {
            let (result, denied) = self.run_nested(&row).await;
            row.settle(&result, denied);
            let _ = respond.send(uniform_json(&row).to_string());
            row
        })
    }

    /// The `fetch()` sibling of [`Self::spawn_nested`] — a SIBLING, not a route
    /// through it.
    ///
    /// [`Self::run_nested`] is hard-wired to the tool path (enabled-tools filter →
    /// unknown-param check → interactive exclusion → policy gate → registry
    /// dispatch), and a `fetch` row would land on `tool not enabled: fetch` there:
    /// `fetch` is a JS global, not an advertised tool, so no spec names it and
    /// `is_tool_enabled` has never heard of it. The corridor is still wanted — the
    /// row, the live frames, the 30 s orphan-drain tail, cancellation and the
    /// uniform triple — so the future is built here instead and the CALLER registers
    /// the row, exactly as both other sites do.
    fn spawn_fetch(
        &self,
        id: String,
        request: FetchRequest,
        respond: oneshot::Sender<String>,
    ) -> NestedFuture<'_> {
        // Row name is the literal "fetch": `NestedRow::starting` takes a free-form
        // String tool name, and the row is NOT a tool — it never enters the gate.
        //
        // NOTE WHAT THIS FUNCTION DOES *NOT* DO: it does not call `start_row` or
        // `emit_live`. Neither does `spawn_nested` — in BOTH patterns the CALLER
        // registers the row before pushing the future (`run_script`'s `Call` arm for
        // `Call`, and `drain_after_script`'s `Fetch` arm for `Fetch`). So the row is
        // in the book as `running` before this future is polled, and `settle_row`
        // moves it to `settled`. Adding `start_row` here would double-register it.
        let mut row = NestedRow::starting(id, "fetch".to_string(), arguments_json(&request));
        Box::pin(async move {
            // THE ALLOW-LIST LEG. `fetch` is a global, so the enabled-tools filter
            // cannot reach it by name; it is reached THROUGH the host's network proxy
            // tool instead (see `CodemodeHost::network_gate_tool`). Checked HERE, before
            // the dispatch, so that BOTH callers are covered by ONE check: `run_script`'s
            // `Fetch` arm and `drain_after_script`'s `Fetch` arm do not share a helper,
            // and a guard bolted onto either one alone would leave the other half-open.
            //
            // Deliberately settled as an ERROR and not as a DENIAL: `settle` takes
            // `denied` as a separate bool, and `NestedStatus::Denied` would make this row
            // read as a POLICY refusal, while the policy gate is precisely what ADR 0146
            // says has no vocabulary for egress. A refusal is a sentence, and
            // `isError: true` with `details: {}` is the shape every other `tools.*`
            // refusal carries — the same three keys a cancelled turn settles with.
            if let Some(proxy) = self.host.network_gate_tool() {
                if !self.host.is_tool_enabled(proxy) {
                    let refusal = ToolResult::fail(
                        format!(
                            "network access is disabled for this session (`{proxy}` is not \
                             on the enabled-tools list), so the `fetch()` global is unavailable"
                        ),
                        None,
                    );
                    row.settle(&refusal, false);
                    let _ = respond.send(uniform_json(&row).to_string());
                    return row;
                }
            }
            if self.turn.is_cancelled() {
                row.settle(&cancelled_tool_result(), false);
                let _ = respond.send(uniform_json(&row).to_string());
                return row;
            }
            let result = match self.host.dispatch_fetch(request, self.turn).await {
                Ok(value) => ToolResult::ok_text(render_fetch(&value), Some(value)),
                Err(refusal) => ToolResult::fail(refusal, None),
            };
            row.settle(&result, false);
            let _ = respond.send(uniform_json(&row).to_string());
            row
        })
    }

    async fn run_nested(&self, starting: &NestedRow) -> (ToolResult, bool) {
        let nested = ToolCall {
            id: starting.tool_call_id.clone(),
            name: starting.tool_name.clone(),
            arguments: starting.args.clone(),
            defect: None,
        };
        // 0. Cancellation beats everything.
        if self.turn.is_cancelled() {
            return (cancelled_tool_result(), false);
        }
        // 1. Enabled-tools filter.
        if !self.host.is_tool_enabled(&nested.name) {
            return (
                ToolResult::fail(format!("tool not enabled: {}", nested.name), None),
                false,
            );
        }
        // 2. Unknown-param check BEFORE gate.
        if let Some(error) = unknown_param_error(self.specs, &nested) {
            return (ToolResult::fail(error, None), false);
        }
        // 3. Argument-level exclusion (`mcp action: "auth"`).
        if let Some(refusal) = interactive_args(&nested.name, &nested.arguments) {
            return (ToolResult::fail(refusal, None), false);
        }
        // 4. Policy gate.
        match self.host.gate_nested(&nested, self.turn).await {
            CodemodeGateOutcome::Deny(result) => (result, true),
            CodemodeGateOutcome::Allow => (self.dispatch_nested(&nested).await, false),
        }
    }

    async fn dispatch_nested(&self, nested: &ToolCall) -> ToolResult {
        if nested.name != "mcp" && !self.host.is_script_callable(&nested.name) {
            return ToolResult::fail(
                format!(
                    "`{}` is not callable from a codemode script (interactive or \
                     recursive)",
                    nested.name
                ),
                None,
            );
        }
        self.host.dispatch_nested(nested, self.turn).await
    }

    fn settle_row(&self, row: NestedRow) {
        self.book
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .finish(row);
        self.emit_live();
    }

    fn emit_live(&self) {
        let partial = ToolResult::ok_text(
            "codemode: running".to_string(),
            Some(json!({ "calls": self.snapshot() })),
        );
        self.host.emit_live_update(
            self.parent_call_id.as_str(),
            "codemode",
            self.parent_args.clone(),
            serde_json::to_value(&partial).unwrap_or(Value::Null),
        );
    }

    async fn search_tools(&self, query: &str, limit: Option<usize>) -> String {
        let mut hits: Vec<Value> = Vec::new();
        let specs = self.host.advertised_specs();
        for spec in callable_specs_with(&specs, |name| self.host.is_script_callable(name)) {
            let name = spec["name"].as_str().unwrap_or_default();
            let description = spec["description"].as_str().unwrap_or_default();
            if matches_query(query, name, description) {
                hits.push(json!({
                    "name": name,
                    "description": description,
                    "kind": "builtin",
                }));
            }
        }
        let mut skipped: Vec<Value> = Vec::new();
        for server in self.host.mcp_server_names() {
            match self
                .host
                .mcp_list_tools(&server, self.turn, MCP_TIMEOUT)
                .await
            {
                Ok(tools) => {
                    for tool in tools {
                        let description = tool.description.unwrap_or_default();
                        let callable = format!("{server}_{}", tool.name);
                        if matches_query(query, &callable, &description)
                            || matches_query(query, &tool.name, &description)
                        {
                            hits.push(json!({
                                "name": tool.name,
                                "description": description,
                                "kind": "mcp",
                                "server": server,
                                "callable": callable,
                            }));
                        }
                    }
                }
                Err(reason) => skipped.push(json!({ "server": server, "reason": reason })),
            }
        }
        if let Some(limit) = limit {
            hits.truncate(limit);
        }
        json!({ "tools": hits, "skipped": skipped }).to_string()
    }

    async fn describe_tool(&self, name: &str) -> String {
        if let Some(spec) = self
            .host
            .advertised_specs()
            .iter()
            .find(|spec| spec.name == name)
        {
            if !self.host.is_script_callable(name) {
                return json!({
                    "name": name,
                    "error": "not callable from a codemode script (interactive or recursive)",
                })
                .to_string();
            }
            return json!({
                "name": spec.name,
                "kind": "builtin",
                "description": spec.description,
                "parameters": spec.parameters,
            })
            .to_string();
        }
        for server in self.host.mcp_server_names() {
            let Ok(tools) = self
                .host
                .mcp_list_tools(&server, self.turn, MCP_TIMEOUT)
                .await
            else {
                continue;
            };
            if let Some(tool) = tools.into_iter().find(|tool| tool.name == name) {
                return json!({
                    "name": tool.name,
                    "kind": "mcp",
                    "server": server,
                    "description": tool.description,
                    "parameters": tool.input_schema,
                })
                .to_string();
            }
        }
        "null".to_string()
    }
}

fn exception_verdict(
    ctx: rquickjs::Ctx<'_>,
    turn: &CancellationToken,
    base: &Instant,
    deadline_at: u64,
    error: rquickjs::Error,
) -> ScriptEnd {
    if turn.is_cancelled() {
        return ScriptEnd::Cancelled;
    }
    if clock_expired(base, deadline_at) {
        return ScriptEnd::TimedOut;
    }
    if !matches!(error, rquickjs::Error::Exception) {
        return ScriptEnd::Failed(error.to_string());
    }
    let message = ctx
        .catch()
        .as_object()
        .cloned()
        .and_then(rquickjs::Exception::from_object)
        .and_then(|exception| exception.message())
        .unwrap_or_else(|| "unknown exception".to_string());
    ScriptEnd::Failed(message)
}

pub fn matches_query(query: &str, name: &str, description: &str) -> bool {
    let needle = query.to_lowercase();
    needle.is_empty()
        || name.to_lowercase().contains(&needle)
        || description.to_lowercase().contains(&needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use archimedes_codes_harness_core::core_types::ImageRef;

    #[test]
    fn the_nested_row_serializes_the_frozen_element_shape() {
        let row = NestedRow::starting(
            "parent42/3".to_string(),
            "read".to_string(),
            json!({ "path": "a.txt" }),
        );
        let value = serde_json::to_value(&row).expect("a row serializes");
        assert_eq!(value["toolCallId"], "parent42/3");
        assert_eq!(value["toolName"], "read");
        assert_eq!(value["args"]["path"], "a.txt");
        assert_eq!(value["status"], "running");
        assert_eq!(value["text"], "");
        assert_eq!(value["isError"], false);
        assert_eq!(value["details"], json!({}));
        let mut keys: Vec<String> = value.as_object().expect("object").keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "args",
                "details",
                "isError",
                "status",
                "text",
                "toolCallId",
                "toolName"
            ]
        );
    }

    #[test]
    fn settling_a_row_picks_the_status_from_the_gate_and_the_result() {
        let ok = ToolResult::ok_text("hi".to_string(), Some(json!({ "exitCode": 0 })));
        let mut row = NestedRow::starting("p/0".to_string(), "bash".to_string(), json!({}));
        row.settle(&ok, false);
        assert_eq!(row.status, NestedStatus::Ok);
        assert_eq!(row.text, "hi");
        assert!(!row.is_error);
        assert_eq!(row.details, json!({ "exitCode": 0 }));

        let failed = ToolResult::fail("boom".to_string(), None);
        let mut row = NestedRow::starting("p/1".to_string(), "bash".to_string(), json!({}));
        row.settle(&failed, false);
        assert_eq!(row.status, NestedStatus::Error);
        assert!(row.is_error);
        assert_eq!(row.details, json!({}));

        let denial = ToolResult::fail("permission denied".to_string(), None);
        let mut row = NestedRow::starting("p/2".to_string(), "read".to_string(), json!({}));
        row.settle(&denial, true);
        assert_eq!(row.status, NestedStatus::Denied);
        assert!(row.is_error);
    }

    #[test]
    fn the_text_block_is_one_join_and_images_contribute_nothing() {
        let result = ToolResult {
            content: vec![
                ContentBlock::Text {
                    text: "out".to_string(),
                },
                ContentBlock::Image {
                    image: ImageRef {
                        data: "AAA".to_string(),
                        mime_type: "image/png".to_string(),
                    },
                },
                ContentBlock::Text {
                    text: "err".to_string(),
                },
            ],
            details: None,
            is_error: false,
        };
        assert_eq!(joined_text(&result), "out\nerr");
    }

    #[test]
    fn the_snapshot_holds_settled_rows_then_the_ones_in_flight() {
        let mut book = RowBook::default();
        book.start(NestedRow::starting(
            "p/0".to_string(),
            "bash".to_string(),
            json!({}),
        ));
        book.start(NestedRow::starting(
            "p/1".to_string(),
            "bash".to_string(),
            json!({}),
        ));
        let mut done = NestedRow::starting("p/1".to_string(), "bash".to_string(), json!({}));
        done.settle(&ToolResult::ok_text("fast".to_string(), None), false);
        book.finish(done);
        let snapshot = book.snapshot();
        assert_eq!(snapshot.len(), 2, "{snapshot:?}");
        assert_eq!(snapshot[0]["toolCallId"], "p/1");
        assert_eq!(snapshot[0]["status"], "ok");
        assert_eq!(snapshot[1]["toolCallId"], "p/0");
        assert_eq!(snapshot[1]["status"], "running");
    }

    #[test]
    fn the_interactive_mcp_auth_action_is_refused_while_every_other_action_is_not() {
        assert!(interactive_args("mcp", &json!({ "action": "auth", "server": "a" })).is_some());
        for args in [
            json!({ "action": "status" }),
            json!({}),
            json!({ "server": "a" }),
            json!({ "search": "echo" }),
            json!({ "tool": "a_echo", "args": {} }),
            json!({ "action": 7 }),
            json!("not an object"),
        ] {
            assert_eq!(interactive_args("mcp", &args), None);
        }
        assert_eq!(
            interactive_args("bash", &json!({ "action": "auth", "command": "true" })),
            None
        );
        assert_eq!(interactive_args("mcp", &json!({ "connect": "a" })), None);
    }

    #[test]
    fn the_search_matcher_is_case_insensitive_over_name_and_description() {
        assert!(matches_query("bash", "bash", ""));
        assert!(matches_query("BASH", "bash", ""));
        assert!(matches_query("bash", "BASH", ""));
        assert!(matches_query("SHELL", "bash", "Run a Shell Command"));
        assert!(!matches_query("shell", "bash", "no mention here"));
        assert!(matches_query("", "anything", "whatever"));
    }

    #[test]
    fn the_wall_clock_distinguishes_an_armed_deadline_from_no_deadline() {
        let clock = WallClock::new();
        assert!(!clock_expired(&clock.base, NO_DEADLINE));
        let at = arm_deadline(&clock.base, &clock.deadline_ns, Duration::ZERO);
        assert_ne!(at, NO_DEADLINE);
        assert!(clock_expired(&clock.base, at));
    }

    #[test]
    fn the_js_answer_is_the_uniform_triple_built_from_the_row() {
        let mut row = NestedRow::starting("p/0".to_string(), "bash".to_string(), json!({}));
        row.settle(
            &ToolResult::fail("no such file".to_string(), Some(json!({"code": 2}))),
            false,
        );
        assert_eq!(
            uniform_json(&row),
            json!({ "text": "no such file", "isError": true, "details": {"code": 2} })
        );
        let mut keys: Vec<String> = uniform_json(&row)
            .as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        assert_eq!(keys, vec!["details", "isError", "text"]);
    }

    #[test]
    fn the_engine_limits_use_c1s_memory_constant() {
        assert_eq!(CODEMODE_MEMORY_LIMIT, 256 * 1024 * 1024);
        assert_eq!(STACK_BYTES, 256 * 1024);
    }

    #[test]
    fn a_result_with_no_text_blocks_joins_to_the_empty_string() {
        let result = ToolResult {
            content: vec![ContentBlock::Image {
                image: ImageRef {
                    data: "AAA".to_string(),
                    mime_type: "image/png".to_string(),
                },
            }],
            details: None,
            is_error: false,
        };
        assert_eq!(joined_text(&result), "");
    }

    /// One engine for the `PRELUDE` pins below, with a test-sized memory cap and a
    /// generous wall clock: `CodemodeEngine::new` is the crate's own constructor, so
    /// these tests run the REAL realm rather than a stand-in for it.
    async fn engine_for_prelude_tests() -> CodemodeEngine {
        let limits = EngineLimits {
            memory_bytes: 32 * 1024 * 1024,
            stack_bytes: STACK_BYTES,
            wall_clock: Duration::from_secs(10),
        };
        CodemodeEngine::new(CancellationToken::new(), limits)
            .await
            .expect("the engine constructs")
    }

    /// Evaluate `script` in a context that already holds the `PRELUDE`'s globals, and
    /// hand back what the script produced:
    ///
    /// - the value as a string when it IS a string;
    /// - `NOT-A-STRING(<js type>)` when it is not, so a guard that leaked `undefined`
    ///   or `null` is a distinct answer rather than a silent `""`;
    /// - `THREW: <message>` when the script raises.
    ///
    /// The realm is driven through `engine.context().async_with(...)`, NOT through
    /// `engine.with_context(...)`: the latter forwards to `rquickjs::AsyncContext::with`,
    /// whose closure is an `FnOnce` and whose own docs say it "can't return a future".
    /// The `async` block plus the `Box::pin` are copied from `run_script`, which drives
    /// the script the same way.
    ///
    /// The `PRELUDE` is evaluated in its OWN `eval`, after an empty `ALL_TOOLS` catalog
    /// is installed, because the `PRELUDE` dereferences `ALL_TOOLS` in its
    /// `for (var __i = 0; …)` loop. An empty catalog is all this pin needs: it exercises
    /// a `PRELUDE` GLOBAL, and standing up a [`CodemodeHost`] to reach a tool binding
    /// would test the bridge instead of the guard.
    ///
    /// Deliberately NOT `exec_codemode`, for the same reason.
    async fn eval_prelude_script(engine: &CodemodeEngine, script: &str) -> String {
        let owned = script.to_string();
        let outcome = engine.context().async_with(async move |ctx| {
            // `ALL_TOOLS` FIRST, then the `PRELUDE` in its OWN `eval`, then the
            // expression under test in a THIRD — so a failure in any of the three names
            // its own cause instead of surfacing as one bare QuickJS exception.
            let catalog: rquickjs::Value<'_> = match ctx.json_parse("[]") {
                Ok(value) => value,
                Err(error) => return format!("THREW: catalog {error}"),
            };
            if let Err(error) = ctx.globals().set("ALL_TOOLS", catalog) {
                return format!("THREW: ALL_TOOLS {error}");
            }
            // The `PRELUDE` is evaluated in a SEPARATE `eval` from the expression under
            // test, and a failure there is reported as such rather than surfacing as a
            // bare QuickJS exception.
            if let Err(error) = ctx.eval::<(), _>(PRELUDE) {
                let message =
                    rquickjs::String::from_str(ctx.clone(), &format!("PRELUDE-FAILED: {error}"))
                        .expect("a message string builds");
                ctx.throw(message.into_value());
                return format!("THREW: {error}");
            }
            // PLAIN `eval`, NOT `eval_promise`: every expression here is a synchronous
            // call, and `eval_promise` wraps its source in `(async () => { … })()`, so
            // the `() => {}` case would be a syntax error inside an arrow body rather
            // than the value under test. The PRODUCTION path does go through
            // `eval_promise` (`run_script`), but it reads the completion value of a
            // whole SCRIPT, and `__codemodeStringify` is a synchronous function whose
            // answer is the same either way.
            let evaluated = ctx.eval::<rquickjs::Value<'_>, _>(owned.as_str());
            match evaluated {
                // `Value`, NOT `String`: a JS `Error` OBJECT is not a string, and
                // converting it would hide a throw inside a conversion error. The JS
                // type is read off the value so a leaked `undefined` is a distinct
                // answer rather than a silent empty string.
                Ok(value) => match rquickjs::String::from_value(value) {
                    Ok(text) => text
                        .to_string()
                        .unwrap_or_else(|_| format!("NOT-A-STRING({})", kind_of(&ctx, &owned))),
                    Err(_) => format!("NOT-A-STRING({})", kind_of(&ctx, &owned)),
                },
                Err(error) => format!("THREW: {error}"),
            }
        });
        Box::pin(outcome).await
    }

    /// The JS type of the value `script` produced, for the `NOT-A-STRING(…)` answer.
    /// Best effort and never load-bearing: a failure to read the type still leaves the
    /// `NOT-A-STRING` verdict, which is what the assertion is about.
    fn kind_of(ctx: &rquickjs::Ctx<'_>, script: &str) -> String {
        let probe = format!("typeof ({script})");
        match ctx.eval::<rquickjs::String<'_>, _>(probe.as_str()) {
            Ok(kind) => kind.to_string().unwrap_or_else(|_| "unknown".to_string()),
            Err(_) => "unknown".to_string(),
        }
    }

    /// The `PRELUDE`'s `__codemodeStringify` is TOTAL, and its `=== undefined` guard
    /// already was — measured in the real realm rather than argued in a comment.
    ///
    /// WHY THIS IS A TEST AND NOT A COMMENT. `run_script` funnels every script's
    /// completion value through this one global (`stringify.call::<_, String>`), so
    /// whatever it returns is the text the model reads. An earlier round of this
    /// feature replaced its
    ///
    /// ```js
    /// var encoded = JSON.stringify(value);
    /// return encoded === undefined ? String(value) : encoded;
    /// ```
    ///
    /// with `JSON.stringify(value) ?? String(value)` and justified the rewrite by
    /// claiming the old guard let a `Map`, a `Set`, a boxed `Number` and a throwing
    /// `toJSON` through as the literal string `"undefined"`. **Every one of those four
    /// claims was false**, as measured below: the two forms are extensionally identical
    /// on every reachable input, because `JSON.stringify` never returns `null` (so `??`
    /// fires on `undefined` alone — the exact value `=== undefined` caught) and because
    /// a `Map` and a `Set` stringify to `"{}"`, a boxed `Number` to `"1"`, and a
    /// throwing `toJSON` is caught by the `catch` and answered with `String(value)`.
    /// The rewrite was reverted; this is the artifact that keeps the reverted form
    /// honest, so a future "simplification" of either form has to break a measured
    /// expectation instead of a comment.
    ///
    /// THE CASES THAT PROVE IT are `map`, `set`, `boxed number` and the throwing
    /// `toJSON` — the four the false comment named. `function` and `symbol` are the two
    /// that genuinely reach the `String(value)` half, and they are why the guard is
    /// there. `bigint` and the cycle are the two inputs that take the `catch` half.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_prelude_stringify_is_total_and_never_yields_the_literal_undefined() {
        let engine = engine_for_prelude_tests().await;
        let probe = eval_prelude_script(&engine, "String(globalThis.__codemodeStringify)").await;
        assert!(
            probe.starts_with("function"),
            "the PRELUDE installed the global at all, got: {probe}"
        );
        let prelude_ok =
            eval_prelude_script(&engine, "typeof globalThis.__codemodeStringify").await;
        assert_eq!(
            prelude_ok, "function",
            "the PRELUDE evaluated, got: {prelude_ok}"
        );
        let direct = eval_prelude_script(&engine, "__codemodeStringify(1)").await;
        assert_eq!(direct, "1", "a direct call works, got: {direct}");

        let cases: &[(&str, &str, &str, &str)] = &[
            (
                "function",
                "() => {}",
                "() => {}",
                "`JSON.stringify` answers the `undefined` VALUE, so the `String(value)` \
                 half of the guard is what turns it into `() => {}`",
            ),
            (
                "symbol",
                "Symbol('s')",
                "Symbol(s)",
                "a symbol has no JSON spelling either and lands the same way",
            ),
            (
                "map",
                "new Map([['k', 1]])",
                "{}",
                "the reverted commit's comment claimed a `Map` reached `String()` and \
                 became the literal \"undefined\". It stringifies to a VALID JSON \
                 object, so the `=== undefined` guard never fired on it.",
            ),
            (
                "set",
                "new Set([1, 2])",
                "{}",
                "same as `map`: a `Set` stringifies to an empty object, never `undefined`",
            ),
            (
                "boxed number",
                "Object(1)",
                "1",
                "a boxed primitive unwraps to its primitive under `JSON.stringify`",
            ),
            (
                "boxed string",
                "Object('s')",
                "\"s\"",
                "a boxed primitive unwraps to its PRIMITIVE, so this one quotes as a \
                 JSON string rather than as an object — the exact spelling is pinned so \
                 the case cannot silently stop being a string",
            ),
            (
                "string",
                "'plain'",
                "plain",
                "the first line returns it verbatim — the guard is never reached",
            ),
            (
                "undefined",
                "undefined",
                "",
                "the second line, not the guard",
            ),
            ("null", "null", "", "the second line, not the guard"),
            (
                "array",
                "[1, 'a', true, null]",
                r#"[1,"a",true,null]"#,
                "an ordinary value still round-trips",
            ),
            (
                "true",
                "true",
                "true",
                "a boolean is not `undefined` and is caught by neither half",
            ),
            (
                "zero",
                "0",
                "0",
                "`0` is falsy but NOT nullish, so the guard's `=== undefined` is what \
                 keeps it out of `String(value)`",
            ),
        ];
        for (label, expression, expected, why) in cases {
            let answer = eval_prelude_script(
                &engine,
                &format!("globalThis.__codemodeStringify({expression})"),
            )
            .await;
            assert_eq!(
                answer, *expected,
                "`__codemodeStringify` of a {label} (`{expression}`). {why}"
            );
        }

        // THE THREE EXCEPTIONAL EXITS. Each is asserted for the reason it is the
        // reason, and together they are what makes the guard total: no reachable input
        // can produce the literal string `"undefined"` out of a value that was not
        // that string.
        //
        // A throwing `toJSON` lands in the `catch` half and answers `String(value)`,
        // i.e. `[object Object]`. It does NOT return `undefined`, it does NOT become
        // the literal `"undefined"`, and it does NOT escape — the `catch` is around the
        // `JSON.stringify` call, so the throw is caught there. That is the case the
        // reverted commit's comment described backwards.
        let throwing = eval_prelude_script(
            &engine,
            "globalThis.__codemodeStringify({ toJSON() { throw new Error('nope'); } })",
        )
        .await;
        assert_eq!(
            throwing, "[object Object]",
            "a throwing `toJSON` lands in the `catch` half and answers `String(value)`, \
             not the literal \"undefined\" the reverted comment claimed"
        );

        // A BigInt has NO JSON spelling and `JSON.stringify` THROWS on it, so it takes
        // the same `catch` half. It is the one input in this list that neither form of
        // the guard was ever described as handling.
        let bigint = eval_prelude_script(&engine, "globalThis.__codemodeStringify(1n)").await;
        assert_eq!(
            bigint, "1",
            "a BigInt throws inside `JSON.stringify` and the `catch` half answers \
             `String(value)`, so the digits survive"
        );

        // A cycle throws INSIDE `JSON.stringify`, so it is the `catch` half that
        // answers — with `String(value)`. Again not the literal `"undefined"`.
        let cyclic = eval_prelude_script(
            &engine,
            "var cycle = {}; cycle.self = cycle; globalThis.__codemodeStringify(cycle)",
        )
        .await;
        assert_eq!(
            cyclic, "[object Object]",
            "a cycle lands in the `catch` half and answers `String(value)`, so the \
             script sees `[object Object]` and not a string a real \"undefined\" return \
             would be indistinguishable from"
        );
    }
}
