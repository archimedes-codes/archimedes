//! Platform-neutral turn-engine building blocks shared by both
//! [`crate::harness::agent_loop::CoreAgentLoop`] (in-process mobile / embedded)
//! and the desktop [`crate::harness::r#loop::AgentLoop`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::core_tool::{abandoned_tool_result, effective_tool_name};
use crate::core_types::{ContentBlock, ImageRef, ToolEventSink, ToolResult};
use crate::events::{CompactionReason, EventSink, RpcEvent};
use crate::harness::ask::normalize_ask_params;
use crate::harness::compact;
use crate::harness::provider::{
    ChatMessage, ChatRole, FinishReason, MessageContent, ProviderError, ToolCall, ToolCallDelta,
    ToolSpec, Usage,
};
use crate::harness::retry::RetryPolicy;
use crate::harness::store::Store;
use crate::normalize::{compute_display_rows, normalize, ThoughtState, TurnState};

/// A prompt queued for the agent loop: user text plus optional image
/// attachments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptTurn {
    pub text: String,
    pub images: Vec<ImageRef>,
}

/// Backward-compatible alias for [`PromptTurn`].
pub type Prompt = PromptTurn;

/// Ceiling on consecutive identical refused tool batches before the turn caps
/// (`RpcEvent::turn_capped`).
pub const MAX_IDENTICAL_REFUSAL_RUNS: u32 = 3;

/// A compaction the loop must run before its next model call.
#[derive(Debug, Clone, Copy)]
pub struct CompactionTrigger {
    pub reason: CompactionReason,
    pub will_retry: bool,
}

/// Three-way outcome of a compaction pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactionRan {
    Compacted,
    Skipped,
    Failed,
}

/// Turn-scoped one-shot compaction trigger (cleared on `enter_turn`).
#[derive(Default)]
pub struct TurnControl {
    force_compact: Option<CompactionTrigger>,
}

impl TurnControl {
    pub fn enter_turn(&mut self) {
        self.force_compact = None;
    }

    pub fn arm(&mut self, reason: CompactionReason, will_retry: bool) {
        self.force_compact = Some(CompactionTrigger { reason, will_retry });
    }

    pub fn take(&mut self) -> Option<CompactionTrigger> {
        self.force_compact.take()
    }
}

/// Control-flow signal returned by turn-step helpers.
pub enum TurnFlow {
    Continue,
    Return,
}

/// Per-turn mutable state shared across model-call iterations.
pub struct TurnLoopState {
    pub turn_tool_results: Vec<Value>,
    pub message_started: bool,
    pub overflow_recovered: bool,
    pub identical_refusal_runs: u32,
}

/// Per-index streaming state while a tool call's name and arguments arrive.
#[derive(Debug, Default, Clone)]
pub struct StreamingToolCallState {
    pub id: Option<String>,
    pub name: String,
    pub announced: bool,
    pub pending_args: String,
}

/// Per-model-call stream accumulator.
#[derive(Default)]
pub struct TurnAccumulator {
    pub text: String,
    pub thinking: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<Usage>,
    pub finish: Option<FinishReason>,
    pub tool_call_deltas: usize,
    pub streaming_tool_calls: BTreeMap<u32, StreamingToolCallState>,
    pub announced_streaming: Vec<(String, String)>,
}

impl TurnAccumulator {
    /// Record one `ProviderEvent::ToolCallDelta`, returning outbound `RpcEvent`s
    /// (`toolcall_start` once `id` and `name` are known, plus `toolcall_delta`
    /// carrying the index-correlated `id`).
    pub fn record_tool_call_delta(&mut self, d: ToolCallDelta) -> Vec<RpcEvent> {
        self.tool_call_deltas += 1;
        let usage = self.usage_value();
        let entry = self.streaming_tool_calls.entry(d.index).or_default();
        if let Some(id) = d.id.filter(|s| !s.is_empty()) {
            entry.id = Some(id);
        }
        if let Some(name_frag) = d.name.filter(|s| !s.is_empty()) {
            entry.name.push_str(&name_frag);
        }

        let mut events = Vec::new();
        if !entry.announced {
            if let Some(id) = entry.id.clone() {
                if !entry.name.is_empty() {
                    entry.announced = true;
                    let name = entry.name.clone();
                    self.announced_streaming.push((id.clone(), name.clone()));
                    events.push(RpcEvent::message_update {
                        usage: usage.clone(),
                        assistant_message_event: json!({
                            "type": "toolcall_start",
                            "contentIndex": d.index,
                            "id": id,
                            "toolName": name,
                        }),
                    });
                    if !entry.pending_args.is_empty() {
                        let buffered = std::mem::take(&mut entry.pending_args);
                        events.push(RpcEvent::message_update {
                            usage: usage.clone(),
                            assistant_message_event: json!({
                                "type": "toolcall_delta",
                                "contentIndex": d.index,
                                "id": entry.id,
                                "delta": buffered,
                            }),
                        });
                    }
                }
            }
        }

        if let Some(args) = d.arguments {
            if entry.announced {
                events.push(RpcEvent::message_update {
                    usage,
                    assistant_message_event: json!({
                        "type": "toolcall_delta",
                        "contentIndex": d.index,
                        "id": entry.id,
                        "delta": args,
                    }),
                });
            } else {
                entry.pending_args.push_str(&args);
                events.push(RpcEvent::message_update {
                    usage,
                    assistant_message_event: json!({
                        "type": "toolcall_delta",
                        "contentIndex": d.index,
                        "id": entry.id,
                        "delta": args,
                    }),
                });
            }
        }
        events
    }

