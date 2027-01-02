use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use super::scripted::ScriptedTransport;
use super::{
    assert_poll_pending,
    support::{
        cancel, http_def, http_server, initialize_response, json_handler, notification_response,
        slow_handler, stalled_body_server, unanswered_call_server, wait_for_recorded, TestHandler,
    },
};
use crate::http::HttpClient;
use crate::types::AuthSpec;

// ─────────────────────────────────────────────────────────────────────────────
// DETERMINISTIC CANCELLATION LOGIC (in-memory; NO real-time sleeps)
// ─────────────────────────────────────────────────────────────────────────────
//
// These tests pin the two cancellation boundaries — the SEND arm and the
// SSE-READ arm of `send_request_inner` — with in-memory pending futures.
// No socket is dialed and no real-time sleep decides the outcome: the test
// controls exactly when the pending future resolves, so the cancel is
// deterministic. The REAL-socket cancellation coverage stays in
// `http_cancel_mid_request_returns_err_cancelled` below (retained).
//
// The handshake is TWO requests — `initialize` and
// `notifications/initialized` — so every scripted sequence accounts for
// the notification explicitly (an empty `202`).

/// The SEND arm: the request is in flight and NO response has arrived.
/// `ScriptedTransport::with_one_pending` records the request and returns a
/// response future that stays pending until the test releases it. The cancel
/// fires while that future is pending, so ONLY the send arm can win — the
/// read arm is structurally unreachable (no response means no body read).
#[tokio::test]
async fn http_deterministic_cancel_during_pending_send_returns_err_cancelled() {
    let (transport, _release) =
        ScriptedTransport::with_one_pending(vec![initialize_response(1), notification_response()]);
    let transport = Arc::new(transport);
    let client = HttpClient::connect_with_transport(
        &super::support::scripted_def(),
        &cancel(),
        transport.clone(),
    )
    .await
    .expect("the handshake completes through ready responses");

    let c = cancel();
    let args = json!({ "text": "never" });
    let mut call = Box::pin(client.call_tool("echo", &args, &c));
    // Drive the call to its controlled pending state. Cancelling an
    // unpolled future would be indistinguishable from a pre-send cancel.
    assert_poll_pending(&mut call);
    // The call is now racing a PENDING send against the cancel token. Cancel
    // BEFORE releasing the pending send: the send arm must win and return
    // the exact `"cancelled"` string. No sleep is needed — the pending send
    // never resolves on its own, so the cancel is the ONLY thing that can
    // end the call.
    c.cancel();
    let r = call.await;
    match r {
        Err(e) => assert_eq!(
            e, "cancelled",
            "a cancel during a pending send errors the exact string `cancelled` (the SEND arm)"
        ),
        Ok(v) => panic!("a cancelled tools/call must be an Err, got Ok({v:?})"),
    }
    // The request WAS recorded (the send was attempted).
    let requests = transport.requests();
    assert!(
        requests.len() >= 3,
        "initialize + notification + the pending tools/call were recorded, got {}",
        requests.len()
    );
    drop(client);
}

/// The SSE-READ arm: the response HEADERS (status + Content-Type:
/// text/event-stream) have arrived, and `read_sse_response` is awaiting the
/// WHOLE-BODY read — which stays pending until the test releases it. The
/// cancel fires while the body read is pending, so ONLY the read arm can win.
#[tokio::test]
async fn http_deterministic_cancel_during_pending_sse_body_returns_err_cancelled() {
    // A ScriptedTransport whose LAST response is an SSE response with a
    // PENDING body: the response arrives immediately (status 200,
    // Content-Type: text/event-stream), but the body bytes stay pending
    // until the test releases them. `with_pending_sse_body` adds this shape.
    let (transport, _release) = ScriptedTransport::with_pending_sse_body(vec![
        initialize_response(1),
        notification_response(),
    ]);
    let transport = Arc::new(transport);
    let client = HttpClient::connect_with_transport(
        &super::support::scripted_def(),
        &cancel(),
        transport.clone(),
    )
    .await
    .expect("the handshake completes through ready responses");

    let c = cancel();
    let args = json!({ "text": "hi" });
    let mut call = Box::pin(client.call_tool("echo", &args, &c));
    // The first poll runs through the ready response and parks the whole-body
    // read. Without this pin, an unpolled future could cancel in the send arm
    // and never exercise the SSE-read arm claimed by this test.
    assert_poll_pending(&mut call);
    // The response headers have arrived (SSE content type), and the body
    // read is pending. Cancel: the read arm must win with the exact
    // `"cancelled"` string.
    c.cancel();
    let r = call.await;
    match r {
        Err(e) => assert_eq!(
            e, "cancelled",
            "a cancel during a pending SSE body read errors the exact string `cancelled` (the READ arm)"
        ),
        Ok(v) => panic!("a cancelled tools/call must be an Err, got Ok({v:?})"),
    }
    drop(client);
}

