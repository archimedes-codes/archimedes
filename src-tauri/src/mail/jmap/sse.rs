//! JMAP `EventSource` (RFC 8620 §7.3) push subscriber with auto-reconnect.

use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{BoxStream, StreamExt};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::mail::auth::TokenSource;
use crate::mail::provider::ChangeSignal;

const BASE_BACKOFF: Duration = Duration::from_secs(5);
const MAX_BACKOFF_EXP: u32 = 4; // 5s * 2^4 = 80s cap

/// `base * 2^min(failures, 4)` — 5s, 10s, 20s, 40s, 80s, 80s…
pub(super) fn backoff(base: Duration, failures: u32) -> Duration {
    base * 2u32.pow(failures.min(MAX_BACKOFF_EXP))
}

pub fn spawn_jmap_sse_stream(
    event_source_url: String,
    account_id: String,
    token_source: Arc<dyn TokenSource>,
    client: reqwest::Client,
    cancel: CancellationToken,
) -> BoxStream<'static, ChangeSignal> {
    spawn_with_backoff(
        event_source_url,
        account_id,
        token_source,
        client,
        cancel,
        BASE_BACKOFF,
    )
}

/// Same as [`spawn_jmap_sse_stream`] with an injectable backoff base (tests).
pub(super) fn spawn_with_backoff(
    event_source_url: String,
    account_id: String,
    tokens: Arc<dyn TokenSource>,
    client: reqwest::Client,
    cancel: CancellationToken,
    base: Duration,
) -> BoxStream<'static, ChangeSignal> {
    let (tx, rx) = tokio::sync::mpsc::channel(16);
    let url = event_source_url
        .replace("{types}", "Mailbox,Thread,Email")
        .replace("{closeafter}", "no")
        .replace("{ping}", "60");
    tokio::spawn(async move {
        let mut failures = 0u32;
        let mut refreshed_since_ok = false;
        let mut token = tokio::select! {
            _ = cancel.cancelled() => return,
            t = tokens.access_token() => match t {
                Ok(t) => t,
                Err(_) => return,
            },
        };
        loop {
            let attempt = connect_and_read(
                &client,
                &url,
                &token,
                &account_id,
                &tx,
                &mut failures,
                &mut refreshed_since_ok,
            );
            let outcome = tokio::select! {
                _ = cancel.cancelled() => return,
                o = attempt => o,
            };
            match outcome {
                Outcome::Closed => return,
                Outcome::Unauthorized => {
                    if refreshed_since_ok {
                        return;
                    }
                    refreshed_since_ok = true;
                    token = tokio::select! {
                        _ = cancel.cancelled() => return,
                        r = tokens.force_refresh() => match r {
                            Ok(t) => t,
                            Err(_) => return,
                        },
                    };
                    continue;
                }
                Outcome::Disconnected => {}
            }
            let wait = backoff(base, failures);
            failures = failures.saturating_add(1);
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(wait) => {}
            }
        }
    });
    futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|v| (v, rx)) })
        .boxed()
}

enum Outcome {
    /// The consumer dropped the stream.
    Closed,
    Unauthorized,
    Disconnected,
}

fn find_frame_end(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len() {
        if i + 1 < buf.len() && buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, i + 2));
        }
        if i + 3 < buf.len() && &buf[i..i + 4] == b"\r\n\r\n" {
            return Some((i, i + 4));
        }
    }
    None
}

async fn connect_and_read(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    account_id: &str,
    tx: &tokio::sync::mpsc::Sender<ChangeSignal>,
    failures: &mut u32,
    refreshed_since_ok: &mut bool,
) -> Outcome {
    let resp = match client
        .get(url)
        .bearer_auth(token)
        .header("Accept", "text/event-stream")
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return Outcome::Disconnected,
    };
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Outcome::Unauthorized;
    }
    if !resp.status().is_success() {
        return Outcome::Disconnected;
    }
    *failures = 0;
    *refreshed_since_ok = false;
    let mut raw: Vec<u8> = Vec::new();
    let mut bytes = resp.bytes_stream();
    while let Some(Ok(chunk)) = bytes.next().await {
        raw.extend_from_slice(&chunk);
        while let Some((end, next)) = find_frame_end(&raw) {
            let frame = String::from_utf8_lossy(&raw[..end]).replace("\r\n", "\n");
            raw.drain(..next);
            if let Some(types) = parse_state_frame(&frame) {
                let sig = ChangeSignal {
                    account_id: account_id.to_string(),
                    changed_types: types,
                };
                if tx.send(sig).await.is_err() {
                    return Outcome::Closed;
                }
            }
        }
    }
    Outcome::Disconnected
}

