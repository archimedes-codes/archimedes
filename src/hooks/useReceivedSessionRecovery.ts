import { useEffect } from "react";
import {
  listenSessionReceived,
} from "../lib/tauri";
import { useAppBoot } from "../store/appBoot";
import { useAppMode } from "../store/appMode";
import { useSessions } from "../store/sessions";
import { useRemoteTarget } from "../store/remoteTarget";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "../store/targetGeneration";

async function refreshForReceivedSession(
  sessionId: string,
  generation: number,
): Promise<boolean> {
  let booted = await useAppBoot.getState().retryBoot();
  const known = () => {
    const sessions = useSessions.getState();
    return sessions.sessions
      .concat(sessions.historySessions)
      .concat(sessions.archivedSessions)
      .some((row) => row.sessionId === sessionId);
  };
  if (booted === true && !known()) {
    booted = await useAppBoot.getState().retryBoot(true);
  }
  return (
    booted === true &&
    useRemoteTarget.getState().activeTarget.kind === "local" &&
    isCurrentTargetGeneration(generation) &&
    known()
  );
}

/**
 * Recover a session received over LAN without restarting this app.
 *
 * The transfer route persists and resumes the session before acknowledging the
 * sender. Its local-only `session-received` notification asks this hook to run
 * the existing boot refresh, then open the received session. `retryBoot` owns
 * the live/stored/archive split, so this path cannot drift from normal session
 * hydration. Target generations prevent a late read from painting into a
 * workspace selected after the notification.
 */
export function useReceivedSessionRecovery(): void {
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const subscription = listenSessionReceived(({ sessionId }) => {
      if (disposed || useRemoteTarget.getState().activeTarget.kind === "remote") return;
      const generation = currentTargetGeneration();
      void refreshForReceivedSession(sessionId, generation)
        .then((recovered) => {
          if (disposed || !recovered) return;
          useSessions.getState().openSession(sessionId);
          useAppMode.getState().applyLaunchMode("spaces");
          useAppMode.getState().requestReturnToWorkspace();
        })
        .catch((error) => console.error("received session recovery failed:", error));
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
