import { useEffect } from "react";
import { listenSessionReceived } from "../lib/tauri";
import { useAppBoot } from "../store/appBoot";
import { useAppMode } from "../store/appMode";
import { useSessions } from "../store/sessions";
import { useRemoteTarget } from "../store/remoteTarget";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "../store/targetGeneration";
import { reloadResumedHistory } from "../store/resumeSession";

function isLocalTarget(): boolean {
  return useRemoteTarget.getState().activeTarget.kind === "local";
}

async function refreshForReceivedSession(
  sessionId: string,
  generation: number,
): Promise<boolean> {
  const known = () => {
    const sessions = useSessions.getState();
    return sessions.sessions
      .concat(sessions.historySessions)
      .concat(sessions.archivedSessions)
      .some((row) => row.sessionId === sessionId);
  };

  let booted = await useAppBoot.getState().retryBoot(false, { autoOpen: false });
  if (booted === true && !known()) {
    booted = await useAppBoot.getState().retryBoot(true, { autoOpen: false });
  }
  return (
    booted === true &&
    isLocalTarget() &&
    isCurrentTargetGeneration(generation) &&
    known()
  );
}

async function recoverReceivedSession(
  sessionId: string,
  generation: number,
): Promise<void> {
  if (!(await refreshForReceivedSession(sessionId, generation))) return;
  useSessions.getState().openSession(sessionId, { loadHistory: false });
  await reloadResumedHistory(useSessions, sessionId, generation);
  if (
    !isCurrentTargetGeneration(generation) ||
    !isLocalTarget() ||
    useSessions.getState().activeSessionId !== sessionId
  ) {
    return;
  }
  useAppMode.getState().applyLaunchMode("spaces");
  useAppMode.getState().requestReturnToWorkspace();
}

/**
 * Recover a session received over LAN without restarting this app.
 *
 * The transfer route persists and resumes the session before acknowledging the
 * sender. Recovery refreshes without boot auto-open, navigates with the normal
 * navigation semantics, and reloads the persisted transcript once through the
 * existing target-guarded resume loader. Notifications are serialized and
 * coalesced per session so simultaneous events cannot start duplicate reads.
 */
export function useReceivedSessionRecovery(): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let queue = Promise.resolve();
    const pending = new Set<string>();
    const subscription = listenSessionReceived(({ sessionId }) => {
      if (disposed || !isLocalTarget() || pending.has(sessionId)) return;
      const generation = currentTargetGeneration();
      pending.add(sessionId);
      queue = queue.then(async () => {
        try {
          if (disposed || !isCurrentTargetGeneration(generation) || !isLocalTarget()) {
            return;
          }
          await recoverReceivedSession(sessionId, generation);
        } catch (error) {
          console.error("received session recovery failed:", error);
        } finally {
          pending.delete(sessionId);
        }
      });
    });
    void Promise.resolve(subscription)
      .then((cleanup) => {
        const dispose = cleanup ?? (() => undefined);
        if (disposed) dispose();
        else unlisten = dispose;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);
}
