---
status: accepted
date: 2026-10-14
superseded-by:
---

# The summary's input is bounded by the window, and the trim is recorded

`summarize` handed EVERY older message to the same model that had just refused the full prompt, so when the older history alone exceeded the window — routine after a switch to a smaller-window model — the summary request overflowed too, compaction reported `Failed`, and the turn ended with "not enough older context to compact". We decided to give the summary its own budget: an output cap (`⌊0.8 × reserve_tokens⌋`, clamped to 8 192, passed as `max_tokens`) and a window-relative input budget (`context_window − output cap − min(reserve_tokens, 4096)`), keeping only the NEWEST slice of the older set that fits. Compaction recovers the turn in one round trip and can no longer overflow on its own input.

The part that gets dropped is the oldest, and compaction destroys that text either way — so the loss is recorded rather than hidden: a harness-written count goes into the stored summary row (the model is told at generation time too, so it does not present a partial summary as complete), because the summary row is the only thing future turns read and a model's own count of what it never saw is not a fact.

## Considered Options

- **Map-reduce summarization** (chunk the older set, summarize each, fold the digests): better recall on huge histories, but several model calls inside one compaction, messier cancellation, and it would dilute ADR 0045's one-compact-and-retry-per-episode contract into one episode with N+1 calls. Rejected for cost and latency on a path that is trying to *save* a turn; it stays available later if trimmed detail proves it mattered.
- **Output cap only**: does not remove the ceiling, so rejected.

## Consequences

- A model whose window is smaller than `reserve_tokens` has no affordable summary input at all. Such a compaction stays `Skipped` with the actionable message — it is NOT forced, because a summary request that cannot fit would just cost a round trip. This is a real remaining limit, stated rather than papered over.
- The trim boundary may not start on a `tool` result: its `assistant.tool_calls` may have been trimmed, and an orphaned tool result is a request some providers reject. Those messages join the trimmed count.
- The 8 192 clamp stands in for a per-model maximum-output we do not model — `Model` carries `context_window` but no `max_tokens`.
- The budget is measured against what the summary call actually CARRIES, which includes each summarized tool call's serialized `arguments`. The context-count estimate (ADR 0028) must not be reused for it: that estimate is anchored by the provider's reported usage and charges a tool call a flat ~20 tokens on top, which is a rounding detail there and a hole here — a `write` call that is nearly free to the context count is one of the most expensive things on the wire, and it is exactly the call that drives compaction. `estimate_summary_payload` is the budget's estimator; `estimate_message_tokens` stays the context count's.
- One summary call per compaction is unchanged, so ADR 0045 is untouched.

---

## Amendment — 2026-12-21 (context-controls Task 2)

The output-cap formula above is SUPERSEDED. The fixed cap
(`min(floor(0.8 × reserve_tokens), 8 192)`) is replaced by a provider-aware
policy derived from the model's advertised limits:

- **Known advertised limit** (`Model.max_output_tokens`): the summary request's
  wire `max_tokens` is `min(advertised, context_window)` — fitted to what the
  window can actually carry — and that fitted value is the input reserve.
- **Unknown limit**: `max_tokens` is OMITTED from the request (never a
  fabricated default); 32 768 is reserved for INPUT FITTING only — it is not
  a wire cap. Here "omitted" refers to ModelOptions and to
  OpenAI-completions/Responses request construction; AnthropicMessages always
  sends its adapter ceiling (`ANTHROPIC_OUTPUT_CEILING_TOKENS`, 64 000) when
  the caller cap is `None`.
- **Reasoning**: on OpenAI-completions and OpenAI Responses summary requests,
  the least supported advertised level is requested (preference order
  `off, none, minimal, low, medium, high, xhigh, max`, matched
  case-insensitively, returning the model's spelling); omitted when no
  recognized level is advertised. On AnthropicMessages summary requests the
  override is omitted because the adapter adds its own thinking budget to
  `max_tokens` — a documented provider-specific limitation, not a guarantee
  that reasoning is disabled.

The input-budget formula becomes
`context_window − input_reserve_tokens − min(reserve_tokens, 4096)`, where
`input_reserve_tokens` is the fitted `wire_max_tokens` (known limit) or
32 768 (unknown limit). The trim-recorded behavior, the `Skipped` path when
no positive summary is possible, and the measurement against what the
summary call actually carries (`estimate_summary_payload`) are UNCHANGED.
`FinishReason::Length` remains a retryable failure; partial summaries are
never persisted.

Implementation: `crates/archimedes-codes-harness-core/src/harness/compact_policy.rs`
(`SummaryOutputPolicy`, `summary_output_policy`, `least_summary_reasoning`),
wired into `run_compaction` / `summarize` in `compact.rs`. `Compactor::new`
and `ModelCatalog` are unchanged.
