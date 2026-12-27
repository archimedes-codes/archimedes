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
