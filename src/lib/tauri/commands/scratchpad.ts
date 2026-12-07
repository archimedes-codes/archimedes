/**
 * Ephemeral per-Space Scratchpad session commands.
 */

import { invoke } from "@tauri-apps/api/core";
import type { SessionInfo } from "../types";

export async function scratchpadStartSession(
  spacePath: string,
): Promise<SessionInfo> {
  return invoke<SessionInfo>("scratchpad_start_session", { spacePath });
}

export async function scratchpadClearSession(sessionId: string): Promise<void> {
  return invoke<void>("scratchpad_clear_session", { sessionId });
}

export async function scratchpadPromoteSession(
  sessionId: string,
): Promise<string> {
  return invoke<string>("scratchpad_promote_session", { sessionId });
}