    /// All tool calls announced during this attempt — completed `tool_calls`
    /// plus any early-announced streaming calls that never reached `ToolCall`.
    pub fn all_announced_tool_calls(&self) -> Vec<ToolCall> {
        let mut out = self.tool_calls.clone();
        let mut seen: HashSet<&str> = self.tool_calls.iter().map(|tc| tc.id.as_str()).collect();
        for (id, name) in &self.announced_streaming {
            if seen.insert(id.as_str()) {
                out.push(ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    arguments: json!({}),
                    defect: None,
                });
            }
        }
        out
    }

    /// Early-announced streaming calls that never arrived as completed
    /// `ToolCall`s in `dispatched` (so they can be closed cleanly instead of
    /// spinning forever).
    pub fn uncompleted_streaming_calls(&self, dispatched: &[ToolCall]) -> Vec<ToolCall> {
        let seen: HashSet<&str> = dispatched.iter().map(|tc| tc.id.as_str()).collect();
        self.announced_streaming
            .iter()
            .filter(|(id, _)| !seen.contains(id.as_str()))
            .map(|(id, name)| ToolCall {
                id: id.clone(),
                name: name.clone(),
                arguments: json!({}),
                defect: None,
            })
            .collect()
    }

    pub fn usage_value(&self) -> Value {
        match self.usage {
            Some(u) => json!({
                "inputTokens": u.input_tokens,
                "outputTokens": u.output_tokens,
            }),
            None => json!({ "inputTokens": 0, "outputTokens": 0 }),
        }
    }

    /// Build the pi-shaped assistant message value (`text` / `thinking` /
    /// `toolCall` blocks) for `message_end` and `agent_end`.
    pub fn assistant_message_value(&self) -> Value {
        let mut content: Vec<Value> = Vec::new();
        if !self.text.is_empty() {
            content.push(json!({ "type": "text", "text": self.text }));
        }
        if !self.thinking.is_empty() {
            content.push(json!({ "type": "thinking", "thinking": self.thinking }));
        }
        for tc in &self.tool_calls {
            content.push(json!({
                "type": "toolCall",
                "id": tc.id,
                "name": tc.name,
                "arguments": tc.arguments,
            }));
        }
        json!({ "role": "assistant", "content": content })
    }

    /// Whether this attempt has streamed any partial output (text, thinking, or
    /// announced tool calls) that must be retracted before retrying.
    pub fn has_partial_output(&self) -> bool {
        !self.text.is_empty()
            || !self.thinking.is_empty()
            || !self.tool_calls.is_empty()
            || !self.announced_streaming.is_empty()
    }
}

/// Borrowed view of the `RpcEvent -> normalize -> EventSink -> persist_display -> events`
/// pipeline, shared by loop emissions and live `ToolEventSink` updates.
pub struct EmitPipeline<'a> {
    pub session_id: &'a str,
    pub sink: &'a Arc<dyn EventSink>,
    pub store: &'a Arc<dyn Store>,
    pub turn_state: &'a StdMutex<TurnState>,
    pub text_acc: &'a StdMutex<HashMap<String, String>>,
    pub tool_state: &'a StdMutex<HashMap<String, Value>>,
    pub thought_state: &'a StdMutex<ThoughtState>,
    pub events: &'a mpsc::UnboundedSender<RpcEvent>,
}