/// The pending SSE body COMPLETES when released: the whole-body read inside
/// `read_sse_response` resolves with the released bytes, and the SSE parser
/// extracts the `message` event. This proves the controlled-body abstraction
/// preserves whole-body SSE buffering (no incremental parser is introduced).
#[tokio::test]
async fn http_pending_sse_body_completes_when_released() {
    let (transport, release) = ScriptedTransport::with_pending_sse_body(vec![
        initialize_response(1),
        notification_response(),
    ]);
    let transport = Arc::new(transport);
    let client = HttpClient::connect_with_transport(
        &super::support::scripted_def(),
        &cancel(),
        transport.clone(),
    )
    .await
    .expect("the handshake completes through ready responses");

    let c = cancel();
    let args = json!({ "text": "hi" });
    let mut call = Box::pin(client.call_tool("echo", &args, &c));
    // Poll to the pending body read BEFORE releasing it; releasing an
    // unpolled future would not prove the completion path was exercised.
    assert_poll_pending(&mut call);
    // The body read is pending. Release it with a complete SSE `message`
    // event (id 2: initialize=1, the notification does not allocate,
    // tools/call=2). The whole body is buffered, then parsed.
    release.send(
        b"event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\r\n\r\n"
            .to_vec(),
    );
    let r = call.await.expect("the SSE body completes when released");
    assert_eq!(r.text, "hi");
    drop(client);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_a_slow_sse_stream_completes() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    // A handler that DRIBBLES the `tools/call` response (a `message` event
    // in 50 ms chunks — a healthy slow stream, under the `read_timeout`)
    // but answers the handshake quickly.
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(slow_handler()));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());
    // A short `read_timeout` (1 s) — the dribble (50 ms/byte) is well
    // under it, so the stream completes. 1 s, not the original 200 ms:
    // CI runners under full-suite load produced a single scheduling gap
    // over 200 ms (macOS, run 38750373114 — "error decoding response
    // body" = the read idle bound firing on a healthy stream), and the
    // test's POINT is only that the dribble stays under the bound —
    // 20× headroom proves it as well as 4× did, and stops the coin
    // flip. The bound stays SMALL on purpose: it must stay far below
    // what a genuinely hung stream would take to trip some OTHER test.
    let client = HttpClient::connect(
        &http_def(&format!("http://{addr}/mcp"), AuthSpec::None),
        Duration::from_secs(1),
        &cancel(),
        None,
    )
    .await
    .expect("the handshake completes");
    let r = client
        .call_tool("echo", &json!({ "text": "slow" }), &cancel())
        .await
        .expect("the slow SSE stream completes (the idle bound does not cut it)");
    assert_eq!(r.text, "slow");
    server.abort();
}

