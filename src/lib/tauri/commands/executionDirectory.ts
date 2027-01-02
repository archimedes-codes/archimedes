import { invoke } from "@tauri-apps/api/core";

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
