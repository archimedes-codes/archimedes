import { invoke } from "@tauri-apps/api/core";

export interface GitDiffStat {
  additions: number;
  deletions: number;
  files: number;
}

export interface GitSummary {
  branch: string;
  isWorktree: boolean;
  worktreeName: string | null;
  staged: GitDiffStat;
  unstaged: GitDiffStat;
  untracked: number;
}

export async function getGitSummary(
  spacePath: string,
): Promise<GitSummary | null> {
  return invoke<GitSummary | null>("get_git_summary", { spacePath });
}
