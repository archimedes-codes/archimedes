import { invoke } from "@tauri-apps/api/core";
import type { SessionExecutionDirectoryResult } from "../types";

export async function changeSessionExecutionDirectory(
  sessionId: string,
  cwd: string | null,
  approvedOutsideSpace: boolean,
  relativePath?: string | null,
): Promise<SessionExecutionDirectoryResult> {
  const args: Record<string, unknown> = {
    sessionId,
    approvedOutsideSpace,
  };
  if (cwd !== null) args.cwd = cwd;
  if (relativePath != null) args.relativePath = relativePath;
  return invoke<SessionExecutionDirectoryResult>(
    "change_session_execution_directory",
    args,
  );
}

export async function getSessionExecutionDirectory(
  sessionId: string,
): Promise<SessionExecutionDirectoryResult | null> {
  return invoke<SessionExecutionDirectoryResult | null>(
    "get_session_execution_directory",
    { sessionId },
  );
}

/**
 * The session CONTEXT directory pull API (the PULL form of the
 * `session-context-directory` event). Returns the persisted metadata-only
 * context directory, or `null` when no override exists. This NEVER changes the
 * shell execution directory — it reads the `session_context_dirs` side table
 * only. There is NO identity fallback: `null` means "no context override".
 */
export async function getSessionContextDirectory(
  sessionId: string,
): Promise<string | null> {
  return invoke<string | null>("get_session_context_directory", { sessionId });
}
