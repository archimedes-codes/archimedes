import { invoke } from "@tauri-apps/api/core";

export interface SpaceSyncLink {
  spacePath: string;
  syncKey: string;
  gitRemote: string | null;
  isWorktree: boolean;
  updatedAt: number;
}

export async function leverListSpaceLinks(): Promise<SpaceSyncLink[]> {
  return invoke<SpaceSyncLink[]>("lever_list_space_links");
}

export async function leverSetSpaceSyncKey(
  spacePath: string,
  syncKey: string,
): Promise<SpaceSyncLink> {
  return invoke<SpaceSyncLink>("lever_set_space_sync_key", { spacePath, syncKey });
}
