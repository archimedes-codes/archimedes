import { createContext, useContext } from "react";
import type { SessionExecutionDirectoryResult } from "../lib/tauri";

/** Accepted execution directories keyed by session, owned by App component state. */
export type AcceptedExecutionDirectories = Record<
  string,
  SessionExecutionDirectoryResult
>;

/** Pure merge helper: an accepted event replaces only its own session entry. */
export function acceptExecutionDirectory(
  current: AcceptedExecutionDirectories,
  payload: SessionExecutionDirectoryResult,
): AcceptedExecutionDirectories {
  return { ...current, [payload.sessionId]: payload };
}

/** Pure projection helper. Identity cwd is deliberately not read or changed. */
export function acceptedDirectoryForSession(
  current: AcceptedExecutionDirectories,
  sessionId: string | null,
): SessionExecutionDirectoryResult | null {
  return sessionId ? (current[sessionId] ?? null) : null;
}

/** Conservative path check for the inline approval hint. The backend remains
 *  authoritative after canonicalization; this only decides whether to show the
 *  approval control before the first change attempt. */
export function isOutsideIdentity(identity: string | null, cwd: string): boolean {
  if (!identity || !cwd) return false;
  const normalize = (value: string) =>
    value.replace(/\\/g, "/").replace(/\/+$/, "") || "/";
  const base = normalize(identity);
  const target = normalize(cwd);
  return target !== base && !target.startsWith(`${base === "/" ? "" : base}/`);
}

/** App-owned component state; no Zustand store or session-keyed census field. */
export const ExecutionDirectoryContext = createContext<
  AcceptedExecutionDirectories | null
>(null);

export function useAcceptedExecutionDirectory(
  sessionId: string | null,
): SessionExecutionDirectoryResult | null {
  const accepted = useContext(ExecutionDirectoryContext);
  return acceptedDirectoryForSession(accepted ?? {}, sessionId);
}
