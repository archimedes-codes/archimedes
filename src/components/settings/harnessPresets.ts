import type { ExternalHarnessConfig } from "@/lib/tauri";

export const ANTIGRAVITY_PRESET: ExternalHarnessConfig = {
  id: "antigravity",
  name: "Antigravity",
  command: "agy",
  args: ["acp"],
  env: {},
  enabled: true,
  autoApprove: false,
  models: [],
};