/// Changed type names of an `event: state` frame (sorted, deduplicated).
pub(super) fn parse_state_frame(frame: &str) -> Option<Vec<String>> {
    let (mut event, mut data) = (None, String::new());
    for line in frame.lines() {
        if let Some(v) = line.strip_prefix("event:") {
            event = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(v.trim_start());
        }
    }
    if event.as_deref() != Some("state") {
        return None;
    }
    let v: Value = serde_json::from_str(&data).ok()?;
    let mut types: Vec<String> = v["changed"]
        .as_object()?
        .values()
        .filter_map(Value::as_object)
        .flat_map(|m| m.keys().cloned())
        .collect();
    types.sort();
    types.dedup();
    (!types.is_empty()).then_some(types)
}

#[cfg(test)]
mod tests {
    use super::super::client::test_support::FakeTokens;
    use super::*;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const FRAME: &str = "event: state\ndata: {\"@type\":\"StateChange\",\"changed\":{\"u1\":{\"Email\":\"s2\",\"Mailbox\":\"s3\"}}}\n\n";

    #[test]
    fn backoff_doubles_and_caps_at_80s() {
        let b = Duration::from_secs(5);
        let secs: Vec<u64> = (0..7).map(|f| backoff(b, f).as_secs()).collect();
        assert_eq!(secs, vec![5, 10, 20, 40, 80, 80, 80]);
    }

    #[test]
    fn ping_and_malformed_frames_are_ignored() {
        assert_eq!(parse_state_frame("event: ping\ndata: {}\n\n"), None);
        assert_eq!(parse_state_frame("event: state\ndata: nope\n\n"), None);
        assert_eq!(
            parse_state_frame(FRAME),
            Some(vec!["Email".to_string(), "Mailbox".to_string()])
        );
    }

    #[tokio::test]
    async fn streams_state_events_substitutes_template_and_cancels() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/events"))
            .and(query_param("types", "Mailbox,Thread,Email"))
            .and(query_param("closeafter", "no"))
            .and(query_param("ping", "60"))
            .and(header("Authorization", "Bearer old"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(FRAME, "text/event-stream"))
            .mount(&server)
            .await;
        let cancel = CancellationToken::new();
        let mut s = spawn_with_backoff(
            format!(
                "{}/events?types={{types}}&closeafter={{closeafter}}&ping={{ping}}",
                server.uri()
            ),
            "acc".into(),
            FakeTokens::new(),
            reqwest::Client::new(),
            cancel.clone(),
            Duration::from_millis(10),
        );
        let sig = tokio::time::timeout(Duration::from_secs(5), s.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sig.account_id, "acc");
        assert_eq!(sig.changed_types, vec!["Email", "Mailbox"]);
        // The mock closes after one frame, so the stream reconnects and yields again.
        assert!(tokio::time::timeout(Duration::from_secs(5), s.next())
            .await
            .unwrap()
            .is_some());
        cancel.cancel();
        let end = tokio::time::timeout(Duration::from_secs(5), async {
            while s.next().await.is_some() {}
        })
        .await;
        assert!(end.is_ok(), "stream must end after cancel");
    }

    #[tokio::test]
    async fn refreshes_token_on_401() {
        let server = MockServer::start().await;
        let tokens = FakeTokens::new();
        Mock::given(method("GET"))
            .and(header("Authorization", "Bearer old"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(header("Authorization", "Bearer new"))
            .respond_with(ResponseTemplate::new(200).set_body_raw(FRAME, "text/event-stream"))
            .mount(&server)
            .await;
        let cancel = CancellationToken::new();
        let mut s = spawn_with_backoff(
            format!("{}/events", server.uri()),
            "acc".into(),
            tokens.clone(),
            reqwest::Client::new(),
            cancel.clone(),
            Duration::from_millis(10),
        );
        let sig = tokio::time::timeout(Duration::from_secs(5), s.next())
            .await
            .unwrap();
        assert!(sig.is_some());
        assert_eq!(
            tokens.refreshes.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        cancel.cancel();
    }

    #[tokio::test]
    async fn persistent_401_exits_after_single_refresh() {
        let server = MockServer::start().await;
        let tokens = FakeTokens::new();
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let cancel = CancellationToken::new();
        let mut s = spawn_with_backoff(
            format!("{}/events", server.uri()),
            "acc".into(),
            tokens.clone(),
            reqwest::Client::new(),
            cancel.clone(),
            Duration::from_millis(10),
        );
        let next = tokio::time::timeout(Duration::from_secs(2), s.next())
            .await
            .expect("stream must terminate instead of spinning on persistent 401");
        assert!(next.is_none());
        assert_eq!(
            tokens.refreshes.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }
}
