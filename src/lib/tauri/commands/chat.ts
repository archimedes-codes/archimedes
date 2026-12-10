/**
 * Chat Client Mode session commands (ADR 0135) — the third narrowed session tenant.
 *
 * Neither session command takes a path: a Chat Session owns its cwd
 * (`<app_data_dir>/chat-workspace/`), so the tenant decides where it runs and the
 * wire carries nothing about it. `chat_list_sessions` is app-wide and takes no
 * argument either, for the same reason — a Chat session belongs to no Space.
 */

import { invoke } from "@tauri-apps/api/core";
import type { ChatSessionRecord, SessionInfo } from "../types";

export async function chatStartSession(): Promise<SessionInfo> {
  return invoke<SessionInfo>("chat_start_session");
}

export async function chatResumeSession(sessionId: string): Promise<SessionInfo> {
  return invoke<SessionInfo>("chat_resume_session", { sessionId });
}

export async function chatListSessions(): Promise<ChatSessionRecord[]> {
  return invoke<ChatSessionRecord[]>("chat_list_sessions");
}

export async function chatEnsureScratchpadSession(): Promise<SessionInfo> {
  return invoke<SessionInfo>("chat_ensure_scratchpad_session");
}

export async function chatPromoteScratchpadSession(
  sessionId: string,
): Promise<void> {
  return invoke<void>("chat_promote_scratchpad_session", { sessionId });
}
