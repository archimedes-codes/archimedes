use super::AgentLoop;
use archimedes_codes_harness_core::events::{CompactionReason, RpcEvent};
use archimedes_codes_harness_core::harness::catalog::Model;
use archimedes_codes_harness_core::harness::compact;
use archimedes_codes_harness_core::harness::turn_primitives::{plan_compaction_end, CompactionRan};
use tokio_util::sync::CancellationToken;

impl AgentLoop {
    /// Patch only the automatic threshold, preserving the running compaction
    /// policy and the provider usage anchor. `None` restores the 32k default.
    pub fn apply_compaction_threshold_update(&mut self, threshold_tokens: Option<u32>) {
        let threshold_tokens = Some(threshold_tokens.unwrap_or(
            archimedes_codes_harness_core::catalog::DEFAULT_AUTO_COMPACT_HEADROOM_TOKENS,
        ));
        self.catalog.compaction.threshold_tokens = threshold_tokens;
        self.compactor.set_threshold_tokens(threshold_tokens);
    }
    /// The compaction (the `compact.rs` orchestration — the OLDER messages
    /// summarized and replaced by the summary, the transcript REWRITTEN) +
    /// the `compaction_start` / `compaction_end` `RpcEvent` emission (which
    /// needs the loop's `normalize` / display-persistence pipeline), the
    /// post-compaction `context_usage_update` frame, and the summary call's
    /// own `cost_update` frame (issue #106 — the summariser's provider figure
    /// goes through `emit_cost_update`, so a priced summary call reaches the
    /// cost channel like any other priced call, and a `None` emits nothing).
    ///
    /// `reason` is the TRIGGER ([`CompactionReason`] — `Manual` for `/compact`,
    /// `Threshold` for the context-pressure check, `Overflow` for a provider
    /// context-overflow recovery; the wire spellings `"manual"` / `"threshold"`
    /// / `"overflow"` are the enum's serde contract) — it rides both events and
    /// the renderer's `compaction_update` state frame. `will_retry` is the
    /// event's "the turn continues on the other side of this compaction" flag.
    /// `instructions` are the user's extra summary instructions
    /// (`/compact <args>`); the automatic paths (threshold / overflow) pass
    /// `None`.
    ///
    /// Returns [`CompactionRan`] — the three-way outcome, because a caller
    /// recovering from an overflow must NOT read "shrunk nothing" as one fact:
    /// `Skipped` means the kept tail alone is over the window (a second request
    /// is doomed), `Failed` means the SUMMARY call errored (which says nothing
    /// about the turn's own request, so the turn is re-issued).
    ///
    /// For [`CompactionReason::Overflow`] the SAME `compaction_end` also carries
    /// an ACTIONABLE `error_message` when the transcript did not shrink (ADR
    /// 0045): the one event the user sees must say what to do (a larger window,
    /// or that the summary call failed and the transcript is unchanged). It is
    /// composed HERE rather than by the caller because this is the only place
    /// that emits `compaction_end` — a second one would double the transcript
    /// line and the state frame.
    ///
    /// `will_retry` is reconciled with the outcome HERE for the same reason: it
    /// is a promise about what the loop does next, and the only party that
    /// knows both halves is this function. An overflow recovery that lands on
    /// `Skipped` settles the turn, so it must not promise a retry.
    pub(super) async fn run_compaction(
        &mut self,
        reason: CompactionReason,
        will_retry: bool,
        instructions: Option<String>,
        turn: &CancellationToken,
    ) -> CompactionRan {
        self.run_compaction_with_automatic_flag(reason, will_retry, instructions, turn, false)
            .await
    }

    pub(super) async fn run_compaction_with_automatic_flag(
        &mut self,
        reason: CompactionReason,
        will_retry: bool,
        instructions: Option<String>,
        turn: &CancellationToken,
        automatic_threshold_crossed: bool,
    ) -> CompactionRan {
        self.emit(RpcEvent::compaction_start { reason });
        // The keep-recent budget comes from the COMPACTOR (its config copy +
        // THIS model's window), not from `catalog.compaction` directly: the
        // catalog budget is catalog-wide while the window is per-model, and an
        // uncapped budget can cover the whole transcript of a small-window
        // model — a compaction that shrinks nothing (see `keep_budget`).
        // Computed BEFORE the ctx: `keep_budget(&self)` must not overlap the
        // `compactor: &mut self.compactor` borrow.
        let keep_recent_tokens = self.compactor.keep_budget();
        let mut ctx = compact::CompactionCtx {
            session_id: &self.session_id,
            model: &self.model,
            provider: &*self.provider,
            store: &self.store,
            keep_recent_tokens,
            instructions,
            compactor: &mut self.compactor,
        };
        let outcome = compact::run_compaction_for_reason(
            &mut ctx,
            &mut self.messages,
            turn,
            reason,
            automatic_threshold_crossed,
        )
        .await;
        let plan = plan_compaction_end(reason, will_retry, outcome);
        if let Some(context_tokens) = plan.context_tokens {
            self.last_context_tokens = context_tokens;
            self.emit_context_usage();
        }
        self.emit_cost_update(plan.cost);
        self.emit(plan.event);
        plan.ran
    }
}

/// A control command to the loop (the `control_queue` item).
#[derive(Debug, Clone)]
pub enum ControlCmd {
    /// Switch the model (the `Compactor` is rebuilt — the context window
    /// is per-model).
    SetModel(Model),
    /// Set the thinking level (`None` = the model's default).
    SetThinkingLevel(Option<String>),
    /// Compact NOW (the `/compact` Composer command — ADR 0044).
    Compact { instructions: Option<String> },
    /// Replace the loop's packaged desktop config. `None` means leave that
    /// field alone.
    ConfigUpdate {
        file_policy: Option<archimedes_codes_harness_coding::policy::FilePolicy>,
        web: Option<archimedes_codes_harness_web::config::WebSettings>,
        agent_overrides: Option<
            std::collections::HashMap<
                String,
                archimedes_codes_harness_core::config_types::AgentOverrideFields,
            >,
        >,
        enabled_tools: Option<Vec<String>>,
        system_prompt: Option<String>,
    },
    /// Update only the automatic compaction threshold; `None` selects the
    /// 32k default without resetting the other compaction settings.
    CompactionUpdate { threshold_tokens: Option<u32> },
}

pub(crate) fn thinking_command(
    thinking: Option<String>,
    clear_thinking: bool,
) -> Option<ControlCmd> {
    if clear_thinking {
        Some(ControlCmd::SetThinkingLevel(None))
    } else {
        thinking.map(|l| ControlCmd::SetThinkingLevel(Some(l)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thinking_command_maps_clear_and_level_and_leave() {
        assert!(matches!(
            thinking_command(None, true),
            Some(ControlCmd::SetThinkingLevel(None))
        ));
        assert!(matches!(
            thinking_command(Some("high".into()), true),
            Some(ControlCmd::SetThinkingLevel(None))
        ));
        assert!(matches!(
            thinking_command(Some("high".into()), false),
            Some(ControlCmd::SetThinkingLevel(Some(ref l))) if l == "high"
        ));
        assert!(thinking_command(None, false).is_none());
    }
}