impl EmitPipeline<'_> {
    pub fn run(&self, ev: RpcEvent) {
        let updates = normalize(
            &ev,
            &mut self.turn_state.lock().unwrap_or_else(|p| p.into_inner()),
        );
        for u in &updates {
            self.sink.emit(
                "session-update",
                json!({ "sessionId": self.session_id, "update": u }),
            );
            let rows = compute_display_rows(u, self.text_acc, self.tool_state, self.thought_state);
            let _ = self.store.persist_display(self.session_id, &rows);
        }
        let _ = self.events.send(ev);
    }
}

struct LoopEventSinkInner {
    session_id: String,
    sink: Arc<dyn EventSink>,
    store: Arc<dyn Store>,
    events: mpsc::UnboundedSender<RpcEvent>,
    turn_state: StdMutex<TurnState>,
    text_acc: StdMutex<HashMap<String, String>>,
    tool_state: StdMutex<HashMap<String, Value>>,
    thought_state: StdMutex<ThoughtState>,
}

impl LoopEventSinkInner {
    fn pipeline(&self) -> EmitPipeline<'_> {
        EmitPipeline {
            session_id: &self.session_id,
            sink: &self.sink,
            store: &self.store,
            turn_state: &self.turn_state,
            text_acc: &self.text_acc,
            tool_state: &self.tool_state,
            thought_state: &self.thought_state,
            events: &self.events,
        }
    }
}

/// [`ToolEventSink`] that routes `tool_execution_update` frames through the
/// same [`EmitPipeline`] as the owning loop.
pub struct LoopEventSink {
    inner: Arc<LoopEventSinkInner>,
}

impl LoopEventSink {
    pub fn new(
        session_id: String,
        sink: Arc<dyn EventSink>,
        store: Arc<dyn Store>,
        events: mpsc::UnboundedSender<RpcEvent>,
    ) -> Self {
        Self {
            inner: Arc::new(LoopEventSinkInner {
                session_id,
                sink,
                store,
                events,
                turn_state: StdMutex::new(TurnState::default()),
                text_acc: StdMutex::new(HashMap::new()),
                tool_state: StdMutex::new(HashMap::new()),
                thought_state: StdMutex::new(ThoughtState::default()),
            }),
        }
    }
}

impl ToolEventSink for LoopEventSink {
    fn emit_tool_execution_update(
        &self,
        tool_call_id: String,
        tool_name: String,
        args: Value,
        partial_result: Value,
    ) {
        self.inner.pipeline().run(RpcEvent::tool_execution_update {
            tool_call_id,
            tool_name,
            args,
            partial_result,
        });
    }
}

/// Normalize a `ToolCall` for display frames (only `ask` needs option/id
/// normalization; all other calls pass through unchanged).
pub fn normalized_for_display(tc: &ToolCall) -> ToolCall {
    if tc.name != "ask" {
        return tc.clone();
    }
    ToolCall {
        id: tc.id.clone(),
        name: tc.name.clone(),
        arguments: normalize_ask_params(&tc.arguments),
        defect: None,
    }
}

/// Diagnostic sentence when a stream carried tool-call deltas yet settled with
/// zero assembled tool calls dispatched.
pub fn settled_with_nothing_dispatched(
    finish: Option<FinishReason>,
    text_chars: usize,
    tool_call_deltas: usize,
) -> Option<String> {
    if tool_call_deltas == 0 {
        return None;
    }
    let reason = match finish {
        Some(FinishReason::Stop) => "stop",
        Some(FinishReason::ToolCalls) => "tool_calls",
        Some(FinishReason::Length) => "length",
        Some(FinishReason::Error) => "error",
        None => "none",
    };
    Some(format!(
        "settled with no tool call dispatched: finish_reason `{reason}` with {text_chars} \
         chars of streamed text and {tool_call_deltas} streamed tool-call delta(s) — a call \
         was streamed and never dispatched, so the turn settled as a success with nothing \
         run (where the call went is the provider parser's account)"
    ))
}

/// Order-independent signature of a wholesale-refused tool batch, or `None` if
/// any call in the batch was accepted (or lengths disagree).
pub fn batch_signature(tool_calls: &[ToolCall], refused: &[bool]) -> Option<String> {
    if tool_calls.len() != refused.len() {
        return None;
    }
    if refused.iter().any(|was_refused| !*was_refused) {
        return None;
    }
    let mut parts: Vec<String> = tool_calls
        .iter()
        .map(|tc| format!("{}\u{0}{}", tc.name, tc.arguments))
        .collect();
    parts.sort();
    Some(parts.join("\n"))
}

