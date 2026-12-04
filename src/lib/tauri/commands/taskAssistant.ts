/**
 * Per-Space Task Assistant sidecar session commands.
 */

import { invoke } from "@tauri-apps/api/core";
import type { SessionInfo, TaskAssistantSessionRecord } from "../types";

export async function taskAssistantStartSession(
  spacePath: string,
): Promise<SessionInfo> {
  return invoke<SessionInfo>("task_assistant_start_session", { spacePath });
}

export async function taskAssistantResumeSession(
  sessionId: string,
): Promise<SessionInfo> {
  return invoke<SessionInfo>("task_assistant_resume_session", { sessionId });
}

export async function taskAssistantListSessions(
  spacePath: string,
): Promise<TaskAssistantSessionRecord[]> {
  return invoke<TaskAssistantSessionRecord[]>("task_assistant_list_sessions", {
    spacePath,
  });
}