/// The mid-flight cancel observable: the EXACT string `"cancelled"`,
/// produced by two `tokio::select!` arms — the SEND arm (`:164`, racing
/// `req.json(&body).send()`) and the SSE READ arm (`:235`, racing
/// `resp.bytes()` inside `read_sse_response`). Both arms return the
/// IDENTICAL `Err`, so NO assertion can tell them apart; each phase below
/// therefore makes its own arm the ONLY reachable one and states the
/// argument in place. (The stdio sibling pins the same string —
/// `stdio.rs:222` / the pin at `stdio.rs:484`.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_cancel_mid_request_returns_err_cancelled() {
    // ── phase (a) — the SEND arm (`:164`): the response NEVER starts ──
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the listener binds");
        let addr = listener.local_addr().expect("the listener has an address");
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let server = unanswered_call_server(listener, recorded.clone());
        // The `read_timeout` (the `timeout` arg — `build_client` :59) is
        // 10 s: LONG, so NOTHING but the cancel can end the call (the
        // fixture stalls 6 s, the `connect_timeout` is 5 s — a short read
        // bound here would let a timeout masquerade as the observable).
        let client = HttpClient::connect(
            &http_def(&format!("http://{addr}/mcp"), AuthSpec::None),
            Duration::from_secs(10),
            &cancel(),
            None,
        )
        .await
        .expect("the handshake completes (the fixture answers it fast)");
        let c = cancel();
        let gate_recorded = recorded.clone();
        let gate_token = c.clone();
        let gate = tokio::spawn(async move {
            // Arrival proof FIRST (a RECORDED request means the server
            // READ the `tools/call`), then 100 ms inside the stall, THEN
            // cancel. The bool is returned, not asserted in this task, so
            // a gate miss fails the TEST instead of hanging it.
            let arrived = wait_for_recorded(&gate_recorded, 3, Duration::from_secs(10)).await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            gate_token.cancel();
            arrived
        });
        let started = tokio::time::Instant::now();
        let r = client
            .call_tool("echo", &json!({ "text": "never" }), &c)
            .await;
        let elapsed = started.elapsed();
        let arrived = gate.await.expect("the cancel gate is not cancelled");
        let rec = recorded.lock().unwrap().clone();
        server.abort();
        // THE ARM ARGUMENT (as built): the `tools/call` was RECORDED (it
        // arrived) and this fixture writes NO response byte before its
        // 6 s stall, so `send()` (:162) had nothing to resolve on — and
        // `read_sse_response` (holding the :235 arm) is only ever entered
        // from a RESOLVED response whose `Content-Type` is
        // `text/event-stream` (:195), so the READ arm was structurally
        // unreachable. Only :164 could have returned. A gate miss would
        // mean the cancel fired before arrival, so this FAILS LOUDLY.
        assert!(
            arrived,
            "the `tools/call` was recorded BEFORE the cancel was armed (a \
             pre-arrival cancel is the READ arm, not the SEND arm); got {} \
             request(s):\n{}",
            rec.len(),
            rec.join("\n---\n")
        );
        // The observable is the CANCEL, not a timeout: 100 ms of gate +
        // the stall (6 s) and the read bound (10 s) are all far above the
        // elapsed time, and 50 ms is the floor the gate's own poll leaves.
        assert!(
            elapsed < Duration::from_secs(3),
            "the cancel won the race (a timeout would take >= 5 s), got {elapsed:?}"
        );
        match r {
            Err(e) => assert_eq!(
                e, "cancelled",
                "a mid-request cancel errors the exact string `cancelled` (the SEND arm, :164)"
            ),
            Ok(v) => panic!("a cancelled tools/call must be an Err, got Ok({v:?})"),
        }
    }

    // ── phase (b) — the SSE READ arm (`:235`): headers in, body mid-flight ──
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the listener binds");
        let addr = listener.local_addr().expect("the listener has an address");
        let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(slow_handler()));
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let server = http_server(listener, handler, recorded.clone());
        // THE `read_timeout` FOR THIS TEST: 20 s (the `timeout` arg IS the
        // reqwest `read_timeout` — `build_client` :59). It must be LONG —
        // LONGER THAN THE WHOLE DRIBBLE (14.95 s, see below) — because the
        // read side of `resp.bytes()` (:234) has to still be PENDING when
        // the cancel fires: a SHORT bound would end the read with a
        // timeout and the cancel arm would never be reached. (The dribble
        // writes a byte every 50 ms, so the IDLE bound never trips on a
        // healthy stream — that is `http_a_slow_sse_stream_completes`'s
        // territory; here the bound only has to stay out of the way.)
        let client = HttpClient::connect(
            &http_def(&format!("http://{addr}/mcp"), AuthSpec::None),
            Duration::from_secs(20),
            &cancel(),
            None,
        )
        .await
        .expect("the handshake completes");
        let c = cancel();
        let gate_recorded = recorded.clone();
        let gate_token = c.clone();
        let gate = tokio::spawn(async move {
            // GATE 1 — arrival: the `tools/call` request is RECORDED (the
            // 3rd request: initialize, the notification, then the call).
            // A cancel before this point would be the SEND arm (:164)
            // while claiming the READ arm — the false positive this gate
            // exists to rule out.
            let arrived = wait_for_recorded(&gate_recorded, 3, Duration::from_secs(10)).await;
            // GATE 2 — the headers are on the wire, and the client has
            // retired its `send()` future. `handle_connection` writes the
            // SSE headers (:414) in the SAME iteration that recorded the
            // request, before any 50 ms/byte chunk, so the headers are
            // provably written; the 1 s then absorbs that single write AND
            // lets the client observe the headers and enter
            // `read_sse_response` — `tokio::select!` picks RANDOMLY when
            // both arms are ready, so the margin must cover the
            // send()→read transition, not just the server's write.
            tokio::time::sleep(Duration::from_millis(1000)).await;
            gate_token.cancel();
            arrived
        });
        let started = tokio::time::Instant::now();
        // 200 bytes of text → a 299-byte SSE body (`event: message\r\n` +
        // `data: ` + the 95-byte JSON-RPC envelope + the 200-byte text +
        // `\r\n\r\n`) → a 14.95 s DRIBBLE (50 ms/byte, `handle_connection`
        // :417-424 — the harness sleeps BETWEEN bytes). The cancel lands
        // ~1 s in, so ~14 s of body is STILL dribbling: `resp.bytes()`
        // (which resolves only at the END of the body) was provably still
        // pending — the cancel sits ~15× inside the dribble.
        let text = "d".repeat(200);
        let r = client.call_tool("echo", &json!({ "text": text }), &c).await;
        let elapsed = started.elapsed();
        let arrived = gate.await.expect("the cancel gate is not cancelled");
        let rec = recorded.lock().unwrap().clone();
        server.abort();
        assert!(
            arrived,
            "the `tools/call` was recorded BEFORE the cancel was armed (a \
             pre-arrival cancel is the SEND arm :164, not the READ arm); got \
             {} request(s):\n{}",
            rec.len(),
            rec.join("\n---\n")
        );
        // THE ARM ARGUMENT (as built): arrival (gate 1) + the SSE headers
        // written and observed with a 1 s margin (gate 2) + ~14 s of body
        // still to dribble ⇒ the ONLY live arm at the cancel is the
        // `resp.bytes()` select at :233-236. The elapsed bounds pin that
        // the cancel was neither premature (>= 900 ms: it could not fire
        // before its own 1 s gate) nor late enough for the read to finish
        // (< 5 s: a COMPLETED read would have returned `Ok`).
        assert!(
            elapsed >= Duration::from_millis(900),
            "the cancel fired only after its 1 s post-arrival gate, got {elapsed:?}"
        );
        // The UPPER bound is deliberately generous, and its number is
        // DERIVED, not guessed: the arrival gate above is itself bounded at
        // 10 s, and the cancel fires 1 s after arrival, so the observable
        // cannot legitimately arrive later than ~11 s. 12 s is that bound
        // plus slack. A TIGHT ceiling (the 5 s this shipped as during
        // development) adds nothing the `match` below does not already
        // prove — a completed read returns `Ok`, which the `match` rejects —
        // and it would flake on a loaded machine, because `arrival` waits
        // for THREE recorded requests (handshake + notification + call) and
        // under full-suite load the arrival alone can exceed a tight
        // ceiling and redden a correct test. That is the wall-clock-flake
        // class AGENTS.md records for `Reasoning.test.tsx` and for this
        // module's own `http_a_slow_sse_stream_completes`.
        assert!(
            elapsed < Duration::from_secs(12),
            "the cancel won a ~15 s dribble (a completed read would be Ok), got {elapsed:?}"
        );
        match r {
            Err(e) => assert_eq!(
                e, "cancelled",
                "a cancel during the SSE body read errors the exact string `cancelled` (the READ arm, :235)"
            ),
            Ok(v) => panic!("a cancelled tools/call must be an Err, got Ok({v:?})"),
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// REAL-TRANSPORT TIMEOUT + TWO-CONNECTION COVERAGE
// ─────────────────────────────────────────────────────────────────────────────
//
// These tests use REAL loopback sockets — deterministic in-memory futures
// cannot prove real socket idle-timeout or connection-pooling behavior.

/// A STALLED body exceeds the short idle read timeout: the server writes
/// the SSE headers immediately, then never sends a body byte. The client's
/// whole-body read (inside `read_sse_response`) exceeds the idle bound and
/// errors with a timeout — NOT a cancel. This is the complement of
/// `http_a_slow_sse_stream_completes` (a healthy dribble stays UNDER the
/// bound); together they cover both healthy-slow and stalled transports.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_a_stalled_sse_body_exceeds_the_idle_read_timeout() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = stalled_body_server(listener, recorded.clone());
    // A SHORT read_timeout (500 ms). The stalled body never sends a byte,
    // so the idle bound fires well within this window. The connect_timeout
    // is 5 s (hardcoded), so the handshake completes normally.
    let client = HttpClient::connect(
        &http_def(&format!("http://{addr}/mcp"), AuthSpec::None),
        Duration::from_millis(500),
        &cancel(),
        None,
    )
    .await
    .expect("the handshake completes (the fixture answers it fast)");
    let r = client
        .call_tool("echo", &json!({ "text": "stalled" }), &cancel())
        .await;
    server.abort();
    match r {
        Err(e) => {
            // reqwest's idle `read_timeout` on a stalled body surfaces as
            // "error decoding response body" (the body read was cut short
            // by the idle bound). This is the SAME error family the
            // research doc records for a read-timeout firing on a healthy
            // stream under load — here it fires on a genuinely stalled
            // body, which is the point of this test.
            assert!(
                e.contains("error decoding response body")
                    || e.contains("timeout")
                    || e.contains("TimedOut")
                    || e.contains("timed out"),
                "a stalled body must error with the idle-read-timeout family \
                 ('error decoding response body' or a timeout string), not `cancelled` \
                 or a parse error; got: {e:?}"
            );
            assert_ne!(
                e, "cancelled",
                "the error is a TIMEOUT, not a cancellation — no cancel token fired"
            );
        }
        Ok(v) => panic!("a stalled body must be an Err (timeout), got Ok({v:?})"),
    }
}

