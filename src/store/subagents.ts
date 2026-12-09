import { create } from "zustand";
import type {
  AgentNameResolution,
  SubagentFailureReason,
  SubagentMetrics,
} from "../lib/tauri";

export type {
  SubagentFailureReason,
  SubagentMetrics,
} from "../lib/tauri";

/**
 * Retention cap for CLOSED (completed/failed) entries. Subagent sessions are
 * EPHEMERAL (never persisted — the desktop's Rust side records them with
 * `db: None`), so the panel only needs the most recent K; without the cap,
 * entries would accumulate for the app's process lifetime (N dispatches per
 * app session). RUNNING entries are never evicted.
 */
export const MAX_CLOSED_ENTRIES = 20;

/**
 * The name a subagent is CALLED, with the unnamed case filled in.
 *
 * `SubagentEntry.agentName` is copied verbatim off the wire
 * (`subagent-session-started`), and the engine legitimately sends an EMPTY
 * string for it: ADR 0020's short-circuit means a child launched with no `agent`
 * name resolves nothing and the launch is returned verbatim, so the name that
 * reaches the UI is `""`. Every surface that printed it directly then rendered
 * an empty label — the sidebar row showed a blank line where `Explore` or
 * `Reviewer` belongs, with nothing to click and nothing to read.
 *
 * `"Subagent"` is the fallback rather than hiding the row or the label, because
 * the child IS running and its output is real; only its name is unknown.
 *
 * ONE OWNER, deliberately. `AskQuestionCard` grew its own inline fallback
 * (`agentName ? … : "Agent is asking…"`) before this existed, and the same
 * blank-label defect is reachable at every other print site — the sidebar row,
 * the gate rows, the follow-up composer's placeholder. A helper is what keeps
 * the next surface from re-inventing a different word for it.
 */
export const UNNAMED_AGENT_LABEL = "Subagent";

export function agentLabel(agentName: string | undefined | null): string {
  const trimmed = agentName?.trim();
  return trimmed === undefined || trimmed === ""
    ? UNNAMED_AGENT_LABEL
    : trimmed;
}

/**
 * Returns the oldest closed entry IDs that `markClosed(closingSessionId)` will
 * evict to stay within `MAX_CLOSED_ENTRIES`. Callers invoke this BEFORE
 * `markClosed` so ephemeral transcripts for evicted entries can be discarded
 * while the entries still exist in `useSubagents`.
 */
export function evictableClosedIds(
  entries: Record<string, SubagentEntry>,
  closingSessionId: string,
): string[] {
  if (!entries[closingSessionId]) return [];
  const closedIds = Object.keys(entries).filter(
    (id) => id === closingSessionId || entries[id].status !== "running",
  );
  if (closedIds.length <= MAX_CLOSED_ENTRIES) return [];
  return closedIds.slice(0, closedIds.length - MAX_CLOSED_ENTRIES);
}

/**
 * If the number of closed entries exceeds the cap, delete the OLDEST closed
 * entries (insertion order — `Object.keys` order; deletion preserves the
 * survivors' order). Running entries are never evicted.
 */
function evictOldestClosed(
  entries: Record<string, SubagentEntry>,
): Record<string, SubagentEntry> {
  const closedIds = Object.keys(entries).filter(
    (id) => entries[id].status !== "running",
  );
  if (closedIds.length <= MAX_CLOSED_ENTRIES) return entries;
  const evict = new Set(
    closedIds.slice(0, closedIds.length - MAX_CLOSED_ENTRIES),
  );
  const next: Record<string, SubagentEntry> = {};
  for (const [id, entry] of Object.entries(entries)) {
    if (!evict.has(id)) next[id] = entry;
  }
  return next;
}

export interface SubagentEntry {
  sessionId: string;
  parentSessionId: string;
  agentName: string;
  /**
   * (issue #47) The `subagent-session-started` payload's `nameResolution`.
   * OPTIONAL and copied verbatim: an older backend omits it, and `"no_name"` /
   * `"matched"` are the states the directory row and the sheet must NOT mark.
   * Never derived here, and never from the tool-result envelope (a `progress`
   * / `result` frame's `agent` field is the model's own claim about a name, not
   * the resolver's answer about one).
   */
  nameResolution?: AgentNameResolution;
  task: string;
  status: "running" | "completed" | "failed";
  /**
   * Wall-clock arrival (`Date.now()` at `addSession`). The directory's
   * relative time for RUNNING entries (elapsed since arrival). A
   * re-delivered frame keeps the ORIGINAL value (a re-sent frame must not
   * reset the clock).
   */
  startedAt: number;
  /** Wall-clock close (`Date.now()` at `markClosed`) — the directory's relative time for ENDED entries (when it ended — distinct from `metrics.durationMs`, the DURATION). */
  endedAt?: number;
  error?: string;
  /**
   * Snapshot from the `subagent-closed` payload. The metrics line MUST read
   * THIS (never `useInteractive.cost[sessionId]`): the payload is the only
   * place a child's usage reaches the Client today — the tokens are
   * accumulated Supervisor-side in `SubagentCapture`
   * (`src-tauri/src/agent/worker/manager.rs`) from the child's
   * `message_update` frames, an `RpcEvent` stream the router deliberately
   * never re-emits — and `durationMs` is that task's wall clock, a number no
   * Client-side store is in a position to know. Nor is there a teardown
   * racing it: no `session-closed` ever names a child id (its one emitter,
   * `on_session_exited_expected` in
   * `src-tauri/src/agent/session/router.rs`, returns without a `live` entry,
   * and the only insert into `live` is `establish_worker_session` on the
   * main-session start / resume paths), so `dismissSession` never runs for a
   * child at all.
   */
  metrics?: SubagentMetrics;
  /**
   * The machine-readable WHY of a `failed` child (ADR 0055) — the Rust
   * `SubagentFailureReason` verbatim. The card's one-line summary renders a
   * short label mapped from this and NEVER `error`, because `error` is the
   * parent-facing salvage prose. `undefined` on a payload from a backend that
   * predates the field, which is exactly when the card falls back to `error`.
   */
  reason?: SubagentFailureReason;
  model?: string;
  thinkingLevel?: string;
  enabledTools?: string[];
}

