import { useSubagents } from "../store/subagents";
import { useSessions } from "../store/sessions";
import { groupConsecutiveFileWrites } from "../lib/toolGroups";
import {
  formatCost,
  formatDuration,
  formatTokens,
  summarizeSubagentFor,
} from "../lib/toolOutput";
import { Reasoning, ReasoningTrigger, ReasoningContent } from "./Reasoning";
import MessageBubble from "./MessageBubble";
import ChangesGroupCard from "./ChangesGroupCard";
import ToolCallCard from "./ToolCallCard";
import DiffBlock from "./DiffBlock";
import { MutedCaption } from "./MutedCaption";

/**
 * Shared empty fallback (a STABLE reference — a `?? []` at the call site
 * would mint a fresh array per render; the per-key selectors below return
 * the store's slice reference or `undefined`, both stable).
 */
const EMPTY: never[] = [];

/**
 * One subagent session's READ-ONLY transcript (expanded INLINE in the
 * directory row — the ZCode `SubagentSessionSidePane` content, minus the
 * separate tab; the row itself is the header — name + status + time):
 *
 * - The entry is read FROM THE STORE by `sessionId` (NOT a prop): the
 *   transcript must stay fresh as the entry's status flips to terminal
 *   (`markClosed` — the `isStreaming` derivation and the metrics line all
 *   follow the store, not a stale snapshot). `null` when the entry is
 *   absent (dismissed/evicted — the row is gone anyway; belt-and-braces
 *   for the same render).
 * - The stream: the SAME `groupConsecutiveFileWrites` pipeline as the
 *   main chat (a maximal run of consecutive `write`/`edit` tool calls
 *   folds into a single `Changes` card; `MessageBubble` for
 *   `agent-text`, `ToolCallCard` for `tool-call` (collapsed by default),
 *   `DiffBlock` for `diff`, `Reasoning` for thinking). The stream is
 *   ALWAYS visible (the expansion IS the detail view — no auto-collapse
 *   on completion); the enclosing row caps it at `max-h-48` (the content
 *   scrolls). Reasoning keeps the main-chat treatment (streaming =
 *   expanded, completed = auto-collapsed, user-expandable).
 * - The transcript renders NO gate of any kind. A child's `ask` / `confirm` /
 *   `password` / Permission prompt renders either INLINE in its PARENT's
 *   transcript (when the parent is the active session — `MessageList`) or in
 *   the `SubagentModals` overlay (every `confirm`/`password`, and the
 *   `ask`/permission of a parent you navigated away from). Two answerable
 *   copies of one gate would let its answer arrive twice, so a gate rendered
 *   HERE is a bug, not a fallback.
 * - The metrics line on close: the `subagent-closed` SNAPSHOT from
 *   `useSubagents` — NEVER `useInteractive.cost[sessionId]`. The snapshot is
 *   the only place a child's usage reaches the Client today (the tokens are
 *   accumulated Supervisor-side in `SubagentCapture`,
 *   `src-tauri/src/agent/worker/manager.rs`, from the child's
 *   `message_update` frames, which the router does not forward to the UI, and
 *   `durationMs` is that task's wall clock), and no close clears it either:
 *   `session-closed` never names a child id, so `dismissSession` never runs
 *   for one. The numbers go through the SHARED `formatTokens` / `formatCost` /
 *   `formatDuration` (`lib/toolOutput`) — the same rule every other surface
 *   prints with; a zero cost prints nothing.
 */
