import { invoke } from "@tauri-apps/api/core";
import type { SessionExecutionDirectoryResult } from "../types";

export async function changeSessionExecutionDirectory(
  sessionId: string,
  cwd: string,
  approvedOutsideSpace: boolean,
): Promise<SessionExecutionDirectoryResult> {
  return invoke<SessionExecutionDirectoryResult>(
    "change_session_execution_directory",
    { sessionId, cwd, approvedOutsideSpace },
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
