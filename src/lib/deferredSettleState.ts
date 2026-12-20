/**
 * Per-session reservation for deferred `mark_done` settle handoffs
 * (`carryOutDeferredSettle` in `store/taskLaunch.ts`).
 *
 * When a non-launch turn with a deferred `keep` / `compact` / action-only
 * `mark_done` claim settles, `turnCompleted` sets `inTurn[sessionId] = false`
 * before `carryOutDeferredSettle` finishes awaiting `getTask`, `listSkills`,
 * `listAgentDefinitionsForSpace`, and `workflowAdvanceAdvice`. Without a
 * synchronous reservation taken before the first `await`, `composerLocked`
 * would drop to `false` during those reads and `usePromptQueueFlusher` (or a
 * manual send / subagent follow-up) could dispatch `sendPrompt` — clearing the
 * backend `mark_done` claim before `workflowAdvanceAdvice` reads it.
 *
 * Kept as a zero-dependency module (the same `useSyncExternalStore` pattern as
 * `newSpaceDialogState.ts`) so `useChatSessionDerivations`,
 * `usePromptQueueFlusher`, `subagentFollowUp`, and `taskLaunch` can share it
 * without circular imports or adding a session-keyed field to `useSessions`.
 */

const counts = new Map<string, number>();
const listeners = new Set<() => void>();

function notify(): void {
  for (const fn of [...listeners]) fn();
}

export function beginDeferredSettle(sessionId: string): void {
  const prev = counts.get(sessionId) ?? 0;
  counts.set(sessionId, prev + 1);
  if (prev === 0) notify();
}

export function endDeferredSettle(sessionId: string): void {
  const prev = counts.get(sessionId) ?? 0;
  if (prev <= 1) {
    if (counts.delete(sessionId)) notify();
  } else {
    counts.set(sessionId, prev - 1);
  }
}

export function isDeferredSettleInFlight(sessionId: string): boolean {
  return (counts.get(sessionId) ?? 0) > 0;
}

export function subscribeDeferredSettle(fn: () => void): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Test-only: clear all in-flight deferred-settle reservations. */
export function clearDeferredSettleState(): void {
  if (counts.size === 0) return;
  counts.clear();
  notify();
}
