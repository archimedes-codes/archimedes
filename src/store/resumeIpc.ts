import {
  loadHistory,
  resumeSession,
  type HistoryPage,
  type SessionInfo,
} from "../lib/tauri";
import { StaleTargetResumeError } from "./staleTargetResume";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

export {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "./targetGeneration";

/** Resume IPC guarded by the target generation captured before the call. */
export async function resumeSessionForTarget(
  sessionId: string,
  cwd: string,
  generation = currentTargetGeneration(),
  apply: (info: SessionInfo) => void,
): Promise<SessionInfo> {
  const info = await resumeSession(sessionId, cwd);
  if (!isCurrentTargetGeneration(generation)) {
    throw new StaleTargetResumeError();
  }
  // Apply synchronously in this same continuation. No target switch can run
  // between the generation check and the store write.
  apply(info);
  return info;
}

/** History IPC guarded by the target generation captured before the call. */
export async function loadHistoryForTarget(
  sessionId: string,
  opts?: { limit?: number; beforeId?: number },
  generation = currentTargetGeneration(),
): Promise<HistoryPage | null> {
  const page = await loadHistory(sessionId, opts);
  return isCurrentTargetGeneration(generation) ? page : null;
}
