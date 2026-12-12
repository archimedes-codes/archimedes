import {
  isInteractivePause,
  type InteractiveRequestData,
} from "../store/interactive";
import type { PermissionPromptData } from "../store/permissions";
import type { ChildGate } from "./useChildGates";
import type {
  SessionInfo,
  StopReason,
  TaskAssistantSessionRecord,
} from "../lib/tauri";

/**
 * Shared traffic-light indicator used on `ModeSwitcher` and `SpaceTabs`:
 * - `"working"` (green): a session is actively running a turn (`inTurn`)
 * - `"attention"` (blue): a person is needed (question, permission, sudo, child
 *   gate, update) OR something happened (unread mail, a session finished away)
 *
 * THERE ARE TWO STATES, and the third is gone. The indicator used to carry an
 * orange `"action"` that outranked everything, which was redundant twice over:
 * `bg/text/border-warning` already sits at 54 sites across 26 files (context
 * pressure, error banners, the todo `◉`, stalled sessions, mail phishing
 * warnings), and the blue it sat beside already meant "a person, now".
 *
 * COLLAPSING TO TWO COLOURS DID NOT MAKE THE THREE INPUTS SYMMETRIC.
 * `"attention"` still OUTRANKS `"working"`, and that precedence is load-bearing
 * rather than a leftover: a gate is held INSIDE a tool execution, so `inTurn` is
 * still `true` while a permission prompt waits (`src/store/sessions.ts`'s Stop
 * docblock — "a gate is held INSIDE a tool execution, so `inTurn` is set" — and
 * both indicator hooks' own fixtures set the two together). A merge that let
 * green win would paint a pending approval as an ordinary working dot: the app
 * BLOCKED and rendered as if it were busy. The reverse precedence is the
 * opposite call — a passive "finished while you were away" must NOT mask a
 * session running right now, so `"working"` outranks a bare notification.
 *
 * WHY THIS LIVES IN `hooks/` AND NOT `lib/`: the module reads `src/store/`
 * state (the interactive-pause predicate) and the FE2 layer census in
 * `src/lib/layerBoundary.test.ts` convicts any `src/lib/` module that
 * RUNTIME-imports `src/store/`. Its only consumers are hooks and components —
 * the layer that is ALLOWED to reach the store — so the home that matches its
 * dependency shape is `hooks/`, next to `useModeIndicators` and
 * `useSpaceTabIndicators`, its two callers.
 */
export type TrafficLightIndicator = "working" | "attention";

/** Semantic theme-overridable dot fill classes for each traffic-light state.
 *
 *  `attention` wears `--color-attention`, the dot's OWN role and not
 *  `--color-icon-blue`: that alias paints markdown LINKS (`AgentMarkdown.tsx`)
 *  and diff `@@` hunk headers (`DiffBlock.tsx`), so borrowing it made "click
 *  this link" and "this needs your eyes" the same hue. */
export const TRAFFIC_LIGHT_BG_CLASS: Record<TrafficLightIndicator, string> = {
  working: "bg-success",
  attention: "bg-attention",
};

/** Resolve one surface's traffic-light dot in strict priority order:
 *  `attention` > `working` > `null`. The precedence is decided per input, not
 *  globally — see the type's docblock for why attention outranks working and
 *  why working outranks a passive notification. */
export function resolveTrafficLight(signals: {
  actionNeeded: boolean;
  working: boolean;
  hasNotification: boolean;
}): TrafficLightIndicator | null {
  if (signals.actionNeeded) return "attention";
  if (signals.working) return "working";
  if (signals.hasNotification) return "attention";
  return null;
}

export function hasActionNeededForIds(
  sessionIds: ReadonlySet<string>,
  prompts: Record<string, PermissionPromptData[]>,
  requests: Record<string, InteractiveRequestData[]>,
  childGates: readonly ChildGate[],
): boolean {
  if (sessionIds.size === 0) return false;
  for (const id of sessionIds) {
    if ((prompts[id]?.length ?? 0) > 0) return true;
    if ((requests[id] ?? []).some((r) => isInteractivePause(r.method))) {
      return true;
    }
  }
  return childGates.some((gate) => sessionIds.has(gate.parentSessionId));
}

export function isAnyWorkingForIds(
  sessionIds: ReadonlySet<string>,
  inTurn: Record<string, boolean>,
): boolean {
  for (const id of sessionIds) {
    if (inTurn[id]) return true;
  }
  return false;
}

/**
 * Did any of these sessions FINISH a turn on the `prev → inTurn` transition?
 *
 * THE FINISH TEST IS THE `end_turn` WHITELIST, and it is deliberately the SAME
 * rule `src/lib/attention.ts` codifies for the completion alerts (issue #193):
 * a turn that ended for ANY reason other than `end_turn` is not a finish — not
 * a user `cancelled`, not a provider `max_tokens` cut-off, not
 * `max_turn_requests` (the engine's own turn bound), not `error`. A whitelist
 * keeps the safe direction the default: a reason nobody has considered is a
 * reason that does not alert. `undefined` (no reason recorded yet) is NOT a
 * finish either — `turnCompleted` writes `inTurn` and `stopReasons` in ONE
 * store `set()`, so the snapshot where the turn has fallen already carries the
 * reason that ended it; a missing reason means the write has not landed, and
 * guessing "finished" there is the lie this whitelist exists to prevent.
 */
export function anyFinishedForIds(
  sessionIds: ReadonlySet<string>,
  prevInTurn: Record<string, boolean>,
  inTurn: Record<string, boolean>,
  stopReasons: Record<string, StopReason | undefined>,
): boolean {
  for (const id of sessionIds) {
    if (prevInTurn[id] && !inTurn[id] && stopReasons[id] === "end_turn") {
      return true;
    }
  }
  return false;
}

/** Group every Spaces-owned session id (regular, Scratchpad, Task Assistant) by Space path. */
export function sessionIdsBySpaceOf(
  sessions: readonly SessionInfo[],
  scratchpads: Record<string, SessionInfo>,
  taskAssistantActive: Record<string, string | null>,
  taskAssistantSessions: Record<string, TaskAssistantSessionRecord[]>,
): Map<string, Set<string>> {
  const bySpace = new Map<string, Set<string>>();
  const add = (spacePath: string, sessionId: string) => {
    let set = bySpace.get(spacePath);
    if (!set) {
      set = new Set<string>();
      bySpace.set(spacePath, set);
    }
    set.add(sessionId);
  };

  for (const sess of sessions) {
    add(sess.cwd, sess.sessionId);
  }
  for (const [spacePath, sess] of Object.entries(scratchpads)) {
    add(spacePath, sess.sessionId);
  }
  for (const [spacePath, id] of Object.entries(taskAssistantActive)) {
    if (id) add(spacePath, id);
  }
  for (const [spacePath, list] of Object.entries(taskAssistantSessions)) {
    for (const sess of list) {
      add(spacePath, sess.sessionId);
    }
  }
  return bySpace;
}