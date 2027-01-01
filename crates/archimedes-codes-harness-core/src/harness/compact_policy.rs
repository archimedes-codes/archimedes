//! The provider-aware summary output policy (context-controls Task 2).
//!
//! ADR 0047 fixed the summary's output cap at `min(floor(0.8 × reserve),
//! 8_192)` — a number the `Model` never looked at. Reasoning-enabled models
//! share that budget between reasoning and the answer, so the summary regularly
//! came back `FinishReason::Length` and compaction failed (ADR 0077 measured a
//! 39% failure rate with that cap). This module derives the summary request's
//! output policy from the MODEL's advertised limits instead:
//!
//! - **Known advertised limit** (`Model.max_output_tokens`): the wire
//!   `max_tokens` is `min(advertised, context_window)` — fitted to what the
//!   window can actually carry — and that fitted value is the input reserve.
//! - **Unknown limit**: `max_tokens` is OMITTED (never a fabricated default),
//!   and 32_768 is reserved for INPUT FITTING only — it is not a wire cap.
//! - **Reasoning**: the least supported advertised level, case-insensitively,
//!   in the preference order `off, none, minimal, low, medium, high, xhigh,
//!   max` (returning the model's spelling); omitted when no recognized level
//!   is advertised. Anthropic summary requests omit the override entirely —
//!   the adapter adds its own thinking budget to `max_tokens`.
//!
//! The policy is computed ONCE per compaction (`run_compaction`) from the
//! current `Model` and the compactor's public config; `Compactor::new` and
//! `ModelCatalog` are unchanged.

use crate::events::CompactionReason;
use crate::harness::catalog::{CompactionConfig, Model, DEFAULT_AUTO_COMPACT_HEADROOM_TOKENS};
use crate::harness::compact::Compactor;
use crate::harness::wire::WireApi;

/// The summary request's output policy, derived from the model's advertised
/// limits (context-controls Task 2; amends ADR 0047's fixed output cap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryOutputPolicy {
    /// The wire `max_tokens` for the summary request. `Some(fitted)` when the
    /// model advertises an output limit (fitted to `min(advertised,
    /// context_window)`); `None` when the limit is unknown — the field is then
    /// omitted from the request, never replaced by a fabricated default.
    pub wire_max_tokens: Option<u32>,
    /// The reserve the summary INPUT budget is fitted against. With a known
    /// limit this is the fitted `wire_max_tokens`; with an unknown limit it is
    /// 32_768 — an input-fitting reserve only, never a wire cap.
    pub input_reserve_tokens: u32,
    /// The `reasoning_effort` for the summary request: the least supported
    /// advertised level (the model's own spelling). `None` when no recognized
    /// level is advertised, and always `None` on the AnthropicMessages wire
    /// (the adapter applies its own thinking-budget arithmetic).
    pub reasoning_effort: Option<String>,
}

/// Compute the effective compaction reserve for a model: the larger of the
/// configured `reserve_tokens` and half of the model's advertised
/// `max_output_tokens` (fitted to `context_window` so a huge output limit on a
/// small window never consumes more than half the window).
pub fn effective_compact_reserve(
    context_window: u32,
    reserve_tokens: u32,
    max_output_tokens: Option<u32>,
) -> u32 {
    let output_reserve = max_output_tokens
        .map(|m| m.min(context_window) / 2)
        .unwrap_or(0);
    reserve_tokens.max(output_reserve)
}

/// Compute the automatic compaction threshold for a model's context window:
/// `context_window - max(reserve_tokens, min(max_output_tokens, context_window) / 2)`.
///
/// Scales cleanly across every window size (128k, 200k, 1M+) without a fixed
/// ceiling that throws away large context windows.
pub fn auto_compact_threshold(
    context_window: u32,
    reserve_tokens: u32,
    max_output_tokens: Option<u32>,
) -> u64 {
    let reserve = effective_compact_reserve(context_window, reserve_tokens, max_output_tokens);
    u64::from(context_window).saturating_sub(u64::from(reserve))
}

/// The minimum post-compaction target, in tokens. A configured headroom that
/// would leave less than this is clamped so the target stays viable: a target
/// of 0 saturates the summary output cap to 0 and the mandatory-message check
/// always skips, so automatic compaction would never make progress. 100 tokens
/// still allows a positive output cap (target/4 = 25) and a positive input
/// budget on any realistic window.
pub const MIN_AUTO_COMPACT_TARGET_TOKENS: u32 = 100;

