import { useEffect, useRef } from "react";
import type { Dispatch, SetStateAction } from "react";
import { listenSessionSaved } from "../lib/tauri";
import type { AppView } from "../lib/appView";
import { useNavigationMemory } from "../store/navigationMemory";
import { useScratchpad } from "../store/scratchpad";
import { useSessions } from "../store/sessions";

/**
 * Register the native Scratchpad-save event without letting a background save
 * take over the user's current navigation.
 *
 * A foreground save may select the promoted session and return to the workspace.
 * A save from a Scratchpad running in another Space must still promote the
 * session, but it must not select that session, change the active Space, or
 * replace the current view. The check happens when the event arrives, using
 * refs so the long-lived listener never captures a stale render.
 */
export function useSessionSavedListener(
  view: AppView,
  setView: Dispatch<SetStateAction<AppView>>,
): void {
  const viewRef = useRef(view);
  viewRef.current = view;
  const setViewRef = useRef(setView);
  setViewRef.current = setView;

  useEffect(() => {
    let disposed = false;
    const registration = listenSessionSaved((payload) => {
      if (disposed) return;
      const sessions = useSessions.getState();
      const foreground =
        sessions.activeSpacePath === payload.spacePath &&
        viewRef.current === "scratchpad";

      void useScratchpad
        .getState()
        .promoteSpaceFromEvent(payload.sessionId, payload.spacePath, {
          navigate: foreground,
        })
        .then((sessionId) => {
          if (sessionId === null) return;
          useNavigationMemory.getState().rememberSpaceSession(
            payload.spacePath,
            sessionId,
          );
          const sessions = useSessions.getState();
          const stillForeground =
            sessions.activeSpacePath === payload.spacePath &&
            viewRef.current === "scratchpad";
          if (stillForeground) {
            setViewRef.current("workspace");
          }
        });
    });
    return () => {
      disposed = true;
      registration.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);
}