#[tokio::test]
async fn http_raw_fixture_preserves_next_request_buffered_after_body() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(json_handler("")));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect the raw fixture client");

    let first_body = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let second_body = br#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
    let second_request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        second_body.len(),
        String::from_utf8_lossy(second_body)
    );

    // Split the first body across reads. The final body bytes and the
    // entire second request are written together, reproducing the read
    // shape that the old body/data split discarded.
    let split = first_body.len() - 3;
    let first_request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        first_body.len(),
        String::from_utf8_lossy(&first_body[..split])
    );
    stream
        .write_all(first_request.as_bytes())
        .await
        .expect("write the first request headers and partial body");
    let mut buffered = first_body[split..].to_vec();
    buffered.extend_from_slice(second_request.as_bytes());
    stream
        .write_all(&buffered)
        .await
        .expect("write the final body bytes and next request together");

    let mut buf = [0u8; 8192];
    let mut response = Vec::new();
    for expected_id in [1, 2] {
        while !response.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
                .await
                .expect("the raw fixture services the buffered request")
                .expect("read the raw fixture response");
            assert!(n > 0, "the raw fixture closed before a response");
            response.extend_from_slice(&buf[..n]);
        }
        let header_end = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("a complete response header");
        let headers = String::from_utf8_lossy(&response[..header_end + 4]);
        let content_length = headers
            .lines()
            .find_map(|line| {
                line.to_lowercase()
                    .strip_prefix("content-length:")
                    .map(|value| value.trim().parse::<usize>().unwrap())
            })
            .expect("the fixture response has a content length");
        while response.len() < header_end + 4 + content_length {
            let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
                .await
                .expect("the raw fixture response body arrives")
                .expect("read the raw fixture response body");
            assert!(n > 0, "the raw fixture closed during a response body");
            response.extend_from_slice(&buf[..n]);
        }
        let body: serde_json::Value =
            serde_json::from_slice(&response[header_end + 4..header_end + 4 + content_length])
                .expect("the fixture response is JSON");
        assert_eq!(body["id"], expected_id);
        response = response[header_end + 4 + content_length..].to_vec();
    }

    let requests = recorded.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "both buffered requests were recorded");
    server.abort();
}