/// Clamp a configured headroom so the post-compaction target
/// (`context_window - headroom`) stays viable. A headroom that meets or
/// exceeds the window saturates the target to 0, which cannot hold a summary
/// plus retained tail; the clamp keeps at least `MIN_AUTO_COMPACT_TARGET_TOKENS`
/// (or half the window for tiny windows, so the target is never the whole
/// window and the trigger is never "always due").
pub fn clamp_auto_compact_headroom(context_window: u32, headroom: u32) -> u32 {
    let min_target = MIN_AUTO_COMPACT_TARGET_TOKENS
        .min(context_window / 2)
        .max(1);
    let max_headroom = context_window.saturating_sub(min_target);
    headroom.min(max_headroom)
}

/// The absolute context size at which automatic compaction is due.
/// `threshold_tokens` is tokens of HEADROOM remaining, not an absolute size.
/// `None` selects the shared 32k default; equality at that headroom is due.
/// The headroom is clamped so the target never saturates to 0 (see
/// [`clamp_auto_compact_headroom`]).
pub fn auto_compact_threshold_with_override(
    context_window: u32,
    threshold_tokens: Option<u32>,
) -> u64 {
    let headroom = threshold_tokens.unwrap_or(DEFAULT_AUTO_COMPACT_HEADROOM_TOKENS);
    let effective = clamp_auto_compact_headroom(context_window, headroom);
    u64::from(context_window).saturating_sub(u64::from(effective))
}

/// Whether an automatic threshold crossing should use the custom summary policy.
///
/// A manually/forced `Threshold` trigger is not an automatic crossing: it keeps
/// the original policy even when a headroom is configured. The automatic path
/// passes `automatic_threshold_crossed = true` only after `should_compact()`.
pub fn should_use_custom_threshold_policy(
    reason: CompactionReason,
    automatic_threshold_crossed: bool,
) -> bool {
    reason == CompactionReason::Threshold && automatic_threshold_crossed
}

impl Compactor {
    /// Construct a `Compactor` seeded with both the model's `context_window`
    /// and its advertised `max_output_tokens`.
    pub fn for_model(config: CompactionConfig, model: &Model) -> Self {
        let mut compactor = Self::new(config, model.context_window);
        compactor.max_output_tokens = model.max_output_tokens;
        compactor
    }

    pub(crate) fn should_auto_compact(&self) -> bool {
        self.config().enabled
            && self.context_tokens() > 0
            && self.context_tokens()
                >= auto_compact_threshold_with_override(
                    self.context_window,
                    self.config().threshold_tokens,
                )
    }
}

/// Base system prompt for context compaction summaries.
///
/// Explicitly tells reasoning models that thinking tokens are not carried into
/// the compacted history, guards against the four post-compaction drift modes
/// (redoing finished work, abandoning working approaches, re-reading files,
/// re-deriving settled facts), and asks for concrete verbatim values inside a
/// structured handoff outline.
pub const SUMMARY_SYSTEM_BASE: &str = "\
Summarize the conversation above into a handoff brief for the agent that continues this work.\n\
\n\
This is a single completion with no tools and no follow-up turn. Do not attempt to inspect a file or run a command; summarize what the transcript already shows. Respond with the summary only -- thinking is not passed on and does not count as the summary.\n\
\n\
Once you answer, the older trajectory above is deleted from the next agent's context. Your summary is the only thing it sees for that history. Without a precise handoff it reliably drifts: it redoes finished work, abandons an approach that was already working, re-reads files already understood, and re-derives facts already established. Write specifically to prevent that.\n\
\n\
- Preserve exact values verbatim: file paths, symbol names, commands, numbers, thresholds, and error text. Never replace a concrete value with prose.\n\
- Record anything verified as done, naming the command or output that proved it, so it is not undone.\n\
- Record failed approaches with the specific reason they failed so they are not retried.\n\
- Enumerate every open goal, not just the most recent -- dropping an earlier unfinished request is the most common failure.\n\
- State the single most important immediate next step explicitly.\n\
\n\
Use these sections, omitting any that are genuinely empty:\n\
## Goals\n\
## Constraints and Success Criteria\n\
## Done and Working -- Do Not Redo\n\
## Tried and Rejected -- Do Not Retry\n\
## Findings (exact values)\n\
## Files and State\n\
## Current Hypothesis and Immediate Next Step\n\
## Other Next Steps";

