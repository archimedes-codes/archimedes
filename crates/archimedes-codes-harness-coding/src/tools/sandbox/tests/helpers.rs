//! Shared test helpers for the sandbox tests (extracted from `mod.rs` to keep
//! that file within its file-size baseline — context-controls Task 4).

use std::path::Path;

use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::policy::{AccessPolicy, FilePolicy};
use crate::tools::exec::execute_tool;
use crate::tools::types::{ContentBlock, ToolCtx, ToolResult};

/// The test ctx: `shell: Sandboxed` (the tier under test). HERMETIC —
/// single-root boundary and an empty deny-list, NEVER the `$HOME`-
/// reading boundary helpers (the `exec.rs` test-module rule).
pub(super) fn confined_ctx(cwd: &Path, reads: AccessPolicy) -> ToolCtx {
    ToolCtx {
        cwd: cwd.to_path_buf(),
        cancel: CancellationToken::new(),
        skill_roots: None,
        boundary: vec![cwd.to_path_buf()],
        file_policy: FilePolicy {
            reads,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Sandboxed,
            ..Default::default()
        },
        protected: Vec::new(),
        rules: Vec::new(),
        home: None,
        web: Default::default(),
        render_requester: None,
        event_sink: None,
        tool_results_dir: None,
    }
}

/// Run `command` confined to `cwd`.
pub(super) async fn run(ctx: &ToolCtx, command: &str) -> ToolResult {
    execute_tool(ctx, "bash", &json!({ "command": command })).await
}

/// The first text block's text.
pub(super) fn text_of(r: &ToolResult) -> String {
    match &r.content[0] {
        ContentBlock::Text { text } => text.clone(),
        other => panic!("expected a text block, got {other:?}"),
    }
}