/// A deterministic TWO-RAW-CONNECTION test: complete a request on
/// connection A, keep A OPEN (keep-alive), then send a request on
/// connection B and verify B is serviced WHILE A remains open.
///
/// The control closes A (or sends `Connection: close`) before B's request,
/// proving the test can distinguish "B starved because A held the server"
/// from "B starved for another reason".
///
/// The FIXED fixture (concurrent per-connection handling) services B while
/// A stays open — the serial hazard is removed. This test does NOT claim
/// to reproduce the historical CI failures; it only pins the fixture's
/// concurrent behavior.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_two_raw_connections_b_is_serviced_while_a_stays_open() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let addr = listener.local_addr().expect("the listener has an address");
    let handler: Arc<Mutex<TestHandler>> = Arc::new(Mutex::new(json_handler("")));
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let server = http_server(listener, handler, recorded.clone());

    // ── connection A: complete a request, keep the connection OPEN ──
    let mut a = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect A");
    let body_a = br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let req_a = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body_a.len(),
        String::from_utf8_lossy(body_a)
    );
    a.write_all(req_a.as_bytes())
        .await
        .expect("write A's request");
    // Read A's response (headers + body).
    let mut buf_a = [0u8; 8192];
    let n_a = a.read(&mut buf_a).await.expect("read A's response");
    assert!(n_a > 0, "A received a response");
    let resp_a = String::from_utf8_lossy(&buf_a[..n_a]).to_string();
    assert!(
        resp_a.contains("200 OK"),
        "A's request was serviced, got: {resp_a}"
    );
    // A REMAINS OPEN (we do not close it).

    // ── connection B: send a request while A is still open ──
    let mut b = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect B");
    let body_b = br#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
    let req_b = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body_b.len(),
        String::from_utf8_lossy(body_b)
    );
    b.write_all(req_b.as_bytes())
        .await
        .expect("write B's request");
    // B must be serviced WHILE A remains open. Use a timeout so a starved
    // B fails loudly instead of hanging.
    let read_b = tokio::time::timeout(Duration::from_secs(5), b.read(&mut buf_a))
        .await
        .expect("B was serviced within 5 s while A stayed open — the serial hazard is removed")
        .expect("read B's response");
    assert!(read_b > 0, "B received a response");
    let resp_b = String::from_utf8_lossy(&buf_a[..read_b]).to_string();
    assert!(
        resp_b.contains("200 OK"),
        "B's request was serviced while A stayed open, got: {resp_b}"
    );

    // ── control: close A, then a THIRD connection C is also serviced ──
    drop(a); // close A
    let mut c = tokio::net::TcpStream::connect(addr)
        .await
        .expect("connect C");
    let body_c = br#"{"jsonrpc":"2.0","id":3,"method":"tools/list","params":{}}"#;
    let req_c = format!(
        "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body_c.len(),
        String::from_utf8_lossy(body_c)
    );
    c.write_all(req_c.as_bytes())
        .await
        .expect("write C's request");
    let read_c = tokio::time::timeout(Duration::from_secs(5), c.read(&mut buf_a))
        .await
        .expect("C was serviced within 5 s after A closed")
        .expect("read C's response");
    assert!(read_c > 0, "C received a response");

    server.abort();
}