/// The required key a property schema declares itself an alias of (`"Alias for <key>"`).
pub fn declared_alias_of(schema: &Value) -> Option<&str> {
    let description = schema.get("description").and_then(Value::as_str)?;
    let named = description.strip_prefix("Alias for ")?;
    let named = named.trim().trim_matches('`').trim_end_matches('.').trim();
    if named.is_empty() {
        return None;
    }
    Some(named)
}

fn required_key_satisfied(
    spec: &ToolSpec,
    keys: Option<&serde_json::Map<String, Value>>,
    key: &str,
) -> bool {
    let Some(args) = keys else {
        return false;
    };
    if args.contains_key(key) {
        return true;
    }
    let Some(properties) = spec.parameters.get("properties").and_then(Value::as_object) else {
        return false;
    };
    properties.iter().any(|(alias, schema)| {
        declared_alias_of(schema) == Some(key) && args.contains_key(alias.as_str())
    })
}

/// Whether the advertised schema for `tc` names a `required` parameter that
/// `tc.arguments` neither carries directly nor satisfies via an advertised alias.
pub fn missing_required_param(specs: &[ToolSpec], tc: &ToolCall) -> bool {
    let Some(spec) = specs
        .iter()
        .find(|s| s.name == effective_tool_name(&tc.name))
    else {
        return false;
    };
    let Some(required) = spec.parameters.get("required").and_then(Value::as_array) else {
        return false;
    };
    let keys = tc.arguments.as_object();
    required
        .iter()
        .filter_map(Value::as_str)
        .any(|key| !required_key_satisfied(spec, keys, key))
}

/// Whether a tool call counts toward the identical-refusal circuit breaker.
pub fn refused_before_the_model_could_act(
    tc: &ToolCall,
    param_error: Option<&String>,
    result: &ToolResult,
    specs: &[ToolSpec],
    turn_cancelled: bool,
    denied: bool,
    ran: bool,
) -> bool {
    if param_error.is_some() {
        return true;
    }
    !turn_cancelled && !denied && !ran && result.is_error && missing_required_param(specs, tc)
}

/// Error message emitted on `auto_retry_end` when a retried turn is cut off by
/// the provider's output cap (`FinishReason::Length`, ADR 0108).
pub const TRUNCATED_RETRY_CLOSE_ERROR: &str =
    "the retried turn was truncated by the provider's output cap \
     (finish_reason `length`) — terminal, not retried";

/// Error message used when the model returns neither text nor any tool call.
pub const EMPTY_TURN_ERROR: &str = "the model returned an empty reply with no tool call";

/// Build the user [`ChatMessage`] for a prompt turn: `MessageContent::Text`
/// when `images` is empty, otherwise `MessageContent::Blocks` with non-empty
/// text first followed by the image blocks.
pub fn user_turn_message(text: &str, images: &[ImageRef]) -> ChatMessage {
    let content = if images.is_empty() {
        MessageContent::Text(text.to_string())
    } else {
        let mut blocks: Vec<ContentBlock> = Vec::new();
        if !text.is_empty() {
            blocks.push(ContentBlock::Text {
                text: text.to_string(),
            });
        }
        for image in images {
            blocks.push(ContentBlock::Image {
                image: image.clone(),
            });
        }
        MessageContent::Blocks(blocks)
    };
    ChatMessage {
        role: ChatRole::User,
        content,
        tool_call_id: None,
        tool_calls: None,
    }
}

/// Replace the leading non-summary `System` message in `messages` with `text`.
///
/// Returns `true` if the message changed (callers should re-estimate context
/// and persist seq 0), or `false` if the transcript has no replaceable leading
/// system prompt (empty, non-system head, or compaction summary at index 0) or
/// already carries the identical text.
pub fn replace_leading_system_message(messages: &mut [ChatMessage], text: String) -> bool {
    let replaceable_head = matches!(messages.first(), Some(m)
        if matches!(m.role, ChatRole::System) && !compact::is_compaction_summary(m));
    let unchanged = match messages.first() {
        Some(ChatMessage {
            role: ChatRole::System,
            content: MessageContent::Text(existing),
            ..
        }) if replaceable_head => existing == &text,
        _ => false,
    };
    if unchanged {
        return false;
    }
    match messages.first_mut() {
        Some(m) if matches!(m.role, ChatRole::System) && !compact::is_compaction_summary(m) => {
            m.content = MessageContent::Text(text);
            true
        }
        _ => false,
    }
}