interface SubagentState {
  /** Keyed by the subagent session id (insertion order = arrival order). */
  entries: Record<string, SubagentEntry>;
  /** "subagent-session-started" (the store stamps `startedAt`; a re-delivery keeps the original). */
  addSession: (e: Omit<SubagentEntry, "startedAt" | "endedAt">) => void;
  /** "subagent-closed" */
  markClosed: (
    sessionId: string,
    status: "completed" | "failed",
    error?: string,
    metrics?: SubagentMetrics,
    /**
     * The machine-readable failure code (ADR 0055) — a TRAILING optional
     * parameter, so every existing positional call site keeps compiling and a
     * payload from an older backend simply leaves it `undefined` (the card's
     * `error` fallback then renders).
     */
    reason?: SubagentFailureReason,
  ) => void;
  /**
   * A child whose WORKER CRASHED. A crash emits `session-stalled` and NO
   * `subagent-closed` (`handle_crash` in the session router removes no live
   * entry and emits no closing frame — only the expected-exit teardown does, and
   * a crash's `Exited` is terminal so it never runs), so without this the
   * child's entry stayed `status: "running"` forever and the sidebar kept
   * listing a child that was no longer running.
   *
   * A NO-OP for an id that is not a child (a main session stalling must not
   * invent an entry) and for one that ALREADY CLOSED — a late stall must not
   * overwrite a real outcome, its metrics, or its error.
   */
  markStalled: (sessionId: string, crashLog?: string) => void;

  /** User dismiss (panel header). */
  dismiss: (sessionId: string) => void;
}

export const useSubagents = create<SubagentState>((set) => ({
  entries: {},

  addSession: (e) =>
    set((state) => {
      // A re-delivered frame replaces the entry (latest wins).
      // Re-delivery semantics: a re-delivered `subagent-session-started`
      // for an EVICTED id re-inserts it as `running` (unevictable until
      // a `markClosed` that may never come) — accepted as-is: it requires
      // double-delivered events, which the listener registration guards
      // against (App.tsx's StrictMode double-registration guard).
      const existing = state.entries[e.sessionId];
      const entries = {
        ...state.entries,
        [e.sessionId]: {
          ...e,
          // A re-sent frame must not reset the directory's elapsed-time
          // clock: keep the ORIGINAL arrival.
          startedAt: existing?.startedAt ?? Date.now(),
        },
      };
      return { entries: evictOldestClosed(entries) };
    }),

  markClosed: (sessionId, status, error, metrics, reason) =>
    set((state) => {
      const existing = state.entries[sessionId];
      if (!existing) return state; // unknown / dismissed id: no-op
      const entries = {
        ...state.entries,
        [sessionId]: {
          ...existing,
          status,
          error,
          metrics,
          reason,
          // The directory's relative time for ENDED entries (when it
          // ended — distinct from `metrics.durationMs`, the DURATION).
          endedAt: Date.now(),
        },
      };
      return { entries: evictOldestClosed(entries) };
    }),

  markStalled: (sessionId, crashLog) =>
    set((state) => {
      const existing = state.entries[sessionId];
      // Not a child, or already settled: leave it exactly as it is. `status`
      // doubles as "has this child ended", so a terminal value is final.
      if (!existing || existing.status !== "running") return state;
      const entries = {
        ...state.entries,
        [sessionId]: {
          ...existing,
          status: "failed" as const,
          error: crashLog,
          endedAt: Date.now(),
        },
      };
      return { entries: evictOldestClosed(entries) };
    }),

  dismiss: (sessionId) =>
    set((state) => {
      if (!state.entries[sessionId]) return state;
      const entries = { ...state.entries };
      delete entries[sessionId];
      return { entries };
    }),
}));
