import { useEffect, useRef, useState } from "react";
import {
  getSessionContextDirectory,
  listenSessionContextDirectory,
} from "../lib/tauri";
import { useScratchpad } from "../store/scratchpad";
import { useSessions } from "../store/sessions";
import { useRemoteTarget } from "../store/remoteTarget";
import { currentTargetGeneration } from "../store/targetGeneration";
import {
  acceptSessionContextDirectory,
  type SessionContextDirectories,
} from "../store/sessionContextDirectory";

/**
 * Owns the metadata-only session context-directory map.
 *
 * The push and the pull are both backstops for one another, but they can arrive
 * in either order. Each session has a version: a push advances it, and a pull
 * may publish only while its captured version is still current. Thus a slow
 * old read cannot replace a newer directory event for the same session.
 *
 * Scratchpad sessions are not `useSessions.activeSessionId`; they live in
 * `useScratchpad.sessionsBySpace`. Hydrate both ids so opening a Scratchpad
 * after a restart restores the Git sidebar context as well.
 */
export function useSessionContextDirectories(): SessionContextDirectories {
  const [directories, setDirectories] = useState<SessionContextDirectories>({});
  const versions = useRef(new Map<string, number>());
  const pullTickets = useRef(new Map<string, number>());
  const activeSessionId = useSessions((s) => s.activeSessionId);
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const scratchpadSessionId = useScratchpad((s) =>
    activeSpacePath ? s.sessionsBySpace[activeSpacePath]?.sessionId ?? null : null,
  );
  const isRemoteTarget = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  const switchNonce = useRemoteTarget((s) => s.switchNonce);

  useEffect(() => {
    let disposed = false;
    const registration = listenSessionContextDirectory((payload) => {
      if (disposed) return;
      const version = (versions.current.get(payload.sessionId) ?? 0) + 1;
      versions.current.set(payload.sessionId, version);
      setDirectories((current) =>
        acceptSessionContextDirectory(current, payload.sessionId, payload.cwd),
      );
    });
    return () => {
      disposed = true;
      registration.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  // A target switch invalidates both the map and every in-flight pull's version.
  useEffect(() => {
    versions.current.clear();
    pullTickets.current.clear();
    setDirectories({});
  }, [switchNonce]);

  useEffect(() => {
    if (isRemoteTarget) return;
    const sessionIds = new Set<string>();
    if (activeSessionId) sessionIds.add(activeSessionId);
    if (scratchpadSessionId) sessionIds.add(scratchpadSessionId);
    if (sessionIds.size === 0) return;

    const generation = currentTargetGeneration();
    let cancelled = false;
    const capturedVersions = new Map<string, number>();
    for (const sessionId of sessionIds) {
      const capturedVersion = versions.current.get(sessionId) ?? 0;
      capturedVersions.set(sessionId, capturedVersion);
      const ticket = (pullTickets.current.get(sessionId) ?? 0) + 1;
      pullTickets.current.set(sessionId, ticket);
      void getSessionContextDirectory(sessionId)
        .then((cwd) => {
          if (
            cancelled ||
            generation !== currentTargetGeneration() ||
            cwd === null ||
            (versions.current.get(sessionId) ?? 0) !==
              capturedVersions.get(sessionId) ||
            pullTickets.current.get(sessionId) !== ticket
          ) {
            return;
          }
          setDirectories((current) =>
            acceptSessionContextDirectory(current, sessionId, cwd),
          );
        })
        .catch(() => {});
    }
    return () => {
      cancelled = true;
    };
  }, [activeSessionId, scratchpadSessionId, switchNonce, isRemoteTarget]);

  return directories;
}
