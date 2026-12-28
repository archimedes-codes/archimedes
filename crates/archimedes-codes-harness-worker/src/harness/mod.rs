//! Desktop harness layer (`dispatch`, `launch`, `r#loop`) composing
//! `archimedes-codes-harness-core`, `archimedes-codes-harness-coding`, `archimedes-codes-harness-web`,
//! `archimedes-codes-harness-mcp`, and `archimedes-codes-harness-codemode`.

pub use archimedes_codes_harness_coding::harness::{prompt, tool_specs};
pub use archimedes_codes_harness_core::harness::{
    agent_loop, ask, catalog, compact, provider, retry, store, turn_primitives,
};
pub use archimedes_codes_harness_core::{model_key, wire};

pub mod dispatch;
pub mod launch;
pub mod r#loop;
#[cfg(any(test, feature = "test-support"))]
mod mock_dispatcher;

pub use agent_loop::{AgentLoopBuilder, AgentLoopHandles, CoreAgentLoop, CoreControlCmd};
pub use catalog::{
    discover_models, merge_catalog, CompactionConfig, DiscoveredMeta, Model, ModelCatalog,
    ProviderDiscovery, DEFAULT_CONTEXT_WINDOW,
};
pub use compact::{split_for_compaction, Compactor};
#[cfg(any(test, feature = "test-support"))]
pub use dispatch::MockDispatcher;
pub use dispatch::{InProcessDispatcher, SubagentDispatcher};
pub use model_key::{ModelKey, ModelRef};
pub use prompt::{
    build_child_system_message, build_main_prompt, load_project_context, PromptContext,
};
pub use provider::{
    build_provider, AnthropicProvider, ArgumentDefect, ChatMessage, ChatRole, FinishReason,
    MessageContent, ModelOptions, ModelRequest, OpenAiCompatibleProvider, OpenAiResponsesProvider,
    Provider, ProviderError, ProviderEvent, ToolCall, ToolCallDelta, ToolSpec, Usage,
};
pub use r#loop::{AgentLoop, ControlCmd, LoopParams, Prompt, PromptTurn, SudoDeps};
pub use retry::RetryPolicy;
pub use store::{DisplayRow, NoopStore, Store};
pub use tool_specs::tool_specs;
pub use wire::WireApi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argument_defect_is_re_exported_at_the_harness_root() {
        let _: fn(ArgumentDefect) -> Option<ArgumentDefect> = Some;
        let _tc = ToolCall {
            id: "1".into(),
            name: "read".into(),
            arguments: serde_json::json!({}),
            defect: Some(ArgumentDefect {
                raw: "{".into(),
                error: "eof".into(),
            }),
        };
    }
}
