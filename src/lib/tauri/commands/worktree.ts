import { invoke } from "@tauri-apps/api/core";

export interface SessionWorktreeResult {
  sessionId: string;
  cwd: string;
  branch: string;
  created: boolean;
  outsideSpace: boolean;
}

/** Create or safely reuse a local worktree; entering it is a separate action. */
export async function createSessionWorktree(
  sessionId: string,
  name: string,
  branch: string,
): Promise<SessionWorktreeResult> {
  return invoke<SessionWorktreeResult>("create_session_worktree", {
    sessionId,
    name,
    branch,
  });
}
