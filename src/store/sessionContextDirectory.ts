import { createContext, useContext } from "react";

/** Session context directories keyed by session, owned by App component state.
 *  Metadata only — this NEVER changes the shell execution directory. */
export type SessionContextDirectories = Record<string, string>;

/** Pure merge helper: a context-directory event replaces only its own session entry. */
export function acceptSessionContextDirectory(
  current: SessionContextDirectories,
  sessionId: string,
  cwd: string,
): SessionContextDirectories {
  return { ...current, [sessionId]: cwd };
}

/** Pure projection helper. Returns the context directory for a session, or null. */
export function contextDirectoryForSession(
  current: SessionContextDirectories,
  sessionId: string | null,
): string | null {
  return sessionId ? (current[sessionId] ?? null) : null;
}

/** App-owned component state; no Zustand store. */
export const SessionContextDirectoryContext = createContext<
  SessionContextDirectories | null
>(null);

export function useSessionContextDirectory(
  sessionId: string | null,
): string | null {
  const contexts = useContext(SessionContextDirectoryContext);
  return contextDirectoryForSession(contexts ?? {}, sessionId);
}