/// Whether an overflow compaction skipped shrinking the transcript (the only
/// compaction outcome that must terminate the turn rather than continue).
pub fn overflow_compaction_skipped(reason: CompactionReason, ran: CompactionRan) -> bool {
    reason == CompactionReason::Overflow && ran == CompactionRan::Skipped
}

/// Pure settlement plan produced from a [`compact::CompactionOutcome`].
#[derive(Debug)]
pub struct CompactionEndPlan {
    pub ran: CompactionRan,
    pub context_tokens: Option<u64>,
    pub cost: Option<f64>,
    pub event: RpcEvent,
}

/// Derive the compaction-end event and side-effect values for a completed
/// [`compact::run_compaction`] pass.
pub fn plan_compaction_end(
    reason: CompactionReason,
    will_retry: bool,
    outcome: compact::CompactionOutcome,
) -> CompactionEndPlan {
    let overflow = reason == CompactionReason::Overflow;
    let (ran, context_tokens, cost, result, aborted, error_message) = match outcome {
        compact::CompactionOutcome::Skipped => (
            CompactionRan::Skipped,
            None,
            None,
            None,
            false,
            overflow.then(|| {
                "Context overflow: not enough older context to compact — try a larger-context model."
                    .to_string()
            }),
        ),
        compact::CompactionOutcome::SkippedWithCost { cost } => (
            CompactionRan::Skipped,
            None,
            Some(cost),
            None,
            false,
            overflow.then(|| {
                "Context overflow: not enough older context to compact — try a larger-context model."
                    .to_string()
            }),
        ),
        compact::CompactionOutcome::Compacted {
            context_tokens,
            summary,
            cost,
        } => (
            CompactionRan::Compacted,
            Some(context_tokens),
            cost,
            Some(json!({ "summary": summary })),
            false,
            None,
        ),
        compact::CompactionOutcome::Failed { error } => (
            CompactionRan::Failed,
            None,
            None,
            None,
            true,
            Some(if overflow {
                format!(
                    "Context overflow: the summary call failed ({error}) — the transcript was left unchanged."
                )
            } else {
                error
            }),
        ),
    };
    let will_retry = will_retry && !overflow_compaction_skipped(reason, ran);
    CompactionEndPlan {
        ran,
        context_tokens,
        cost,
        event: RpcEvent::compaction_end {
            reason,
            result,
            aborted,
            will_retry,
            error_message,
        },
    }
}

/// Fabricate a retryable error only when the stream ended with
/// `FinishReason::Error` and carried no explicit `ProviderEvent::Error`.
pub fn finalize_stream_error(
    mid_stream_error: Option<ProviderError>,
    finish: Option<FinishReason>,
) -> Option<ProviderError> {
    if mid_stream_error.is_none() && finish == Some(FinishReason::Error) {
        Some(ProviderError::Retryable(
            "the model stream ended without a finish_reason".to_string(),
        ))
    } else {
        mid_stream_error
    }
}

/// Build the two outbound frames announcing a streamed tool call
/// (`toolcall_end` + `tool_execution_start`).
///
/// The `toolcall_end` payload uses an explicit 3-key whitelist
/// (`id`, `name`, `arguments`) so `ToolCall::defect` never leaks onto the
/// display wire (issue #193).
pub fn tool_call_announced_events(tc: &ToolCall, usage: Value) -> [RpcEvent; 2] {
    let display_tc = normalized_for_display(tc);
    [
        RpcEvent::message_update {
            usage,
            assistant_message_event: json!({
                "type": "toolcall_end",
                "toolCall": {
                    "id": &display_tc.id,
                    "name": &display_tc.name,
                    "arguments": &display_tc.arguments,
                },
            }),
        },
        RpcEvent::tool_execution_start {
            tool_call_id: tc.id.clone(),
            tool_name: tc.name.clone(),
            args: display_tc.arguments,
        },
    ]
}

/// Pure decision for handling a mid-stream [`ProviderError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MidStreamErrorAction {
    Retry { error_message: String },
    RecoverOverflow { retract_message: bool },
    Fail,
}

/// Classify a mid-stream error into retry, single-shot overflow compaction, or
/// terminal failure.
pub fn classify_mid_stream_error(
    err: &ProviderError,
    overflow_recovered: bool,
    has_partial_output: bool,
) -> MidStreamErrorAction {
    match err {
        ProviderError::Retryable(_) => MidStreamErrorAction::Retry {
            error_message: err.to_string(),
        },
        ProviderError::ContextOverflow(_) if !overflow_recovered => {
            MidStreamErrorAction::RecoverOverflow {
                retract_message: has_partial_output,
            }
        }
        _ => MidStreamErrorAction::Fail,
    }
}

