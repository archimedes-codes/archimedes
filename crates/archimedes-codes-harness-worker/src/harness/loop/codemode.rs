//! Desktop `AgentLoop` adapter onto [`archimedes_codes_harness_codemode::bridge::exec_codemode`].
//!
//! All QuickJS engine and nested-call orchestration lives in
//! `archimedes_codes_harness_codemode::bridge` (moving into `archimedes-codes-harness-codemode`); this
//! thin module wires `&AgentLoop`'s registry, file-policy gate, `ToolCtx`, and
//! `McpManager` into [`CodemodeHost`].

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::super::dispatch::is_tool_enabled;
use super::AgentLoop;
use crate::harness::provider::{ToolCall, ToolSpec};
use archimedes_codes_harness_codemode::bridge::{
    exec_codemode as run_codemode_bridge, CodemodeGateOutcome, CodemodeHost, CodemodeMcpTool,
    FetchRequest,
};
use archimedes_codes_harness_coding::policy::Decision;
use archimedes_codes_harness_coding::tools::exec::{lookup, script_access};
use archimedes_codes_harness_coding::tools::ToolCtx;
use archimedes_codes_harness_core::core_tool::cancelled_tool_result;
use archimedes_codes_harness_core::core_types::ToolResult;
use archimedes_codes_harness_mcp::mcp_tool;
use archimedes_codes_harness_web::net::{safe_fetch, FetchOpts};

struct LoopCodemodeHost<'a> {
    loop_: &'a AgentLoop,
    ctx: ToolCtx,
}

impl CodemodeHost for LoopCodemodeHost<'_> {
    fn advertised_specs(&self) -> Vec<ToolSpec> {
        self.loop_.advertised_specs()
    }

    fn is_tool_enabled(&self, name: &str) -> bool {
        is_tool_enabled(self.loop_.enabled_tools(), name)
    }

    fn is_script_callable(&self, name: &str) -> bool {
        script_access(&self.loop_.tool_registry, name).is_callable()
    }

    /// The allow-list proxy for the `fetch()` global: the engine built-in whose
    /// `Mode::Raw` path already leaves through `safe_fetch`.
    ///
    /// ADR 0146 justifies the global on the ground that "a script can already reach the
    /// network today, as `await tools.fetch_content({ url, mode: \"raw\" })`". That
    /// sentence is only true while `fetch_content` is ENABLED — so when a session's
    /// `enabled_tools` drops it, the global must go with it. Without this, a session
    /// configured `["codemode", "read"]` removes `fetch_content`, `web_search`, `bash`
    /// and `mcp` from the model and still lets a script send arbitrary HTTP requests,
    /// which is strictly wider than the reach the same configuration grants the model.
    ///
    /// `None` from `is_tool_enabled` means "no allow-list, everything enabled", so the
    /// guard is inert unless a session has actually restricted tools.
    fn network_gate_tool(&self) -> Option<&'static str> {
        Some("fetch_content")
    }

    fn gate_nested<'a>(
        &'a self,
        call: &'a ToolCall,
        turn: &'a CancellationToken,
    ) -> BoxFuture<'a, CodemodeGateOutcome> {
        Box::pin(async move {
            match self.loop_.policy_verdict(call) {
                Some(Decision::Ask) => {
                    let guard = self.loop_.guard_target(call);
                    if self.loop_.gate_tool(call, turn, guard.as_deref()).await {
                        CodemodeGateOutcome::Allow
                    } else {
                        CodemodeGateOutcome::Deny(ToolResult::fail(
                            "permission denied".to_string(),
                            None,
                        ))
                    }
                }
                Some(Decision::Deny) => {
                    CodemodeGateOutcome::Deny(self.loop_.deny_tool_result(call))
                }
                _ => CodemodeGateOutcome::Allow,
            }
        })
    }

    fn dispatch_nested<'a>(
        &'a self,
        call: &'a ToolCall,
        turn: &'a CancellationToken,
    ) -> BoxFuture<'a, ToolResult> {
        Box::pin(async move {
            if call.name == "mcp" {
                tokio::select! {
                    result = mcp_tool(&self.loop_.mcp, &call.arguments, turn) => result,
                    _ = turn.cancelled() => cancelled_tool_result(),
                }
            } else {
                match lookup(&self.loop_.tool_registry, &call.name) {
                    Some(entry) => {
                        let executor = Arc::clone(&entry.executor);
                        executor.execute(&self.ctx, call.arguments.clone()).await
                    }
                    None => ToolResult::fail(format!("unknown tool: {}", call.name), None),
                }
            }
        })
    }

    fn emit_live_update(&self, tool_call_id: &str, tool_name: &str, args: Value, partial: Value) {
        self.ctx
            .emit_tool_execution_update(tool_call_id, tool_name, args, partial);
    }

    fn mcp_server_names(&self) -> Vec<String> {
        self.loop_.mcp.server_names()
    }

    fn mcp_list_tools<'a>(
        &'a self,
        server: &'a str,
        turn: &'a CancellationToken,
        timeout: Duration,
    ) -> BoxFuture<'a, Result<Vec<CodemodeMcpTool>, String>> {
        Box::pin(async move {
            self.loop_
                .mcp
                .list_tools(server, turn, timeout)
                .await
                .map(|tools| {
                    tools
                        .into_iter()
                        .map(|tool| CodemodeMcpTool {
                            name: tool.name,
                            description: tool.description,
                            input_schema: tool.input_schema,
                        })
                        .collect()
                })
        })
    }

    /// The `fetch()` global's egress leg: build the options through the `-web`
    /// builder, then leave through `safe_fetch`.
    ///
    /// THREE rules this body is load-bearing for, each of them the reason the
    /// `fetch()` global is shaped the way it is:
    ///
    /// 1. **No second egress implementation.** The request leaves through
    ///    `safe_fetch` and inherits its http/https-only scheme check (re-checked per
    ///    hop), the pre-resolve + blocklist on every resolved address, DNS pinning
    ///    against rebinding, five redirects re-checked per hop, the cross-origin
    ///    credential strip, the 5 MiB body cap and the 15 s / 10 s timeouts. None of
    ///    that is re-implemented here, and no `reqwest` type is named — which this
    ///    crate may not do at all. That is why the `reqwest`-typed fields are built
    ///    by `FetchOpts::for_codemode_fetch` in `-web` instead of inline.
    /// 2. **`turn` is threaded, never a fresh token.** It originates as
    ///    `self.ctx.cancel`, so the request is abort-aware through `safe_fetch`'s own
    ///    `tokio::select!` on `cancel.cancelled()`, its per-hop re-check and its
    ///    per-chunk re-check. The parked `fetch_url` host-tool design could not do
    ///    this and had to pass a never-cancelled token.
    /// 3. **No `WebCtx` is constructed.** `safe_fetch` takes
    ///    `(url, &FetchOpts, &CancellationToken)` and names no `WebCtx`; the only
    ///    field a direct call needs is the cancel token, passed bare. Building one
    ///    would be dead weight (or would mean routing through `exec_fetch_content`,
    ///    which would inherit that tool's `max_chars` truncation and response-id
    ///    cache instead of a raw fetch).
    ///
    /// THE COMPRESSION GAP IS REAL AND DELIBERATELY UNFIXED HERE. `reqwest` is
    /// `default-features = false` in every manifest that names it, so no
    /// decompression feature is enabled anywhere, nothing sets `accept-encoding`, and
    /// `FetchOutcome` carries no header map — so a server that compresses anyway
    /// produces mojibake in `body` and the condition is UNDETECTABLE, not merely
    /// unhandled. Supporting it is a `-web` manifest change plus a public-type change
    /// (two crates). Do not "fix" it by guessing a header key.
    fn dispatch_fetch<'a>(
        &'a self,
        request: FetchRequest,
        turn: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let mut opts =
                FetchOpts::for_codemode_fetch(request.method.as_deref(), &request.headers)?;
            opts.body = request.body.map(|b| b.into_bytes());
            opts.proxy = self.ctx.web.proxy.clone();
            let outcome = safe_fetch(&request.url, &opts, turn)
                .await
                .map_err(|e| e.to_string())?;
            // THE FOUR-KEY CONTRACT. Exactly `status`, `url`, `contentType`, `body` —
            // mirroring `FetchOutcome`'s four fields one-for-one, and deliberately no
            // `truncated` (safe_fetch never truncates; it returns `TooLarge`), no
            // `byteLength` (bytes versus JS's UTF-16 code units diverge on any
            // non-ASCII body) and no `encoded` (the header is discarded, above).
            Ok(json!({
                "status": outcome.status,
                "url": outcome.final_url.to_string(),
                "contentType": outcome.content_type,
                "body": String::from_utf8_lossy(&outcome.body),
            }))
        })
    }
}

