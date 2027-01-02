/**
 * The **Session** transcript's data types — the shape one conversation row
 * takes in memory, and therefore the shape every transcript consumer reads.
 *
 * These live here and NOT in `store/sessions.ts` (they used to be defined
 * there) because the store is not their owner: `lib/transcript/reducer.ts`
 * builds `Message`s, and `lib/sessionTitle.ts`, `lib/sessionRecency.ts`,
 * `lib/sessionTime.ts`, `lib/toolGroups.ts`, `lib/toolOutput.ts`,
 * `lib/transcript/identity.ts` and `lib/transcript/unitKeys.ts` all read them.
 * Having a `lib/` module import a transcript type from the store that imports
 * its own reducer is a cycle kept safe only by the fact that a type import is
 * erased at runtime. `tsconfig.json` now sets `verbatimModuleSyntax`, so those
 * edges are at least provably type-only — but a shared vocabulary type belongs
 * at the bottom of the dependency graph, not at the top.
 *
 * The store still re-exports all three (`store/sessions.ts`), so the component
 * layer keeps importing them from where it always has; only the `lib/`
 * consumers moved here. Nothing in this file may import a store.
 */
import type { ImageRef } from "./chatAttachments";

/** A **Tool Call**'s status as the UI knows it (the ACP status, mapped). */
export type ToolCallUiStatus = "pending" | "completed" | "failed";

/** Ephemeral live progress while the model is still streaming a tool call's JSON arguments. */
export interface StreamingToolArgs {
  bytes: number;
  lines?: number;
  addedLines?: number;
  removedLines?: number;
}

/** One file **Diff** attached to a **Tool Call**. */
export interface DiffRef {
  /** Other files changed by the same ACP tool call. */
  additional?: DiffRef[];
  path: string;
  patch: string;
}

/** One row of a **Session**'s transcript, in render order. */
export type Message =
  | { kind: "user"; text: string; at: number; images?: ImageRef[] }
  | { kind: "agent-text"; messageId: string; text: string; at: number }
  | { kind: "agent-thought"; messageId: string; text: string; at: number }
  | {
      kind: "tool-call";
      id: string;
      title: string;
      status: ToolCallUiStatus;
      diff?: DiffRef;
      /** The ACP `rawInput` (the tool's raw input). */
      rawInput?: unknown;
      /** The ACP rawOutput (the tool's result — the RPC AgentToolResult, live-partial while running). */
      rawOutput?: unknown;
      /** Present only while the model is still streaming partial arguments for this call. */
      streamingArgs?: StreamingToolArgs;
      /**
       * The call's START instant, unix ms — the engine's `tool_started_at`. Additive and
       * OPTIONAL: `at` keeps its meaning untouched, and no count of its readers is quoted
       * here on purpose — the count moves whenever one reader is added, and an always-loaded
       * figure goes stale the instant that happens. What a future change to `at`'s semantics
       * would actually hurt are these named readers: the span of `at` stamps a Session's
       * duration is built from (`sessionDuration.ts:26`); the merge-dedupe key
       * (`store/sessions.ts:2474`/`:2479`) and the recency salvage (`store/sessions.ts:270`, whose
       * neighbour `recencyOf` in `sessionRecency.ts:48` is the read it salvages for);
       * `sessionRecency.ts`'s THREE recency reads (`:48` in `recencyOf`, `:62` in
       * `sortByRecency`, `:89` in `sortByManualOrder` — not one vague entry); the newest-member
       * pick at `ChangesGroupCard.tsx:75`; `MessageBubble.tsx:484` → the `toolCallAt` prop
       * `SubagentDelegatingCard.tsx:292` falls back to, as the child's rendered timestamp;
       * the span the Worked header prints (`WorkingGroupCard.tsx:121-122`, in
       * `workSpanSeconds`); the in-flight tool clock (`subagentActivity.ts:407`); the unit keys
       * (`unitKeys.ts:33`, `:36`); the send-detection key (`chat/MessageList.tsx:580`) and the
       * user-message lookup (`lib/transcriptRewind.ts:15`). RE-MEASURE the population rather than
       * trusting this list: `grep -rnE '\.at\b' src --include=*.ts --include=*.tsx |
       * grep -v '\.test\.' | grep -vE '^[^:]+:[0-9]+: *(//|\*|/\*)'` prints every non-test,
       * comment-free `.at` read — anchored, not proven: it also prints a same-named field on
       * another type (`App.tsx:187`'s stall payload, `SessionStalledBanner.tsx:85`). Subtract
       * by reading, but the named list is NOT complete: of the 27 lines that grep prints
       * (measured at this HEAD, 2026-12-09), 3 are those
       * false positives and 16 are the named reads above, which leaves 6 further same-family
       * reads the list omits — `MessageBubble.tsx:453` (the `agent-text` branch passing `at` to
       * `<AgentText>`; the `:484` read the list names is the `tool-call` branch's),
       * `SubagentDelegatingCard.tsx:284` (the `agent-text` child-text pick feeding the
       * `lastChildAgentTextAt ?? … ?? toolCallAt` chain that `:292` belongs to), and the user-row
       * dedupe passes in `store/scratchpad.ts:202` and `:224` (live) and `store/sessions.ts:2511`
       * and `:2520` (reloaded) — the newest-`at`-per-content-key pick and its strict-older
       * arbitration, the same pass the `:2474`/`:2479` merge-dedupe key belongs to. Those six are
       * named so a reader subtracting the list from the grep is not left with hits nobody
       * accounted for; add whatever else the regex cannot see, and re-measure rather than trusting
       * the arithmetic.
       *
       * `undefined` means no START was ever seen — an orphan, or a row written before the field
       * shipped. It must never be defaulted to `0`: `0` is a real instant (the epoch) and would
       * render as a duration of 56 years.
       */
      startedAt?: number;
      /**
       * The call's END instant, unix ms — the arrival of the frame that SETTLED it. Additive and
       * OPTIONAL, and it exists because nothing else on a live row records an end: `at` is
       * stamped at the ANNOUNCE and the settle's `...prev` spread never re-stamps it, so a group
       * whose calls announce close together and run long had no end to measure to.
       *
       * `undefined` means no settle has been seen — the call is still running, or its settle
       * frame never arrived. It must never be defaulted to `at`: `at` is the announce instant on
       * the LIVE path and the last-flush instant on the HYDRATE path, and the one reader that
       * depends on that distinction is the Worked header's span, which falls back to `at` itself
       * for exactly the rows that carry no `endedAt`.
       *
       * Stamped only on a SETTLE (`completed` / `failed`), never on an in-progress update: the
       * wire reuses `tool_call_update` for a partial result while the call is still running, and
       * an end on a partial would freeze a duration at the first fragment.
       */
      endedAt?: number;
      at: number;
    }
  | { kind: "diff"; path: string; patch: string; at: number };