/// The input-fitting reserve used when the model advertises no output limit.
/// NOT a wire cap: `wire_max_tokens` stays `None` in that case.
pub const UNKNOWN_OUTPUT_LIMIT_INPUT_RESERVE: u32 = 32_768;

/// The reasoning-level preference order (least reasoning first), matched
/// case-insensitively against the model's advertised `thinking_levels`.
const REASONING_PREFERENCE: [&str; 8] = [
    "off", "none", "minimal", "low", "medium", "high", "xhigh", "max",
];

/// The least supported reasoning level the model advertises, in the approved
/// preference order (`off` before `none` before `minimal` … `max`), matched
/// case-insensitively. Returns the MODEL'S OWN spelling of the level, or
/// `None` when no advertised level is recognized.
pub fn least_summary_reasoning(model: &Model) -> Option<String> {
    REASONING_PREFERENCE.iter().find_map(|preferred| {
        model
            .thinking_levels
            .iter()
            .find(|level| level.eq_ignore_ascii_case(preferred))
            .cloned()
    })
}

/// Derive the summary output policy from the model's advertised limits.
///
/// - Known limit: `wire_max_tokens = Some(min(advertised, context_window))`
///   and `input_reserve_tokens` is that fitted value. If the window cannot
///   afford a positive summary the fitted value saturates to 0 — the caller
///   preserves the existing `Skipped` path rather than sending a zero cap.
/// - Unknown limit: `wire_max_tokens = None`; `input_reserve_tokens =
///   32_768` for input fitting only.
///
/// `context_window` and `reserve_tokens` are the CALLER's explicit values
/// (`model.context_window` and `compactor.config().reserve_tokens`) — the
/// compactor's private fields are not read here.
pub fn summary_output_policy(
    model: &Model,
    context_window: u32,
    reserve_tokens: u32,
) -> SummaryOutputPolicy {
    let _ = reserve_tokens; // the reserve bounds the input side, not the wire cap
    let (wire_max_tokens, input_reserve_tokens) = match model.max_output_tokens {
        Some(advertised) => {
            let fitted = advertised.min(context_window);
            (Some(fitted), fitted)
        }
        None => (None, UNKNOWN_OUTPUT_LIMIT_INPUT_RESERVE),
    };
    // The AnthropicMessages adapter adds its own thinking budget to
    // `max_tokens`, so a summary `reasoning_effort` override would fight the
    // adapter's arithmetic; omit it there. Every other wire takes the least
    // supported advertised level (or nothing when none is recognized).
    let wire =
        WireApi::parse(model.api.as_deref().unwrap_or("openai-completions")).unwrap_or_default();
    let reasoning_effort = if wire == WireApi::AnthropicMessages {
        None
    } else {
        least_summary_reasoning(model)
    };
    SummaryOutputPolicy {
        wire_max_tokens,
        input_reserve_tokens,
        reasoning_effort,
    }
}

/// A bounded summary output cap for an automatic threshold crossing.
/// Ordinary automatic/manual/overflow modes keep [`summary_output_policy`].
pub const CUSTOM_THRESHOLD_SUMMARY_OUTPUT_CAP: u32 = 8_192;

/// Bound the summary output to a quarter of the absolute target (and the model's
/// advertised output/window), with a small positive cap for a tiny target.
pub fn custom_threshold_output_cap(
    max_output_tokens: Option<u32>,
    context_window: u32,
    threshold_tokens: u32,
) -> u32 {
    if threshold_tokens == 0 || context_window == 0 {
        return 0;
    }
    max_output_tokens
        .unwrap_or(CUSTOM_THRESHOLD_SUMMARY_OUTPUT_CAP)
        .min(CUSTOM_THRESHOLD_SUMMARY_OUTPUT_CAP)
        .min(context_window)
        .min((threshold_tokens / 4).max(1))
}

