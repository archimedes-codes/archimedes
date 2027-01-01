import type { SettingsSection } from "./settingsSections";

export interface SettingIndexEntry {
  id: string;
  label: string;
  section: SettingsSection;
  sectionLabel: string;
  keywords: readonly string[];
  reveal?: string;
  /** Pure section-level entry with no specific control to highlight. */
  sectionOnly?: boolean;
  /** Restrict entry to a specific OS platform (`"linux"`). */
  platform?: "linux";
}

/**
 * First-class global search catalog for every static control across all 18
 * Settings sections. Dynamic items (agent overrides, providers, harnesses,
 * MCP servers, skills) are merged in `settingsSearch.ts`.
 */
export const SETTINGS_SEARCH_INDEX: readonly SettingIndexEntry[] = [
  // PREFERENCES -> General
  {
    id: "general.sessionNamingEnabled",
    label: "Name sessions automatically",
    section: "general",
    sectionLabel: "General",
    keywords: ["title", "naming", "auto", "session name", "rename"],
  },
  {
    id: "general.sessionNamingModel",
    label: "Session naming model",
    section: "general",
    sectionLabel: "General",
    keywords: ["title", "model", "naming", "session name"],
  },
  {
    id: "general.onboarding",
    label: "Run onboarding",
    section: "general",
    sectionLabel: "General",
    keywords: ["setup", "wizard", "first run", "welcome", "guide"],
  },

  // PREFERENCES -> Appearance
  {
    id: "appearance.theme",
    label: "Theme",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["dark", "light", "system", "mode", "colour", "color"],
  },
  {
    id: "appearance.palette",
    label: "Palette",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["colours", "colors", "dracula", "catppuccin", "everforest", "ayu", "kanagawa", "rose pine", "material", "skin"],
  },
  {
    id: "appearance.fontSize",
    label: "Font size",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["text size", "zoom", "scale", "typography", "px"],
  },
  {
    id: "appearance.uiFont",
    label: "UI font",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["font family", "sans", "serif", "noto", "typography"],
  },
  {
    id: "appearance.codeFont",
    label: "Code font",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["monospace", "mono", "fira", "jetbrains", "typography"],
  },
  {
    id: "appearance.spinnerStyle",
    label: "Thinking spinner",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["braille", "loader", "loading", "animation", "working indicator"],
  },
  {
    id: "appearance.emptyStateAnimation",
    label: "Empty-session animation",
    section: "appearance",
    sectionLabel: "Appearance",
    keywords: ["film", "motion", "reduced motion", "static", "off", "webgl"],
  },

  // PREFERENCES -> Notifications
  {
    id: "notifications.attentionAlertsEnabled",
    label: "Alert when the app is waiting on you",
    section: "notifications",
    sectionLabel: "Notifications",
    keywords: ["attention", "notification", "desktop alert", "waiting", "bell"],
  },
  {
    id: "notifications.attentionAlertDelaySecs",
    label: "Delay before alerting",
    section: "notifications",
    sectionLabel: "Notifications",
    keywords: ["countdown", "seconds", "wait", "timeout", "attention"],
  },
  {
    id: "notifications.attentionAlertSound",
    label: "Alert sound",
    section: "notifications",
    sectionLabel: "Notifications",
    keywords: ["audio", "chime", "pop", "cue", "preview", "mute", "ringtone"],
  },

  // PREFERENCES -> Startup & behaviour
  {
    id: "startup.closeToTray",
    label: "Hide to tray instead of quitting",
    section: "startup",
    sectionLabel: "Startup & behaviour",
    keywords: ["close", "system tray", "minimise", "minimize", "quit", "background"],
  },
  {
    id: "startup.startAtLogin",
    label: "Start at login",
    section: "startup",
    sectionLabel: "Startup & behaviour",
    keywords: ["autostart", "boot", "launch", "login", "startup"],
  },
  {
    id: "startup.linuxDisplayBackend",
    label: "Display backend",
    section: "startup",
    sectionLabel: "Startup & behaviour",
    keywords: ["wayland", "x11", "xwayland", "gdk", "linux", "invisible", "amd"],
    platform: "linux",
  },
  {
    id: "startup.linuxWebkitRenderer",
    label: "WebKit renderer",
    section: "startup",
    sectionLabel: "Startup & behaviour",
    keywords: ["dmabuf", "gpu", "nvidia", "shm", "webkit", "linux", "blank"],
    platform: "linux",
  },
  {
    id: "startup.linuxDisableCompositing",
    label: "Disable WebKit compositing",
    section: "startup",
    sectionLabel: "Startup & behaviour",
    keywords: ["compositing", "webkit", "linux", "blank window"],
    platform: "linux",
  },

  // WORKSPACE -> Modes
  {
    id: "modes.workspaceModes",
    label: "Workspace modes",
    section: "modes",
    sectionLabel: "Modes",
    keywords: ["primary mode", "order", "switcher", "launch", "chat", "spaces", "hide chat"],
  },

  // WORKSPACE -> Spaces
  {
    id: "spaces.defaultTrustNewSpaces",
    label: "Trust new Spaces by default",
    section: "spaces",
    sectionLabel: "Spaces",
    keywords: ["trust", "skip prompts", "auto approve", "new space", "workspace"],
  },

  // WORKSPACE -> Chat
  {
    id: "chat.defaultModel",
    label: "Default Chat model",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["model", "chat", "llm", "provider"],
  },
  {
    id: "chat.defaultThinkingLevel",
    label: "Default Chat thinking level",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["thinking", "reasoning", "effort", "depth", "chat"],
  },
  {
    id: "chat.allowFileEdits",
    label: "Allow file editing",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["write", "edit", "files", "chat capabilities"],
  },
  {
    id: "chat.allowShell",
    label: "Allow shell commands",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["bash", "terminal", "shell", "commands", "chat capabilities"],
  },
  {
    id: "chat.allowCodemode",
    label: "Allow Code Mode",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["codemode", "scripts", "python", "chat capabilities"],
  },
  {
    id: "chat.allowSubagents",
    label: "Allow subagents",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["delegate", "agents", "subagents", "chat capabilities"],
  },
  {
    id: "chat.allowMcp",
    label: "Allow MCP servers",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["mcp", "tools", "chat capabilities"],
  },
  {
    id: "chat.memoryEnabled",
    label: "Chat memory",
    section: "chat",
    sectionLabel: "Chat",
    keywords: ["memories", "remember", "digest", "recall"],
  },

  // AI & MODELS -> Models
  {
    id: "models.defaultModel",
    label: "Default model",
    section: "models",
    sectionLabel: "Models",
    keywords: ["model", "llm", "session default", "provider"],
  },
  {
    id: "models.defaultThinkingLevel",
    label: "Default thinking level",
    section: "models",
    sectionLabel: "Models",
    keywords: ["thinking", "reasoning", "effort", "depth"],
  },
  {
    id: "general.autoCompactThresholdTokens",
    label: "Auto-compact threshold",
    section: "general",
    sectionLabel: "General",
    keywords: ["compaction", "compact", "context", "tokens", "threshold", "automatic"],
  },
  {
    id: "models.connections",
    label: "Providers & external harnesses",
    section: "models",
    sectionLabel: "Models",
    keywords: ["api key", "openai", "anthropic", "litellm", "acp", "antigravity", "auto-approve", "oauth", "oidc", "budget", "spend"],
  },

  // AI & MODELS -> Agents / Skills / Sources
  {
    id: "agents.list",
    label: "Agent definitions & overrides",
    section: "agents",
    sectionLabel: "Agents",
    keywords: ["subagent", "agent", "override", "system prompt", "file permissions"],
    sectionOnly: true,
  },
  {
    id: "skills.list",
    label: "Installed skills",
    section: "skills",
    sectionLabel: "Skills",
    keywords: ["skill", "mention", "manual only", "shadowed"],
    sectionOnly: true,
  },
  {
    id: "sources.list",
    label: "Git sources",
    section: "sources",
    sectionLabel: "Sources",
    keywords: ["git", "remote", "repository", "starter kit", "workflows", "install", "update"],
    sectionOnly: true,
  },

  // TOOLS & ACCESS -> Tools
  {
    id: "tools.enabledTools",
    label: "Enabled tools",
    section: "tools",
    sectionLabel: "Tools",
    keywords: ["tools", "bash", "read", "edit", "write", "grep", "glob", "host tools"],
  },

  // TOOLS & ACCESS -> MCP servers
  {
    id: "mcp.servers",
    label: "MCP servers",
    section: "mcp",
    sectionLabel: "MCP servers",
    keywords: ["model context protocol", "http", "stdio", "oauth", "server", "external tools"],
  },

  // TOOLS & ACCESS -> Web search
  {
    id: "web-search.defaultProvider",
    label: "Default search provider",
    section: "web-search",
    sectionLabel: "Web search",
    keywords: ["brave", "tavily", "perplexity", "searxng", "keenable", "duckduckgo", "specstream", "web_search"],
  },
  {
    id: "web-search.proxy",
    label: "Web proxy",
    section: "web-search",
    sectionLabel: "Web search",
    keywords: ["http_proxy", "https_proxy", "proxy", "network"],
  },

  // TOOLS & ACCESS -> Permissions
  {
    id: "permissions.spacesReads",
    label: "Spaces reads policy",
    section: "permissions",
    sectionLabel: "Permissions",
    keywords: ["read", "sandbox", "sandboxed", "ask", "allow", "file access", "boundary"],
  },
  {
    id: "permissions.spacesWrites",
    label: "Spaces writes policy",
    section: "permissions",
    sectionLabel: "Permissions",
    keywords: ["write", "edit", "sandbox", "sandboxed", "ask", "allow", "protected"],
  },
  {
    id: "permissions.spacesShell",
    label: "Spaces shell policy",
    section: "permissions",
    sectionLabel: "Permissions",
    keywords: ["bash", "shell", "landlock", "sandbox", "sandboxed", "ask", "allow"],
  },
  {
    id: "permissions.rules",
    label: "File access rules",
    section: "permissions",
    sectionLabel: "Permissions",
    keywords: ["allow", "deny", "path rule", "permissions", "file tools"],
  },
  {
    id: "permissions.chatPolicy",
    label: "Chat permissions",
    section: "permissions",
    sectionLabel: "Permissions",
    keywords: ["chat", "reads", "writes", "shell", "sandbox", "policy"],
  },

  // SYSTEM -> Sync / Detached sessions / Updates & about
  {
    id: "sync.lever",
    label: "Lever sync & encryption",
    section: "sync",
    sectionLabel: "Sync",
    keywords: ["pair", "enrol", "password", "vault", "backup", "cloud", "sync"],
  },
  {
    id: "sessions.detached",
    label: "Detached sessions",
    section: "sessions",
    sectionLabel: "Detached sessions",
    keywords: ["closed space", "reopen", "clear all", "stored", "archived", "history"],
  },
  {
    id: "updates.check",
    label: "Check for updates",
    section: "updates",
    sectionLabel: "Updates & about",
    keywords: ["version", "release notes", "upgrade", "automatic updates", "about"],
  },
];
