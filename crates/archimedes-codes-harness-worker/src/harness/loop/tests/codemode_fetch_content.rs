//! A focused pin for the readable `tools.fetch_content` route from a codemode
//! script.
//!
//! This module exists because `codemode.rs` is baselined at 2,060 code lines and
//! may not grow (the file-size ratchet). The test drives a REAL QuickJS script
//! through the real `AgentLoop`/`dispatch_tool` path — the scripted provider only
//! stands in for the model — and asserts the nested `fetch_content` row carries
//! the extracted Markdown and the metadata envelope the web tool produces.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::super::*;
use super::support::{build_loop, ScriptedProvider};
use crate::harness::provider::{FinishReason, Provider, ProviderEvent, ToolCall};
use crate::harness::retry::RetryPolicy;
use archimedes_codes_harness_coding::tools::ContentBlock;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The article fixture, read from the web crate. The extraction markers asserted
/// below (`# Understanding Modern Web Search Systems`, `Crawlers fetch documents
/// at scale`, `## Architecture Components`) and the footer `Copyright 2025` that
/// the extractor must DROP all come from this file.
const ARTICLE_HTML: &str =
    include_str!("../../../../../archimedes-codes-harness-web/src/fixtures/article.html");

/// The text of a [`ToolResult`]'s first block (the same read `result_text` in
/// `loop.rs` makes; this local copy keeps the module self-contained).
fn text(result: &ToolResult) -> String {
    result
        .content
        .first()
        .map(|b| match b {
            ContentBlock::Text { text } => text.clone(),
            ContentBlock::Image { .. } => String::new(),
        })
        .unwrap_or_default()
}

/// A plain terminal turn — the loop is built but never driven through
/// `handle_prompt`; this only satisfies `ScriptedProvider`'s "at least one
/// script" invariant.
fn terminal_scripts() -> Vec<Option<Vec<ProviderEvent>>> {
    vec![Some(vec![
        ProviderEvent::TextDelta("ok".to_string()),
        ProviderEvent::Done(FinishReason::Stop),
    ])]
}

/// Build a loop with no settings layer, so the all-`Allow` posture is in force.
fn build_fetch_loop(
    provider: Box<dyn Provider>,
) -> (
    archimedes_codes_harness_core::test_support::ScratchDir,
    AgentLoop,
) {
    let (events_tx, _events_rx) = mpsc::unbounded_channel();
    build_loop(
        provider,
        events_tx,
        Arc::new(StdMutex::new(CancellationToken::new())),
        watch::channel(0u64).0,
        RetryPolicy::new_with(5, Duration::from_millis(1)),
    )
}

/// Run `script` as a `codemode` call and hand back the parent result (the
/// `.await.0` projection — the result, not the refusal/acceptance flags).
async fn run_fetch_script(loop_: &mut AgentLoop, id: &str, script: &str) -> ToolResult {
    loop_
        .dispatch_tool(
            &ToolCall {
                id: id.to_string(),
                name: "codemode".to_string(),
                arguments: json!({ "code": script }),
                defect: None,
            },
            &CancellationToken::new(),
        )
        .await
        .0
}

/// The readable `fetch_content` route from a real script: the nested call lands
/// one `details.calls` row whose `text` is the extracted Markdown and whose
/// `details` carry the web tool's metadata envelope.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn script_fetch_content_returns_readable_html_and_metadata() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/article"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ARTICLE_HTML, "text/html"))
        .mount(&server)
        .await;
    let (provider, _calls) = ScriptedProvider::new(terminal_scripts());
    let (_space, mut loop_) = build_fetch_loop(Box::new(provider));
    let url = format!("{}/article", server.uri());

    let script = format!(
        "const result = await tools.fetch_content({{ url: {url:?} }});\n\
         JSON.stringify({{ isError: result.isError, text: result.text, details: result.details }});"
    );
    let result = run_fetch_script(&mut loop_, "fc1", &script).await;
    assert!(
        !result.is_error,
        "the parent script succeeded: {}",
        text(&result)
    );

    // The script's completion value is the JSON the script itself stringified.
    let payload: Value = serde_json::from_str(&text(&result)).unwrap_or_else(|e| {
        panic!(
            "the script's completion value is valid JSON: {} — {e}",
            text(&result)
        )
    });
    assert_eq!(
        payload["isError"].as_bool(),
        Some(false),
        "the nested fetch_content call did not error: {payload}"
    );

    // The parent's own `details.calls` carries the nested row.
    let rows = result
        .details
        .as_ref()
        .and_then(|d| d.get("calls"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(rows.len(), 1, "one nested call, one row: {rows:?}");
    let row = &rows[0];
    assert_eq!(
        row["toolName"].as_str(),
        Some("fetch_content"),
        "the row names the nested tool: {row}"
    );
    assert_eq!(row["status"].as_str(), Some("ok"), "{row}");
    assert_eq!(row["isError"].as_bool(), Some(false), "{row}");

    // The row's `text` is the extracted Markdown — readable, not raw HTML.
    let row_text = row["text"].as_str().unwrap_or_default();
    assert!(
        row_text.contains("# Understanding Modern Web Search Systems"),
        "the article's h1 became a Markdown heading: {row_text:?}"
    );
    assert!(
        row_text.contains("Crawlers fetch documents at scale"),
        "the article body text survived extraction: {row_text:?}"
    );
    assert!(
        row_text.contains("## Architecture Components"),
        "the article's h2 became a Markdown heading: {row_text:?}"
    );
    assert!(
        !row_text.contains("<h1>") && !row_text.contains("<article>"),
        "the extractor returned Markdown, not raw HTML: {row_text:?}"
    );
    assert!(
        !row_text.contains("Copyright 2025"),
        "the footer was stripped from the readable extraction: {row_text:?}"
    );

    // The script-visible nested result agrees with the row.
    assert_eq!(
        payload["text"].as_str(),
        Some(row_text),
        "the script's `result.text` is the row's text: {payload}"
    );

    // The metadata envelope the web tool produces.
    let details = &row["details"];
    assert!(details.is_object(), "the row carries details: {details:?}");
    assert_eq!(
        details["title"].as_str(),
        Some("Understanding Modern Web Search Systems"),
        "the extractor read the article's title: {details:?}"
    );
    assert_eq!(
        details["status"].as_u64(),
        Some(200),
        "the fetched status is recorded: {details:?}"
    );
    assert_eq!(
        details["extractor"].as_str(),
        Some("article"),
        "the article extractor handled the page: {details:?}"
    );
    assert_eq!(
        details["url"].as_str(),
        Some(url.as_str()),
        "the details name the requested local URL: {details:?}"
    );
    assert_eq!(
        details["truncated"].as_bool(),
        Some(false),
        "the article fits under the default max_chars: {details:?}"
    );
    let response_id = details["responseId"]
        .as_str()
        .expect("responseId is a string in the details envelope");
    assert!(
        !response_id.is_empty(),
        "responseId is nonempty (its generated value is not asserted): {details:?}"
    );

    // The script-visible `result.details` is the same envelope.
    assert_eq!(
        payload["details"], *details,
        "the script's `result.details` matches the row's details: {payload}"
    );
}