/// Summary policy for a custom automatic trigger. The provider's reasoning
/// preference is retained, but the full-window output reservation is replaced
/// by a bounded cap so the summary request can actually carry input.
pub fn custom_threshold_summary_policy(
    model: &Model,
    threshold_tokens: u32,
) -> SummaryOutputPolicy {
    let mut policy = summary_output_policy(model, model.context_window, 0);
    let output = custom_threshold_output_cap(
        model.max_output_tokens,
        model.context_window,
        threshold_tokens,
    );
    policy.wire_max_tokens = Some(output);
    policy.input_reserve_tokens = output;
    // A bounded summary must leave room for its answer. Providers advertise
    // only the levels they support, so when every advertised level is medium
    // or higher there is no lower reasoning preference to select; omitting the
    // override uses the provider's default instead of forcing an expensive
    // reasoning pass into the capped output. The ordinary automatic/manual
    // policy deliberately keeps its existing least-level selection.
    if policy.reasoning_effort.as_deref().is_some_and(|level| {
        matches!(
            level.to_ascii_lowercase().as_str(),
            "medium" | "high" | "xhigh" | "max"
        )
    }) {
        policy.reasoning_effort = None;
    }
    policy
}

/// Input and retained-tail allocation below an exact trigger. The output and
/// reserve headroom come out of the same trigger budget; the caller caps the
/// configured retained tail to this value as well.
pub fn custom_threshold_summary_input_budget(
    threshold_tokens: u32,
    reserve_tokens: u32,
    output_tokens: u32,
) -> u32 {
    let headroom = reserve_tokens.min(4_096).min(threshold_tokens / 4);
    threshold_tokens
        .saturating_sub(output_tokens)
        .saturating_sub(headroom)
}

