/**
 * Git-backed skill remote management: install, update, list, and remove
 * skill/agent/workflow repositories synced into `~/.agents/skills/`,
 * `~/.agents/agents/`, and `~/.agents/workflows/`.
 *
 * NOTHING outside `src/lib/tauri/` imports this file — `src/lib/tauri.ts` is the
 * only public surface (`src/lib/tauriBarrel.test.ts` enforces it).
 */

import { invoke } from "@tauri-apps/api/core";
import type { SkillRemoteDto } from "../types";

/** List all installed Git skill remotes. */
export async function listSkillRemotes(): Promise<SkillRemoteDto[]> {
  return invoke<SkillRemoteDto[]>("list_skill_remotes");
}

/** Clone a Git remote (full URL or `owner/repo` shorthand) and sync its skills/agents/workflows into `~/.agents/`. */
export async function installSkillRemote(
  url: string,
  branch?: string | null,
): Promise<SkillRemoteDto> {
  return invoke<SkillRemoteDto>("install_skill_remote", {
    url,
    branch: branch ?? null,
  });
}

/** Pull the latest commit for an installed Git skill remote and re-sync its skills/agents/workflows. */
export async function updateSkillRemote(id: string): Promise<SkillRemoteDto> {
  return invoke<SkillRemoteDto>("update_skill_remote", { id });
}

/** Remove an installed Git skill remote and delete skills/agents/workflows owned solely by it. */
export async function removeSkillRemote(id: string): Promise<void> {
  return invoke("remove_skill_remote", { id });
}
