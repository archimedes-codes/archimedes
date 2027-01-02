---
status: implemented-local-gates-recorded-ci-not-verified
last-verified: 2027-01-02
verified-by: implementation review at branch HEAD fadbd582; final local gate results reported in the implementation closeout (not rerun for this docs-only edit); PR #394 metadata inspected 2027-01-02
task: tsk_d74f2c5a-1408-4c42-8b21-c3f286dca864
---

# MCP HTTP tests: deterministic transport research

> **Implementation status (HEAD `fadbd582`):** the transport seam and test partition recommended below are implemented. The original findings and historical CI observations are retained as research evidence; Sections 1–5 describe the pre-implementation baseline unless explicitly marked otherwise. See [Implementation results and closeout](#implementation-results-and-closeout) for final local gates and remaining platform/CI limits. This branch is **not claimed merged and CI is not claimed green**.

## Executive Summary

**Settled question:** What transport boundary and test partition can remove socket-dependent failures while preserving real HTTP interoperability coverage?

**Implemented recommendation:** introduce one narrow, owned HTTP request/response transport abstraction at the `HttpClient` boundary, defaulting to the existing `reqwest` implementation. Use scripted in-memory responses for protocol behavior, scripted byte streams for SSE parsing, Tokio paused time only for logic that does not involve real socket I/O, and retain a deliberately small real-loopback integration suite for actual HTTP framing, pooling, request bytes, idle-read timeouts, and cancellation. Do **not** replace every HTTP test with `wiremock`: `wiremock` is already available and useful for whole-response HTTP tests, but it is not an in-memory transport and does not provide controlled chunk-by-chunk response bodies.

The investigation also found a concrete fixture/protocol mismatch: the MCP Streamable HTTP specification requires an accepted JSON-RPC notification to receive **202 Accepted with no body**, while the original handwritten test handlers answered `notifications/initialized` with `200 OK` and a JSON body. `HttpClient::send_notification()` then dropped that response without consuming its body. This created a plausible connection-reuse/serial-server interaction, but the CI logs did not prove it was the root cause of the reported failures. The implementation now uses an empty `202 Accepted` response in scripted handshakes and a per-connection task in the general real-loopback fixture; these changes address the modeled hazards but do not establish the historical CI root cause or prove that every specialized fixture changed its notification response.

The existing dependencies were sufficient for the implemented partition. The main production change was not a new mocking library; it was a deliberate transport seam covering both request and notification paths without hiding real transport behavior behind a high-level MCP trait.

## Findings

### 1. Baseline HTTP client and test coverage (before this branch)

> **Baseline:** the following describes `a4f4a8cb`, before the five implementation commits. At HEAD `fadbd582`, `HttpClient` instead owns `Arc<dyn HttpTransport>`; see the closeout section and `http_transport.rs`.

`HttpClient` owned a concrete `reqwest::Client` (`crates/archimedes-codes-harness-mcp/src/http.rs:85-112` at the baseline). There was no HTTP transport trait or in-memory request executor in this module. The client was built with a fixed five-second connect timeout and the caller-supplied idle read timeout (`crates/archimedes-codes-harness-mcp/src/http_support.rs:5-12`).

The main request path constructed JSON-RPC bodies, allocated IDs, added content/session/auth/static headers, sent through `reqwest`, stored a returned `Mcp-Session-Id`, mapped HTTP/JSON-RPC errors, and chose JSON versus SSE response handling (baseline `http.rs:312-395`). OAuth refresh replayed once with a rotated token after a `needs-auth` result (baseline `http.rs:243-270`). Notifications had a separate request-construction path and discarded the response (baseline `http.rs:497-524`). SSE handling read the **whole body** with `resp.bytes()` before parsing events (baseline `http.rs:418-456`); it was not an incremental event parser.

The crate had **11** tests in `http::tests`, confirmed at the baseline by `cargo test -p archimedes-codes-harness-mcp --lib http::tests -- --list`:

| Test | Baseline coverage | Recommended partition |
|---|---|---|
| `http_json_response_round_trip` (`http.rs:755`) | Real loopback JSON handshake/list/call | Keep one real integration round trip; move protocol variants to scripted transport |
| `http_sse_response_round_trip` (`http.rs:787`) | Real loopback SSE response | Keep one real SSE integration case; use owned byte streams for parser cases |
| `http_session_id_is_resent` (`http.rs:812`) | Real request recording | In-memory request/response mock; assert every outgoing request |
| `http_401_on_an_oauth_server_is_needs_auth` (`http.rs:849`) | Real 401 mapping | In-memory status/error mapping |
| `http_a_slow_sse_stream_completes` (`http.rs:924`) | Real dribbled body and 1-second idle bound | Retain as a real transport timing integration test; use controlled streams for parser fragmentation |
| `http_cancel_mid_request_returns_err_cancelled` (`http.rs:1083`) | Real pending request and SSE body | Retain real socket cancellation coverage; use controlled pending futures for cancellation logic |
| `http_response_to_result_shape_branches` (`http.rs:1272`) | Direct pure `response_to_result` assertions plus real JSON/SSE variants | Move pure shape cases to a plain unit test; retain only a small wire sanity case |
| `http_oauth_token_carries_the_bearer_prefix_on_the_wire` (`http.rs:1449`) | Real request headers for OAuth token path | In-memory captured request headers, including notification path |
| `http_a_mid_session_401_refreshes_and_replays_the_request` (`http.rs:1544`) | Real MCP 401 plus stub refresher | In-memory scripted 401 then success; verify one replay and rotated token |
| `http_bearer_prefix_on_the_wire_for_a_static_header_spec` (`http.rs:1685`) | Real static/OAuth auth headers and negative control | In-memory captured headers; retain one real wire test only if header serialization is considered interoperability-critical |
| `http_exact_request_bytes_on_the_wire` (`http.rs:1813`) | Real request line, crate-set headers, bodies, IDs | Keep this as real HTTP integration coverage; an in-memory seam can additionally pin crate-owned fields but cannot prove reqwest/hyper wire bytes |

This classification is based on the baseline test bodies in `crates/archimedes-codes-harness-mcp/src/http.rs:755-1959`. The pure `response_to_result` portion at `http.rs:1275-1356` was already socket-free; the remainder of that test opened loopback listeners. Thus, the baseline suite was not accurately described as “all protocol-only tests use sockets”; rather, most tests combined protocol assertions with a real loopback transport, and only the pure helper assertions were wholly socket-free.

The existing `wiremock` integration tests demonstrate a useful whole-response HTTP pattern: `crates/archimedes-codes-harness-mcp/tests/client_identity.rs:17-18,59-105` uses `MockServer`, `ResponseTemplate`, request matching, and `received_requests()`. Those are still real loopback HTTP servers, not in-memory transports.

### 2. Smallest useful transport abstraction (recommendation; implemented at HEAD)

**Implemented seam:** an async one-method transport trait with owned inputs and outputs:

- request: URL, method (currently POST), headers, and JSON body;
- response: status, headers, and an owned body (at minimum bytes; optionally a stream for controlled body behavior).

The default adapter wraps the `reqwest::Client` and preserves production behavior. Test adapters record requests and return scripted responses. This is the smallest boundary that can test request construction, auth/header selection, session-ID propagation, status mapping, JSON-RPC handling, SSE text parsing, and 401 refresh/replay without sockets.

**Why not a high-level MCP trait?** A trait exposing only `initialize`, `list_tools`, `call_tool`, and `notify` would bypass the HTTP construction and response logic these tests are meant to pin. A trait at the raw request/response boundary preserves that coverage.

**Coverage cautions (baseline analysis and remaining scope):**

- A seam only around `send_request_inner` would miss `send_notification`, which independently built and sent a request (baseline `http.rs:497-524`). At HEAD, both paths use the same `HttpTransport` boundary.
- OAuth discovery and refresh grants use separate `reqwest` code paths (`crates/archimedes-codes-harness-mcp/src/oauth.rs`, `oauth_flow.rs`, and `oauth_negotiate.rs`). A seam in `HttpClient` does not automatically make those paths mockable; they need their own seams or real-loopback integration tests.
- Replay allocates a new JSON-RPC ID (baseline `http.rs:319-322`), so a scripted response must match the replay’s new ID rather than assume the original request body is byte-identical.
- Baseline `send_notification()` did not race cancellation or inspect response status/body (`http.rs:521-524`). The transport refactor preserved that best-effort behavior without silently changing it.
- An owned byte body is enough for current whole-body SSE parsing. A stream body is needed only if tests must model pending bodies, fragmented arrival, or mid-stream cancellation without real sockets; the implementation uses test-only immediate and pending body variants for those cases.

There are useful local precedents for narrow injection seams: `TokenProvider` and `TokenRefresher` are optional boxed closures (`http.rs:25-69`), and `OpenRequester` is a one-method trait with an injectable `Arc<dyn …>` (`crates/archimedes-codes-harness-mcp/src/lib.rs:65-95`). The transport seam should follow the smallest of these patterns rather than introduce a broad abstraction framework.

### 3. Existing mocking and time-control capabilities (research context)

The MCP crate already has `wiremock = "0.6"` and Tokio `test-util` as dev-dependencies (`crates/archimedes-codes-harness-mcp/Cargo.toml:50-66`). The lockfile resolves `wiremock 0.6.5`, `reqwest 0.12.28`, `hyper 1.11.1`, Tokio `1.53.1`, `futures-util 0.3.34`, and `tokio-util 0.7.19` (`Cargo.lock:2055-2062,2573-2577,4887-4925,6425-6438,6462-6473,7717-7737`).

- **Whole HTTP responses:** `wiremock` can match methods/paths/bodies, record requests, set status/headers/body, and delay a complete response. Official API: https://docs.rs/wiremock/0.6.5/wiremock/struct.MockServer.html and https://docs.rs/wiremock/0.6.5/wiremock/struct.ResponseTemplate.html. It is not an in-memory transport and its response body is a complete byte buffer, not a controlled stream (source: https://docs.rs/wiremock/0.6.5/src/wiremock/response_template.rs.html).
- **Controlled time:** Tokio paused time is available through the existing `test-util` feature. Official docs: https://docs.rs/tokio/1.53.1/tokio/time/fn.pause.html and https://docs.rs/tokio/1.53.1/tokio/time/fn.advance.html. Paused time requires a current-thread runtime and does not make real network I/O deterministic. Existing local examples include `#[tokio::test(start_paused = true)]` in `crates/archimedes-codes-harness-core/src/harness/ask.rs:702-733`; the baseline MCP HTTP tests deliberately used multi-thread runtimes (`http.rs:755` and siblings), so they could not simply be converted to `start_paused`.
- **Fragmented bodies:** `futures-util` streams, `tokio-util`, and reqwest’s streaming support are already present. Parser-level tests can use synthetic byte streams without HTTP. Real idle-read and socket cancellation still require a real transport or a deliberately designed transport mock.
- **No new mocking crate is required.** Axum/Hyper/http-body-util are present transitively in the workspace, but direct use from the MCP crate would require direct manifest edges; raw Tokio TCP or an owned transport mock avoids that dependency expansion.

Official reqwest timeout/streaming references: https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html and https://docs.rs/reqwest/0.12.28/reqwest/struct.Response.html#method.bytes_stream. `read_timeout` is an idle-between-reads bound, not a total request deadline; this matched the baseline test’s intent but meant paused Tokio time could not replace a real socket test for that behavior.

### 4. Baseline fixture hazards and the unproven CI root cause

> **Baseline:** the handwritten server accepted one TCP connection and awaited `handle_connection()` inline before accepting another (baseline `crates/archimedes-codes-harness-mcp/src/http.rs:667-680`). `handle_connection()` looped for keep-alive requests on that connection until EOF/error (baseline `http.rs:595-665`). Therefore, while one connection remained open and idle, the server could not accept and service a second connection. This was a **verified structural hazard** in the baseline test fixture. At HEAD, `http/tests/support.rs` spawns a task per accepted connection, and the post-fix two-connection fixture test passes; the pre-fix failing observation was not recorded.

The baseline fixture also had a parser limitation: it recreated `data` on each loop iteration and did not preserve bytes beyond the current request’s headers/body (baseline `http.rs:603-635`). It was not a general HTTP/1.1 server and was unsafe for pipelining or overlapping requests. The special unanswered-request server had the same serial acceptance structure (baseline `http.rs:1004-1072`). At HEAD, the shared `handle_connection` preserves leftover bytes and the general loopback server handles connections concurrently.

The production ACP bridge uses the opposite acceptance structure, spawning a task per accepted connection (`src-tauri/src/agent/acp/mcp_bridge/mod.rs:99-109`). The serial behavior in the baseline harness test fixture must not be generalized to production bridge code.

A second relevant baseline interaction was the notification response. The baseline test `json_handler()` answered every request, including `notifications/initialized`, with `200 OK` plus a JSON body (baseline `http.rs:717-732`). The MCP Streamable HTTP specification says an accepted notification **MUST** receive `202 Accepted` with no body (official specification: https://modelcontextprotocol.io/specification/2025-06-18/basic/transports). Baseline `send_notification()` then dropped the response without consuming its body (`http.rs:521`). Hyper’s client code explicitly handles a dropped body by attempting to drain it or closing the read side (`hyper-1.11.1/src/proto/h1/dispatch.rs`, `body receiver dropped before eof, draining or closing`; `hyper-1.11.1/src/proto/h1/conn.rs`, `poll_drain_or_close_read`). Depending on whether the body is already buffered, the next request may reuse or open a new connection. Combined with serial acceptance, this created a plausible race window. The implementation’s scripted handshakes now use an empty `202 Accepted` response; the shared real-loopback `json_handler()` remains a separate fixture and should not be assumed to have the same response semantics.

**Assessment:** the baseline fixture’s non-compliant notification response and serial server were worth correcting/investigating, but the CI evidence does not establish that this is the root cause. The baseline tests generally issued requests sequentially on one `HttpClient`; they did not deliberately hold one raw connection open while opening a second. The HEAD test `http_two_raw_connections_b_is_serviced_while_a_stays_open` now exercises two raw `TcpStream` clients with A kept open and B serviced, plus a control after A closes. It passes post-fix, but the requested pre-fix two-connection failing observation was **not recorded**, so it is not a before/after reproduction of the historical CI failure.

### 5. Historical CI evidence and platform limits

The supplied CI runs were inspected through the GitHub Actions API and job logs:

| Run / attempt | Platform and runner | Observed result |
|---|---|---|
| `53190875297` attempt 1, Windows job `164715704341` | `depot-windows-latest` | `http_a_slow_sse_stream_completes` failed with `error sending request for url (http://127.0.0.1:51013/mcp)`; other HTTP tests passed (https://github.com/archimedes-codes/archimedes/actions/runs/53190875297) |
| `53190875297` attempt 2, Windows job `164728846213` | `depot-windows-latest` | `http_a_slow_sse_stream_completes` and `http_exact_request_bytes_on_the_wire` failed; 131 passed, 2 failed (same run URL) |
| `53199342184`, Windows job `164742617729` | `depot-windows-2025-4` | All three named tests passed; the MCP suite passed (https://github.com/archimedes-codes/archimedes/actions/runs/53199342184) |
| `53202099036` attempt 1, Ubuntu job `164751371959` | `ubuntu-latest` | `http_bearer_prefix_on_the_wire_for_a_static_header_spec` failed with `error sending request for url (http://127.0.0.1:36575/mcp)`; 139 passed, 1 failed (https://github.com/archimedes-codes/archimedes/actions/runs/53202099036) |
| `53202099036` attempt 2, Ubuntu job `164758561674` | `ubuntu-latest` | All 140 MCP tests passed (same run URL) |

PR #390’s diff did not include `crates/archimedes-codes-harness-mcp/src/http.rs`; the failing Windows runs used head `3a9199ad`, while the later green run used a different head. PR #393 was a version-only release change. These facts rule out a simple explanation that the displayed diffs edited those tests, but they do not identify the failing operation’s underlying error.

The logs contain only the high-level reqwest error string, not the underlying source error, connection state, or server-side trace. The repository’s `docs/agents/repo-gotchas.md:1020-1059` records an earlier Windows loopback failure family with disk/memory pressure measured on the runner, but that is historical evidence about a different run and cannot be used to claim the three current failures had the same cause. The current Windows runner label difference (`depot-windows-latest` versus `depot-windows-2025-4`) is an observation, not proof of capacity causation.

A local Linux baseline was run from the worktree at `a4f4a8cb`:

```text
cargo test -p archimedes-codes-harness-mcp --lib 'http::tests' -- --test-threads=1
test result: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 129 filtered out; finished in 6.44s
```

This is one serial Linux run, not a stability measurement under CI concurrency/load and not evidence about Windows or macOS. Per `AGENTS.md:281-289`, local Windows proof is limited to type-checking with `x86_64-pc-windows-gnu`; Windows behavior requires CI. There is no local macOS behavioral proof. No Windows/macOS test run or cross-platform claim is made here.

## Evidence

### Primary local sources

- `crates/archimedes-codes-harness-mcp/src/http.rs` — baseline client construction, request/notification paths, SSE handling, test server, and the original 11 HTTP tests (baseline key ranges: `85-195`, `243-456`, `497-570`, `578-752`, `755-1959`); at HEAD, protocol code delegates through `http_transport.rs` and tests are split under `src/http/tests/`.
- `crates/archimedes-codes-harness-mcp/src/http_transport.rs` — HEAD owned `HttpTransport`, `ReqwestTransport`, owned request/response shapes, and immediate/pending test bodies.
- `crates/archimedes-codes-harness-mcp/src/http/tests/` — HEAD partition into scripted protocol tests and real-loopback round-trip, transport, retry/bytes, session/auth, and timeout/cancel coverage.
- `crates/archimedes-codes-harness-mcp/src/http_support.rs:5-29` — reqwest client and authorization helper.
- `crates/archimedes-codes-harness-mcp/Cargo.toml:35-66` — existing reqwest, futures, wiremock, and Tokio test dependencies.
- `crates/archimedes-codes-harness-mcp/tests/client_identity.rs:17-105` — existing wiremock usage.
- `crates/archimedes-codes-harness-mcp/src/lib.rs:65-95` — narrow `OpenRequester` trait precedent.
- `src-tauri/src/agent/acp/mcp_bridge/mod.rs:99-109` — production per-connection task spawning.
- `docs/agents/repo-gotchas.md:1020-1059` — historical runner/resource-exhaustion evidence; not a current root-cause proof.
- `AGENTS.md:281-289` — local Windows/macOS verification limits.

### Official external sources

1. MCP Streamable HTTP specification, 2025-06-18 — notification responses and transport behavior: https://modelcontextprotocol.io/specification/2025-06-18/basic/transports
2. Tokio paused time: https://docs.rs/tokio/1.53.1/tokio/time/fn.pause.html and https://docs.rs/tokio/1.53.1/tokio/time/fn.advance.html
3. Reqwest 0.12.28 client timeout and response streaming APIs: https://docs.rs/reqwest/0.12.28/reqwest/struct.ClientBuilder.html and https://docs.rs/reqwest/0.12.28/reqwest/struct.Response.html#method.bytes_stream
4. Wiremock 0.6.5 server/response APIs: https://docs.rs/wiremock/0.6.5/wiremock/struct.MockServer.html and https://docs.rs/wiremock/0.6.5/wiremock/struct.ResponseTemplate.html
5. Hyper 1.11.1 dropped-body drain/close implementation: `hyper-1.11.1/src/proto/h1/dispatch.rs` and `hyper-1.11.1/src/proto/h1/conn.rs` in the local Cargo registry; upstream source: https://github.com/hyperium/hyper

### Credibility and evidence quality

Local source and lockfile inspection are primary evidence for the current tree. CI API metadata and job logs are primary evidence for what CI reported, but not for the underlying network failure mechanism. Official MCP and crate documentation is primary evidence for protocol/API semantics. No secondary blog is needed for the recommendation.

## Unresolved contradictions in the historical research

**The card’s suspected keep-alive race versus the CI record.** The baseline serial test server could structurally starve a second connection, but the baseline tests mostly used sequential requests on one client, and the CI logs did not show two connections or a backlog. The card’s hypothesis therefore remained **unconfirmed**, not established. At HEAD, the fixture spawns a task per connection and includes `http_two_raw_connections_b_is_serviced_while_a_stays_open`; the post-fix concurrent fixture test passes. The pre-fix two-connection failing observation was **not recorded**, so this is not a before/after proof of the historical CI failure.

**The earlier resource-exhaustion note versus the historical failures.** `docs/agents/repo-gotchas.md:1020-1059` records disk/memory pressure for an earlier Windows family, while the historical logs contain no runner metrics or underlying reqwest source error. The evidence does not justify repeating that diagnosis as fact for those runs. The historical CI root cause remains **unproven**.

**Notification semantics versus the baseline fixture.** The production client treated notifications as best-effort and dropped responses; the specification requires `202` with no body for accepted notifications, while the baseline test fixture returned `200` with JSON. This was a verified mismatch. The implementation now models an empty `202 Accepted` notification response in scripted handshakes, but its relationship to the historical CI failures remains unmeasured.

## Implementation results and closeout

The implementation on branch `feature/mcp-deterministic-tests`, HEAD `fadbd582`, comprises five commits:

- `df81a6b` — extract HTTP tests by subject;
- `770bff5` — add the owned HTTP transport seam;
- `51ffcdf6` — use in-memory transport for protocol tests;
- `980f4a0b` — separate deterministic and real HTTP coverage;
- `fadbd582` — preserve HTTP response semantics (final review regression fix).

**Transport seam and test partition.** `HttpClient` now owns `Arc<dyn HttpTransport>` and uses the one-method, owned-request/owned-response `HttpTransport::post` boundary in `http_transport.rs`. `ReqwestTransport` is the default adapter and preserves the existing reqwest client, timeout, header, body-read, status-text, and error-text behavior. Scripted in-memory transports cover protocol behavior, request recording, authentication/session headers, status mapping, JSON-RPC shapes, and controlled pending/immediate bodies. Real loopback tests retain coverage for exact wire bytes, JSON/SSE round trips, slow and stalled bodies, idle-read timeout, real cancellation, and concurrent connections. Scripted handshakes use an empty `202 Accepted` notification response; the loopback fixture spawns a task per accepted connection and preserves leftover request bytes. OAuth discovery/refresh paths outside `HttpClient` were not made in-memory by this seam.

**Final test results at HEAD.** There are **31 HTTP tests at final HEAD** (30 before the last review regression, plus `reqwest_header_lookup_preserves_invalid_and_duplicate_value_semantics`). The final local gates reported for the implementation are:

- MCP crate: **161 passed**;
- `client_identity`: **8 passed**;
- final `make check`: **exit 0**, including frontend **367 files / 7495 tests**;
- Windows GNU **all-targets type-check** and **file-size harnesses**: passed;
- repeated Linux HTTP runs: stable.

These are the reported final local gate results; they were not rerun for this docs-only edit. Windows GNU type-checking is not Windows behavioral verification, and no local macOS behavioral proof is claimed.

**Review and CI closeout.** At PR creation, Windows/macOS behavioral CI was still pending: Ubuntu, Windows, macOS, and Shell scripts were pending, and Proof was skipped. An independent reviewer was unavailable because of AI credits; a scoped fixer addressed the pending-body wakeup issue and the reqwest header-semantics issue. The historical CI root cause remains unproven. The pre-fix two-connection failing observation was not recorded; the post-fix concurrent fixture test passes. PR #394 was open and not merged at the documentation closeout; its CI checks must not be described as green without a subsequent successful CI result.

## Remaining gaps and next steps

- **Historical CI diagnostics:** obtaining reqwest error source chains/backtraces or server-side connection traces would be needed to distinguish connect failure, reset, timeout, and response-body failure. No root-cause claim is made from the existing logs.
- **Cross-platform behavioral verification:** Windows and macOS behavior still require CI; local Windows GNU type-checking and the local Linux runs do not establish behavioral coverage on those platforms.
- **PR verification:** await and inspect the PR #394 checks after the documentation commit; do not treat local gates as merged or green CI.
- **Scope beyond `HttpClient`:** OAuth discovery/refresh and manager-level HTTP tests retain separate reqwest paths and would need their own seams or real-loopback integration tests for in-memory coverage.
