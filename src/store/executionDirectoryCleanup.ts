import type { AcceptedExecutionDirectories } from "./executionDirectory";

type RetirementListener = (sessionIds: readonly string[]) => void;

const listeners = new Set<RetirementListener>();

/** Observe explicit session retirement; this is not a session-list diff. */
export function subscribeAcceptedExecutionDirectoryRetirement(
  listener: RetirementListener,
): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Notify after a confirmed deletion or an actual subagent-entry eviction. */
export function retireAcceptedExecutionDirectories(
  sessionIds: readonly string[],
): void {
  if (sessionIds.length === 0) return;
  for (const listener of [...listeners]) listener(sessionIds);
}

/** Pure projection helper used by the App-owned accepted-directory state. */
export function removeAcceptedExecutionDirectories(
  current: AcceptedExecutionDirectories,
  sessionIds: readonly string[],
): AcceptedExecutionDirectories {
  let next = current;
  for (const sessionId of sessionIds) {
    if (!(sessionId in next)) continue;
    const { [sessionId]: _gone, ...remaining } = next;
    next = remaining;
  }
  return next;
}

/** IDs removed by an actual subagent store transition, never running entries. */
export function evictedSubagentIds(
  previous: Record<string, unknown>,
  current: Record<string, unknown>,
): string[] {
  return Object.keys(previous).filter((sessionId) => !(sessionId in current));
}
