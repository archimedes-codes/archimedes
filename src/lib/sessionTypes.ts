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

/** One file **Diff** attached to a **Tool Call**. */
export interface DiffRef {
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
      /**
       * The call's START instant, unix ms — the engine's `tool_started_at`. Additive and
       * OPTIONAL: `at` keeps its meaning untouched (eight sites across six files move if its
       * semantics do — `sessionDuration.ts:26`, the merge-dedupe key at `sessions.ts:2474`/
       * `:2479`, the recency salvage at `sessions.ts:270`, `sessionRecency.ts`,
       * `ChangesGroupCard.tsx:75`, and `MessageBubble.tsx:484` → `SubagentDelegatingCard`'s
       * rendered timestamp; see the plan's Decision 2 for the full enumeration).
       * `undefined` means no START was ever seen — an orphan, or a row written before the field
       * shipped. It must never be defaulted to `0`: `0` is a real instant (the epoch) and would
       * render as a duration of 56 years.
       */
      startedAt?: number;
      at: number;
    }
  | { kind: "diff"; path: string; patch: string; at: number };