pub(super) async fn exec_codemode(
    loop_: &AgentLoop,
    parent_call_id: &str,
    args: &Value,
    turn: &CancellationToken,
) -> ToolResult {
    let ctx = loop_
        .permissions
        .to_tool_ctx(loop_.space_cwd.clone(), turn.clone());
    let host = LoopCodemodeHost { loop_, ctx };
    run_codemode_bridge(&host, parent_call_id, args, turn).await
}

#[cfg(test)]
mod tests {
    use archimedes_codes_harness_codemode::bridge::callable_specs_with;
    use archimedes_codes_harness_coding::tools::exec::script_access;

    #[test]
    fn the_excluded_tools_are_neither_callable_nor_discoverable() {
        let registry = archimedes_codes_harness_coding::tools::exec::builtins();
        let callable = callable_specs_with(&crate::harness::r#loop::tool_specs(), |name| {
            script_access(&registry, name).is_callable()
        });
        let names: Vec<&str> = callable
            .iter()
            .map(|spec| spec["name"].as_str().unwrap_or_default())
            .collect();
        for (name, _) in archimedes_codes_harness_coding::tools::exec::LOOP_INTERNAL_SCRIPT {
            assert!(
                !names.contains(name),
                "`{name}` is excluded from scripts but reached the callable set: {names:?}"
            );
        }
        let advertised: Vec<String> = crate::harness::r#loop::tool_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        for name in [
            "ask",
            "sudo_exec",
            "manage_todo_list",
            "subagent",
            "list_agents",
        ] {
            assert!(
                advertised.iter().any(|n| n == name),
                "`{name}` should still be advertised to the MODEL: {advertised:?}"
            );
        }
        for name in ["bash", "read", "write", "edit", "grep", "mcp"] {
            assert!(
                names.contains(&name),
                "`{name}` is advertised and must be callable: {names:?}"
            );
        }
    }

    #[test]
    fn the_callable_specs_carry_the_advertised_description_verbatim() {
        let spec = crate::harness::r#loop::tool_specs()
            .into_iter()
            .find(|s| s.name == "bash")
            .expect("`bash` is advertised");
        let registry = archimedes_codes_harness_coding::tools::exec::builtins();
        let callable = callable_specs_with(std::slice::from_ref(&spec), |name| {
            script_access(&registry, name).is_callable()
        });
        assert_eq!(callable.len(), 1);
        assert_eq!(
            callable[0]["description"].as_str().expect("a description"),
            spec.description,
            "byte-identical, not paraphrased"
        );
        assert_eq!(
            callable[0]["parameters"], spec.parameters,
            "the schema the script discovers IS the advertised schema"
        );
    }
}