/// Cap the retained tail without changing the Automatic/manual/overflow
/// [`Compactor::keep_budget`] calculation.
pub fn custom_threshold_retention_budget(
    configured_budget: u32,
    threshold_tokens: u32,
    reserve_tokens: u32,
    output_tokens: u32,
) -> u32 {
    configured_budget.min(custom_threshold_summary_input_budget(
        threshold_tokens,
        reserve_tokens,
        output_tokens,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    use tokio_util::sync::CancellationToken;

    use crate::harness::catalog::CompactionConfig;
    use crate::harness::compact::{
        run_compaction, summarize, CompactionCtx, CompactionOutcome, Compactor,
    };
    use crate::harness::provider::{
        ChatMessage, ChatRole, FinishReason, MessageContent, ModelOptions, ModelRequest, Provider,
        ProviderError, ProviderEvent,
    };
    use crate::harness::store::Store;
    use crate::test_support::MemoryStore;

    struct RequestRecordingProvider {
        calls: Arc<AtomicU32>,
        requests: Arc<Mutex<Vec<ModelRequest>>>,
    }

    #[async_trait::async_trait]
    impl Provider for RequestRecordingProvider {
        async fn complete(
            &self,
            req: &ModelRequest,
        ) -> Result<futures_util::stream::BoxStream<'static, ProviderEvent>, ProviderError>
        {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.requests.lock().unwrap().push(req.clone());
            Ok(Box::pin(futures_util::stream::iter(vec![
                ProviderEvent::TextDelta("summary".to_string()),
                ProviderEvent::Done(FinishReason::Stop),
            ])))
        }
    }

    fn message(text: &str) -> ChatMessage {
        ChatMessage {
            role: ChatRole::User,
            content: MessageContent::Text(text.to_string()),
            tool_call_id: None,
            tool_calls: None,
        }
    }

    async fn recorded_summary_options(model: &Model) -> ModelOptions {
        recorded_summary_options_with(model, false).await
    }

    async fn recorded_summary_options_with(model: &Model, direct: bool) -> ModelOptions {
        let calls = Arc::new(AtomicU32::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let provider = RequestRecordingProvider {
            calls: calls.clone(),
            requests: requests.clone(),
        };
        let store: Arc<dyn Store> = Arc::new(MemoryStore::new());
        let mut compactor = Compactor::new(CompactionConfig::default(), model.context_window);
        let reserve_tokens = compactor.config().reserve_tokens;
        let mut messages = vec![message("older"), message("recent")];
        let mut ctx = CompactionCtx {
            session_id: "s1",
            model,
            provider: &provider,
            store: &store,
            keep_recent_tokens: 1,
            instructions: None,
            compactor: &mut compactor,
        };
        if direct {
            let policy = summary_output_policy(model, model.context_window, reserve_tokens);
            summarize(
                &ctx,
                &[message("history")],
                0,
                policy,
                &CancellationToken::new(),
            )
            .await
            .expect("the private summary seam succeeds");
        } else {
            let outcome = run_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;
            assert!(matches!(outcome, CompactionOutcome::Compacted { .. }));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        requests[0].options.clone()
    }

    #[tokio::test]
    async fn the_summary_request_carries_the_fitted_output_policy() {
        let mut model = model_with(Some(4_096), 128_000, Some("openai-completions"), &[]);
        let options = recorded_summary_options(&model).await;
        assert_eq!(options.max_tokens, Some(4_096));

        model.context_window = 16_384;
        model.max_output_tokens = Some(64_000);
        let options = recorded_summary_options_with(&model, true).await;
        assert_eq!(options.max_tokens, Some(16_384));

        model.context_window = 128_000;
        model.max_output_tokens = None;
        let options = recorded_summary_options(&model).await;
        assert_eq!(options.max_tokens, None);
    }

    #[tokio::test]
    async fn the_summary_request_carries_the_least_reasoning_unless_anthropic() {
        let mut model = model_with(
            Some(8_192),
            128_000,
            Some("openai-completions"),
            &["high", "low"],
        );
        let options = recorded_summary_options(&model).await;
        assert_eq!(options.reasoning_effort.as_deref(), Some("low"));

        model.api = Some("anthropic-messages".to_string());
        let options = recorded_summary_options(&model).await;
        assert_eq!(options.reasoning_effort, None);
        assert_eq!(options.max_tokens, Some(8_192));

        model.api = Some("openai-completions".to_string());
        model.thinking_levels = vec!["aggressive".to_string()];
        let options = recorded_summary_options(&model).await;
        assert_eq!(options.reasoning_effort, None);
    }

    fn model_with(
        max_output_tokens: Option<u32>,
        context_window: u32,
        api: Option<&str>,
        thinking_levels: &[&str],
    ) -> Model {
        Model {
            id: "m".to_string(),
            provider: "fake".to_string(),
            base_url: "http://fake".to_string(),
            api_key: "k".to_string(),
            context_window,
            max_output_tokens,
            supports_tools: true,
            api: api.map(str::to_string),
            thinking_levels: thinking_levels.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    // ── known advertised limit ──────────────────────────────────────────

    #[test]
    fn a_known_limit_fits_the_wire_cap_to_the_window() {
        // advertised 8 192 under a 128k window: the fitted cap is the
        // advertised value itself.
        let m = model_with(Some(8_192), 128_000, Some("openai-completions"), &[]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(policy.wire_max_tokens, Some(8_192));
        assert_eq!(policy.input_reserve_tokens, 8_192);
    }

    #[test]
    fn a_known_limit_larger_than_the_window_is_fitted_down_to_the_window() {
        // advertised 64 000 over a 32 768 window: the summary may not ask for
        // more output than the window can carry, so the cap is the window.
        let m = model_with(Some(64_000), 32_768, Some("openai-completions"), &[]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(policy.wire_max_tokens, Some(32_768));
        assert_eq!(policy.input_reserve_tokens, 32_768);
    }

    #[test]
    fn a_window_smaller_than_the_advertised_limit_saturates_to_zero_not_a_wrap() {
        // advertised 0 (or a window of 0): the fitted cap is 0. The caller
        // keeps the `Skipped` path rather than sending a zero `max_tokens`.
        let m = model_with(Some(0), 128_000, Some("openai-completions"), &[]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(policy.wire_max_tokens, Some(0));
        assert_eq!(policy.input_reserve_tokens, 0);
    }

    // ── unknown limit ───────────────────────────────────────────────────

    #[test]
    fn an_unknown_limit_omits_the_wire_cap_and_reserves_for_input_fitting_only() {
        let m = model_with(None, 128_000, Some("openai-completions"), &[]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(
            policy.wire_max_tokens, None,
            "an unknown limit omits max_tokens — never a fabricated default"
        );
        assert_eq!(
            policy.input_reserve_tokens, 32_768,
            "the 32_768 reserve is for input fitting only"
        );
    }

    // ── reasoning preference ────────────────────────────────────────────

    #[test]
    fn the_least_supported_advertised_level_wins_regardless_of_advertisement_order() {
        let m = model_with(
            Some(8_192),
            128_000,
            Some("openai-completions"),
            &["high", "low", "medium"],
        );
        assert_eq!(least_summary_reasoning(&m).as_deref(), Some("low"));
    }

    #[test]
    fn off_beats_every_other_advertised_level() {
        let m = model_with(
            Some(8_192),
            128_000,
            Some("openai-completions"),
            &["max", "high", "off"],
        );
        assert_eq!(least_summary_reasoning(&m).as_deref(), Some("off"));
    }

    #[test]
    fn matching_is_case_insensitive_and_returns_the_models_spelling() {
        let m = model_with(
            Some(8_192),
            128_000,
            Some("openai-responses"),
            &["LOW", "Medium"],
        );
        assert_eq!(
            least_summary_reasoning(&m).as_deref(),
            Some("LOW"),
            "the model's own spelling is returned, not the preference's"
        );
    }

    #[test]
    fn xhigh_and_max_are_recognized_after_high() {
        let m = model_with(
            Some(8_192),
            128_000,
            Some("openai-completions"),
            &["max", "xhigh"],
        );
        assert_eq!(least_summary_reasoning(&m).as_deref(), Some("xhigh"));
        let m = model_with(Some(8_192), 128_000, Some("openai-completions"), &["max"]);
        assert_eq!(least_summary_reasoning(&m).as_deref(), Some("max"));
    }

    #[test]
    fn an_unrecognized_vocabulary_omits_the_reasoning_override() {
        let m = model_with(
            Some(8_192),
            128_000,
            Some("openai-completions"),
            &["aggressive", "thinking"],
        );
        assert_eq!(
            least_summary_reasoning(&m),
            None,
            "no recognized advertised level means no reasoning_effort"
        );
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(policy.reasoning_effort, None);
    }

    #[test]
    fn no_advertised_levels_omit_the_reasoning_override() {
        let m = model_with(Some(8_192), 128_000, Some("openai-completions"), &[]);
        assert_eq!(least_summary_reasoning(&m), None);
    }

    // ── Anthropic omission ──────────────────────────────────────────────

    #[test]
    fn the_anthropic_wire_omits_the_reasoning_override_even_when_levels_are_advertised() {
        let m = model_with(
            Some(8_192),
            128_000,
            Some("anthropic-messages"),
            &["low", "high"],
        );
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(
            policy.reasoning_effort, None,
            "the Anthropic adapter adds its own thinking budget to max_tokens"
        );
        // …but the wire cap is still the fitted policy value.
        assert_eq!(policy.wire_max_tokens, Some(8_192));
    }

    #[test]
    fn a_missing_or_unknown_api_defaults_to_a_non_anthropic_wire() {
        let m = model_with(Some(8_192), 128_000, None, &["low"]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(
            policy.reasoning_effort.as_deref(),
            Some("low"),
            "None api parses as the default openai-completions wire"
        );
        let m = model_with(Some(8_192), 128_000, Some("google-generative-ai"), &["low"]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(
            policy.reasoning_effort.as_deref(),
            Some("low"),
            "an unparseable api also defaults to a non-Anthropic wire"
        );
    }

    #[test]
    fn the_litellm_discovery_wire_takes_the_least_supported_level() {
        let m = model_with(Some(8_192), 128_000, Some("litellm"), &["none", "high"]);
        let policy = summary_output_policy(&m, m.context_window, 16_384);
        assert_eq!(policy.reasoning_effort.as_deref(), Some("none"));
    }

    /// A zero advertised output limit cannot afford a positive summary even
    /// when the context window is large. The compaction must keep the existing
    /// `Skipped` path: no provider request and no transcript rewrite.
    #[tokio::test]
    async fn a_zero_output_limit_skips_without_a_request_or_transcript_rewrite() {
        let calls = Arc::new(AtomicU32::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let provider = RequestRecordingProvider {
            calls: calls.clone(),
            requests,
        };
        let store: Arc<MemoryStore> = Arc::new(MemoryStore::new());
        let store_trait: Arc<dyn Store> = store.clone();
        let model = model_with(Some(0), 128_000, Some("openai-completions"), &[]);
        let mut compactor = Compactor::new(CompactionConfig::default(), model.context_window);
        let mut messages = vec![message("one"), message("two")];
        let before = messages.clone();
        let store_rows = messages
            .iter()
            .enumerate()
            .map(|(seq, message)| {
                (
                    seq as u64,
                    "user".to_string(),
                    serde_json::to_string(message).unwrap(),
                )
            })
            .collect::<Vec<_>>();
        store.replace_messages("s1", &store_rows).unwrap();
        let before_rows = store.transcript("s1");
        let mut ctx = CompactionCtx {
            session_id: "s1",
            model: &model,
            provider: &provider,
            store: &store_trait,
            keep_recent_tokens: 0,
            instructions: None,
            compactor: &mut compactor,
        };

        let outcome = run_compaction(&mut ctx, &mut messages, &CancellationToken::new()).await;

        assert!(matches!(outcome, CompactionOutcome::Skipped));
        assert_eq!(calls.load(Ordering::SeqCst), 0, "no summary request");
        assert_eq!(messages, before, "the in-memory transcript is unchanged");
        assert_eq!(
            store.transcript("s1"),
            before_rows,
            "the store was not rewritten"
        );
    }

    #[test]
    fn auto_compact_threshold_scales_with_window_and_half_max_output() {
        // Unknown or small max_output: falls back to config.reserve_tokens.
        assert_eq!(auto_compact_threshold(128_000, 16_384, None), 111_616);
        assert_eq!(
            auto_compact_threshold(128_000, 16_384, Some(8_192)),
            111_616
        );

        // 200k window with 64k max_output -> reserves 32k (1/2 max_output) -> 168k.
        assert_eq!(
            auto_compact_threshold(200_000, 16_384, Some(64_000)),
            168_000
        );

        // 1M window with 65,536 max_output -> reserves 32,768 -> 1,015,808 (no 256k cap!).
        assert_eq!(
            auto_compact_threshold(1_048_576, 16_384, Some(65_536)),
            1_015_808
        );

        // 1M window with 256k max_output (Mistral 5) -> reserves 128k -> 920,576.
        assert_eq!(
            auto_compact_threshold(1_048_576, 16_384, Some(256_000)),
            920_576
        );

        // Advertised max_output larger than window is fitted before halving.
        assert_eq!(auto_compact_threshold(32_000, 4_000, Some(128_000)), 16_000);

        // Reserve larger than window saturates cleanly at 0.
        assert_eq!(auto_compact_threshold(1_000, 2_000, None), 0);
    }

    #[test]
    fn compactor_for_model_compacts_a_1m_window_at_32k_headroom() {
        let model = model_with(Some(65_536), 1_048_576, Some("openai-completions"), &[]);
        let mut c = Compactor::for_model(CompactionConfig::default(), &model);

        c.record_usage(
            &crate::harness::provider::Usage {
                input_tokens: 300_000,
                output_tokens: 2_000,
            },
            &[],
        );
        assert!(
            !c.should_compact(),
            "302k tokens on a 1M window must not compact early"
        );

        c.record_usage(
            &crate::harness::provider::Usage {
                input_tokens: 1_016_576,
                output_tokens: 0,
            },
            &[],
        );
        assert!(
            c.should_compact(),
            "exactly 32k tokens of headroom must compact"
        );
    }

    #[test]
    fn summary_system_base_warns_about_thinking_and_anti_drift_sections() {
        assert!(SUMMARY_SYSTEM_BASE.contains("thinking is not passed on"));
        assert!(SUMMARY_SYSTEM_BASE.contains("## Done and Working -- Do Not Redo"));
        assert!(SUMMARY_SYSTEM_BASE.contains("## Tried and Rejected -- Do Not Retry"));
        assert!(SUMMARY_SYSTEM_BASE.contains("## Current Hypothesis and Immediate Next Step"));
    }
}

#[cfg(test)]
#[path = "tests/compact_policy_threshold_tests.rs"]
mod compact_policy_threshold_tests;

#[cfg(test)]
#[path = "tests/compact_threshold_compaction_tests.rs"]
mod compact_threshold_compaction_tests;