export function SubagentTranscript({ sessionId }: { sessionId: string }) {
  // Read FROM THE STORE (not a prop — see the component doc): the entry
  // is a stable per-session reference (the store replaces it only when
  // THIS entry changes), so the transcript re-renders on its own churn
  // only.
  const entry = useSubagents((s) => s.entries[sessionId]);
  if (!entry) return null;
  // Per-KEY selectors (NOT the whole objects): the store replaces a
  // session's slice with a new reference only when THAT session's data
  // changes, so the transcript re-renders on its own churn only.
  // `undefined` is a stable reference too — the shared `EMPTY` fallback
  // is never minted per render (a `?? []` selector defeats slice
  // equality).
  const messages = useSessions((s) => s.messages[entry.sessionId]);
  // The parent's `subagent` tool-call `details` (the progress envelope) —
  // the transcript's FALLBACK when the subagent's own stream is empty
  // (the `progressSummary` derivation below).
  const parentMessages = useSessions((s) => s.messages[entry.parentSessionId]);
  const messageList = messages ?? EMPTY;
  // The stream is grouped ONCE per render (not inside the map).
  const units = groupConsecutiveFileWrites(messageList);
  // The progress fallback (the subagent's activity from the parent's
  // `subagent` tool-call `details` — rendered only while the subagent's
  // OWN stream is empty, so it never duplicates the real transcript):
  // the first `subagent` tool call's `rawOutput.details`, filtered to
  // THIS subagent (by `childSessionId` / `task`).
  const progressRawOutput =
    messageList.length === 0 && parentMessages
      ? (parentMessages.find(
          (m) => m.kind === "tool-call" && m.title === "subagent",
        ) as { rawOutput?: unknown } | undefined)?.rawOutput
      : undefined;
  const progressSummary = progressRawOutput !== undefined
    ? summarizeSubagentFor(
        (progressRawOutput as { details?: unknown }).details,
        entry.sessionId,
        entry.task,
      )
    : undefined;

  return (
    <div className="flex flex-col gap-2">
      {messageList.length > 0 ? (
        // `flex flex-col gap-3` — the SAME 12px base the main transcript uses,
        // not the `space-y-1` (4px) this container used to carry. A reply's band
        // (`AgentText` in `MessageBubble`) closes the gap to its `Thought` with
        // a NEGATIVE `-mt-2`, and a negative margin against a 4px base produces
        // −4px: the reply would visibly overlap the row above it. The sheet must
        // share `MessageList`'s base for the band's 4px / 32px arithmetic to
        // hold in both places.
        <div className="flex flex-col gap-3">
          {units.map((unit, i) => {
            if (unit.kind === "changes-group") {
              return <ChangesGroupCard key={i} messages={unit.messages} />;
            }
            const m = unit.message;
            if (m.kind === "user" || m.kind === "agent-text") {
              return <MessageBubble key={i} message={m} />;
            }
            if (m.kind === "agent-thought") {
              const isStreaming =
                entry.status === "running" && i === units.length - 1;
              return (
                <Reasoning
                  key={i}
                  isStreaming={isStreaming}
                  autoCollapseKey={isStreaming ? null : "complete"}
                >
                  <ReasoningTrigger streamingText={m.text} />
                  <ReasoningContent>{m.text}</ReasoningContent>
                </Reasoning>
              );
            }
            if (m.kind === "tool-call") {
              return (
                <ToolCallCard
                  key={i}
                  title={m.title}
                  status={m.status}
                  diff={m.diff}
                  rawInput={m.rawInput}
                  rawOutput={m.rawOutput}
                />
              );
            }
            if (m.kind === "diff") {
              return <DiffBlock key={i} path={m.path} patch={m.patch} />;
            }
            return null;
          })}
        </div>
      ) : progressSummary !== undefined ? (
        // The progress fallback (the subagent's activity from the
        // parent's `subagent` tool-call `details` — shown while the
        // subagent's own stream is empty, so the expansion is never a
        // blank box).
        <pre className="whitespace-pre-wrap font-mono text-ui-sm text-foreground-subtle">
          {progressSummary}
        </pre>
      ) : null}
      {/* NO gate renders here: a child's `ask` / `confirm` / `password` /
          Permission prompt renders in its PARENT's transcript (parent active)
          or in `SubagentModals` (parent not active, plus every sudo `Dialog`)
          — see the component doc. */}
      {/* The metrics line on close (see the component doc). */}
      {entry.status !== "running" && (entry.metrics || entry.error) && (
        <MutedCaption as="p">
          {entry.status === "failed" && entry.error && (
            <span className="text-destructive">{entry.error}</span>
          )}
          {entry.metrics && (
            <span>
              {/* The SHARED formatters (`formatTokens` / `formatCost` /
                  `formatDuration` in `lib/toolOutput`) — the same rule every
                  other surface uses, so a subagent's cost/duration read the
                  same wherever they appear. USER-VISIBLE by design: this line
                  used to print the raw `{durationMs} ms` and
                  `cost.toFixed(2)`, so `1234` now reads `1s`, and a zero cost
                  prints nothing (`formatCost(0)` → `""`). Only the NON-EMPTY
                  segments are joined, so an absent cost never leaves a
                  dangling ` · `.
                  (issue #107) `metrics.cost` is now `number | null`: a
                  never-priced child's `null` coalesces to `0`, which
                  `formatCost` renders as `""` and the `.filter(Boolean)` below
                  swallows — i.e. a `null` renders EXACTLY what a `0` rendered
                  here before, nothing. This surface keeps the shared "cost
                  prints nothing" rule under both spellings; the surface that
                  tells `null` from a real zero is `SubagentDelegatingCard`
                  (whose gate prints `$0.00` for a real zero and nothing for
                  `null`). */}
              {[
                `${formatTokens(entry.metrics.inputTokens)} in`,
                `${formatTokens(entry.metrics.outputTokens)} out`,
                formatCost(entry.metrics.cost ?? 0),
                formatDuration(entry.metrics.durationMs),
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          )}
        </MutedCaption>
      )}
    </div>
  );
}