/// Pure settlement plan for a `FinishReason::Length` truncated turn (ADR 0108).
#[derive(Debug)]
pub struct TruncatedTurnPlan {
    pub assistant_message: Option<ChatMessage>,
    pub events: Vec<RpcEvent>,
}

/// Plan the assistant message (with `tool_calls: None`) and ADR 0108 event
/// sequence (`message_end` if text non-empty → `auto_retry_end { success: false }`
/// if a retry report was pending → `turn_truncated`).
pub fn plan_truncated_turn(
    acc: &TurnAccumulator,
    retired_retry_attempt: Option<u64>,
) -> TruncatedTurnPlan {
    let mut events = Vec::with_capacity(3);
    let assistant_message = if !acc.text.is_empty() {
        events.push(RpcEvent::message_end {
            message: acc.assistant_message_value(),
        });
        Some(ChatMessage {
            role: ChatRole::Assistant,
            content: MessageContent::Text(acc.text.clone()),
            tool_call_id: None,
            tool_calls: None,
        })
    } else {
        None
    };
    if let Some(attempt) = retired_retry_attempt {
        events.push(RpcEvent::auto_retry_end {
            success: false,
            attempt,
            final_error: Some(TRUNCATED_RETRY_CLOSE_ERROR.to_string()),
        });
    }
    events.push(RpcEvent::turn_truncated);
    TruncatedTurnPlan {
        assistant_message,
        events,
    }
}

/// Pure decision produced when evaluating an abandoned attempt against the
/// shared [`RetryPolicy`] budget.
#[derive(Debug)]
pub enum RetryAttemptDecision {
    Retry {
        delay: Duration,
        start_event: RpcEvent,
        retract_message: bool,
    },
    Exhausted {
        events: [RpcEvent; 2],
    },
}

/// Consume the next retry budget slot (if any) and return the events + sleep
/// delay for retrying or settling as exhausted.
pub fn plan_retry_attempt(
    retry: &mut RetryPolicy,
    error_message: &str,
    has_partial_output: bool,
) -> RetryAttemptDecision {
    if let Some(delay) = retry.next_retry_delay() {
        RetryAttemptDecision::Retry {
            delay,
            start_event: RpcEvent::auto_retry_start {
                attempt: retry.attempt(),
                max_attempts: retry.max_attempts(),
                delay_ms: delay.as_millis() as u64,
                error_message: error_message.to_string(),
            },
            retract_message: has_partial_output,
        }
    } else {
        RetryAttemptDecision::Exhausted {
            events: [
                RpcEvent::auto_retry_end {
                    success: false,
                    attempt: retry.attempt(),
                    final_error: Some(error_message.to_string()),
                },
                RpcEvent::turn_failed,
            ],
        }
    }
}

/// Build `tool_execution_end` close events for announced tool calls abandoned
/// before dispatch (issue #11).
pub fn abandoned_tool_close_events(announced: &[ToolCall]) -> Vec<RpcEvent> {
    announced
        .iter()
        .map(|tc| {
            let result = abandoned_tool_result();
            let result_value = serde_json::to_value(&result).unwrap_or(Value::Null);
            RpcEvent::tool_execution_end {
                tool_call_id: tc.id.clone(),
                tool_name: tc.name.clone(),
                result: result_value,
                is_error: true,
            }
        })
        .collect()
}

/// Build the full abandoned-turn settle sequence: close announced tool calls,
/// then `turn_end`, then `agent_settled`.
pub fn abandoned_settle_events(tool_results: Vec<Value>, announced: &[ToolCall]) -> Vec<RpcEvent> {
    let mut events = abandoned_tool_close_events(announced);
    events.push(RpcEvent::turn_end {
        message: Value::Null,
        tool_results,
    });
    events.push(RpcEvent::agent_settled);
    events
}

/// Advance or reset the consecutive identical-refusal run counter.
pub fn next_refusal_run_count(
    previous_signature: Option<&str>,
    current_signature: Option<&str>,
    current_runs: u32,
) -> u32 {
    if current_signature.is_some() && current_signature == previous_signature {
        current_runs + 1
    } else {
        0
    }
}

#[cfg(test)]
#[path = "tests/turn_primitives.rs"]
mod tests;
