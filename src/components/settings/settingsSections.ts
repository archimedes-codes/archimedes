import type { LucideIcon } from "lucide-react";
import {
  BellIcon,
  BotIcon,
  CloudUploadIcon,
  Code2Icon,
  CpuIcon,
  DownloadIcon,
  FolderXIcon,
  GitBranchIcon,
  GlobeIcon,
  LayersIcon,
  MessageSquareIcon,
  PaletteIcon,
  PowerIcon,
  ServerIcon,
  Settings2Icon,
  ShieldCheckIcon,
  WandSparklesIcon,
  WrenchIcon,
} from "lucide-react";

/**
 * The canonical Settings section discriminator, ordered across five groups:
 * Preferences → Workspace → AI & Models → Tools & Access → System.
 *
 * Existing slugs (`general`, `appearance`, `models`, `agents`, `skills`, `mcp`,
 * `web-search`, `modes`, `permissions`, `chat`, `sessions`, `updates`, `sync`)
 * stay stable so persisted deep links and `requestSettingsSection` calls never
 * break. Five new dedicated sections (`notifications`, `startup`, `spaces`,
 * `sources`, `tools`) break up the old dumping grounds.
 */
export type SettingsSection =
  | "general"
  | "appearance"
  | "notifications"
  | "startup"
  | "modes"
  | "spaces"
  | "chat"
  | "models"
  | "agents"
  | "skills"
  | "sources"
  | "tools"
  | "mcp"
  | "web-search"
  | "permissions"
  | "sync"
  | "sessions"
  | "updates";

export const SETTINGS_SECTION_IDS: ReadonlySet<string> = new Set<SettingsSection>([
  "general",
  "appearance",
  "notifications",
  "startup",
  "modes",
  "spaces",
  "chat",
  "models",
  "agents",
  "skills",
  "sources",
  "tools",
  "mcp",
  "web-search",
  "permissions",
  "sync",
  "sessions",
  "updates",
]);

export function isSettingsSection(value: string): value is SettingsSection {
  return SETTINGS_SECTION_IDS.has(value);
}

export interface SidebarGroup {
  label: string;
  items: readonly {
    id: SettingsSection;
    label: string;
    icon: LucideIcon;
  }[];
}

export const SIDEBAR_GROUPS: readonly SidebarGroup[] = [
  {
    label: "Preferences",
    items: [
      { id: "general", label: "General", icon: Settings2Icon },
      { id: "appearance", label: "Appearance", icon: PaletteIcon },
      { id: "notifications", label: "Notifications", icon: BellIcon },
      { id: "startup", label: "Startup & behaviour", icon: PowerIcon },
    ],
  },
  {
    label: "Workspace",
    items: [
      { id: "modes", label: "Modes", icon: LayersIcon },
      { id: "spaces", label: "Spaces", icon: Code2Icon },
      { id: "chat", label: "Chat", icon: MessageSquareIcon },
    ],
  },
  {
    label: "AI & Models",
    items: [
      { id: "models", label: "Models", icon: CpuIcon },
      { id: "agents", label: "Agents", icon: BotIcon },
      { id: "skills", label: "Skills", icon: WandSparklesIcon },
      { id: "sources", label: "Sources", icon: GitBranchIcon },
    ],
  },
  {
    label: "Tools & Access",
    items: [
      { id: "tools", label: "Tools", icon: WrenchIcon },
      { id: "mcp", label: "MCP servers", icon: ServerIcon },
      { id: "web-search", label: "Web search", icon: GlobeIcon },
      { id: "permissions", label: "Permissions", icon: ShieldCheckIcon },
    ],
  },
  {
    label: "System",
    items: [
      { id: "sync", label: "Sync", icon: CloudUploadIcon },
      { id: "sessions", label: "Detached sessions", icon: FolderXIcon },
      { id: "updates", label: "Updates & about", icon: DownloadIcon },
    ],
  },
];

export const SECTION_HEADERS: Record<
  SettingsSection,
  { title: string; subtitle: string; label: string }
> = {
  general: {
    title: "General",
    subtitle: "Session naming and onboarding setup.",
    label: "General",
  },
  appearance: {
    title: "Appearance",
    subtitle: "Theme, colour palette, typography, and motion.",
    label: "Appearance",
  },
  notifications: {
    title: "Notifications",
    subtitle: "Attention alerts, wait delays, and cue sounds.",
    label: "Notifications",
  },
  startup: {
    title: "Startup & behaviour",
    subtitle: "Tray behaviour, login autostart, and platform compatibility.",
    label: "Startup & behaviour",
  },
  modes: {
    title: "Modes",
    subtitle: "Workspace modes, switcher order, and launch defaults.",
    label: "Modes",
  },
  spaces: {
    title: "Spaces",
    subtitle: "Coding workspace trust defaults and quick access to Space policies.",
    label: "Spaces",
  },
  chat: {
    title: "Chat",
    subtitle: "Chat model defaults, capabilities, and saved memories.",
    label: "Chat",
  },
  models: {
    title: "Models",
    subtitle: "Session defaults, model providers, and external ACP harnesses.",
    label: "Models",
  },
  agents: {
    title: "Agents",
    subtitle: "Inspect discovered agent definitions and manage overrides.",
    label: "Agents",
  },
  skills: {
    title: "Skills",
    subtitle: "Browse installed skills, invocation modes, and sources.",
    label: "Skills",
  },
  sources: {
    title: "Sources",
    subtitle: "Install and update Git repositories for skills, agents, and workflows.",
    label: "Sources",
  },
  tools: {
    title: "Tools",
    subtitle: "Choose which built-in tools new sessions start with.",
    label: "Tools",
  },
  mcp: {
    title: "MCP servers",
    subtitle: "Connect external Model Context Protocol tools.",
    label: "MCP servers",
  },
  "web-search": {
    title: "Web search",
    subtitle: "Search provider credentials, routing order, and proxy.",
    label: "Web search",
  },
  permissions: {
    title: "Permissions",
    subtitle: "Compare and configure Coding Spaces and Chat access policies.",
    label: "Permissions",
  },
  sync: {
    title: "Sync",
    subtitle: "Pair a Lever server, enrol encryption, and sync across devices.",
    label: "Sync",
  },
  sessions: {
    title: "Detached sessions",
    subtitle: "Stored sessions whose Space tab is currently closed.",
    label: "Detached sessions",
  },
  updates: {
    title: "Updates & about",
    subtitle: "Installed version, automatic checks, and release notes.",
    label: "Updates & about",
  },
};
