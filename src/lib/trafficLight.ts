import {
  isInteractivePause,
  type InteractiveRequestData,
} from "../store/interactive";
import type { PermissionPromptData } from "../store/permissions";
import type { ChildGate } from "../hooks/useChildGates";
import type { SessionInfo, TaskAssistantSessionRecord } from "./tauri";

/**
 * Shared traffic-light indicator used on `ModeSwitcher` and `SpaceTabs`:
 * - `"action"` (orange): requires user input (question, permission, sudo, child gate, update)
 * - `"working"` (green): a session is actively running a turn (`inTurn`)
 * - `"notification"` (blue): passive notification (unread mail, or a session finished while away)
 */
export type TrafficLightIndicator = "action" | "working" | "notification";

/** Semantic theme-overridable dot fill classes for each traffic-light state. */
export const TRAFFIC_LIGHT_BG_CLASS: Record<TrafficLightIndicator, string> = {
  action: "bg-warning",
  working: "bg-success",
  notification: "bg-icon-blue",
};

/** Resolve one surface's traffic-light dot in strict priority order:
 *  `action` > `working` > `notification` > `null`. */
export function resolveTrafficLight(signals: {
  actionNeeded: boolean;
  working: boolean;
  hasNotification: boolean;
}): TrafficLightIndicator | null {
  if (signals.actionNeeded) return "action";
  if (signals.working) return "working";
  if (signals.hasNotification) return "notification";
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

export function anyFinishedForIds(
  sessionIds: ReadonlySet<string>,
  prevInTurn: Record<string, boolean>,
  inTurn: Record<string, boolean>,
): boolean {
  for (const id of sessionIds) {
    if (prevInTurn[id] && !inTurn[id]) return true;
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
