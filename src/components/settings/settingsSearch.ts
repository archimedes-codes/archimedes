import type { AppSettings, SkillInfo } from "@/lib/tauri";
import type { SettingsFocusTarget } from "@/store/settingsNavigation";
import { SETTINGS_SEARCH_INDEX } from "./settingsSearchIndex";

export interface SearchableAgent {
  name: string;
  description: string;
  scope: "user" | "space";
  file?: { model: string | null; thinking: string | null };
  effective?: { model: string | null; thinking: string | null };
  filePermission?: { tools: readonly unknown[] } | null;
}

export type SearchResultGroupId =
  | "settings"
  | "agent-overrides"
  | "connections"
  | "mcp"
  | "skills";

export interface SettingsSearchResult {
  key: string;
  group: SearchResultGroupId;
  label: string;
  /** Right-hand contextual value or destination section name (e.g. "Models", "High"). */
  meta: string;
  target: Omit<SettingsFocusTarget, "token">;
}

export interface SettingsSearchGroup {
  id: SearchResultGroupId;
  label: string;
  results: SettingsSearchResult[];
}

const GROUP_LABELS: Record<SearchResultGroupId, string> = {
  settings: "Settings",
  "agent-overrides": "Agent overrides",
  connections: "Connections",
  mcp: "MCP servers",
  skills: "Skills",
};

function matchesTerms(haystack: string, terms: readonly string[]): boolean {
  const lower = haystack.toLowerCase();
  return terms.every((term) => lower.includes(term));
}

/**
 * Pure global Settings search across static settings, live agent overrides &
 * discovered agents, model connections (providers + external harnesses),
 * configured MCP servers, and discovered skills.
 */
export function searchSettings({
  query,
  settings,
  agents,
  skills,
  platform,
}: {
  query: string;
  settings: AppSettings | null;
  agents: readonly SearchableAgent[];
  skills: readonly SkillInfo[];
  platform?: string | null;
}): SettingsSearchGroup[] {
  const trimmed = query.trim().toLowerCase();
  if (trimmed === "") return [];
  const terms = trimmed.split(/\s+/).filter(Boolean);

  const settingsResults: SettingsSearchResult[] = [];
  for (const entry of SETTINGS_SEARCH_INDEX) {
    if (entry.platform === "linux" && platform !== "linux") continue;
    const haystack = [
      entry.label,
      entry.sectionLabel,
      ...entry.keywords,
    ].join(" ");
    if (!matchesTerms(haystack, terms)) continue;
    settingsResults.push({
      key: `setting:${entry.id}`,
      group: "settings",
      label: entry.label,
      meta: entry.sectionLabel,
      target: {
        section: entry.section,
        ...(entry.sectionOnly ? {} : { controlId: entry.id }),
        reveal: entry.reveal,
      },
    });
  }

  // Agent overrides & discovered agents:
  // Searching "thinking" surfaces every agent with a thinking override (showing
  // its value like "High" / "Medium"), and searching an agent name or model
  // surfaces that agent directly.
  const agentResults: SettingsSearchResult[] = [];
  const seenAgents = new Set<string>();
  const overrides = settings?.agentOverrides ?? {};

  for (const [agentName, override] of Object.entries(overrides)) {
    const lowerName = agentName.toLowerCase();
    const parts: string[] = [agentName];
    if (override.model) parts.push("model", override.model);
    if (override.thinking) parts.push("thinking", "reasoning", override.thinking);
    if (override.tools) parts.push("tools", ...override.tools);
    if (!matchesTerms(parts.join(" "), terms)) continue;

    seenAgents.add(lowerName);
    const matchedThinking =
      override.thinking &&
      (terms.some((t) => "thinking".includes(t) || "reasoning".includes(t)) ||
        terms.every((t) => override.thinking!.toLowerCase().includes(t)));
    const matchedTools =
      override.tools &&
      terms.some(
        (t) =>
          "tools".includes(t) ||
          override.tools!.some((tool) => tool.toLowerCase().includes(t)),
      );
    const meta = matchedThinking
      ? capitalize(override.thinking!)
      : override.model
        ? bareModelName(override.model)
        : override.thinking
          ? `${capitalize(override.thinking)} thinking`
          : override.tools
            ? `${override.tools.length} tools`
            : "Customized";

    agentResults.push({
      key: `agent-override:${agentName}`,
      group: "agent-overrides",
      label: agentName,
      meta,
      target: {
        section: "agents",
        itemId: agentName,
        controlId: matchedThinking
          ? "agents.thinking"
          : matchedTools
            ? "agents.tools"
            : override.model
              ? "agents.model"
              : undefined,
        reveal: matchedTools ? "tools" : undefined,
      },
    });
  }

  for (const agent of agents) {
    if (seenAgents.has(agent.name.toLowerCase())) continue;
    const modelText = agent.effective?.model ?? agent.file?.model ?? "";
    const thinkingText = agent.effective?.thinking ?? agent.file?.thinking ?? "";
    const hasFilePermissions = Boolean(
      agent.filePermission && agent.filePermission.tools.length > 0,
    );
    const haystack = [
      agent.name,
      agent.description,
      modelText,
      agent.file?.model ?? "",
      thinkingText,
      agent.file?.thinking ?? "",
      thinkingText ? "thinking reasoning" : "",
      hasFilePermissions ? "file permissions" : "",
    ].join(" ");
    if (!matchesTerms(haystack, terms)) continue;

    const wantsPermissions =
      hasFilePermissions && terms.some((t) => "permissions".includes(t));
    agentResults.push({
      key: `agent:${agent.name}`,
      group: "agent-overrides",
      label: agent.name,
      meta: agent.scope === "user" ? "Global" : "Space",
      target: {
        section: "agents",
        itemId: agent.name,
        reveal: wantsPermissions ? "file-permissions" : undefined,
      },
    });
  }

  // Model connections: providers + external ACP harnesses
  const connectionResults: SettingsSearchResult[] = [];
  if (settings) {
    for (const provider of settings.providers) {
      const haystack = [
        provider.name,
        provider.id,
        provider.baseUrl,
        provider.api,
        provider.authMode ?? "api_key",
        "provider",
      ].join(" ");
      if (!matchesTerms(haystack, terms)) continue;
      connectionResults.push({
        key: `provider:${provider.id}`,
        group: "connections",
        label: provider.name || provider.id,
        meta: "Provider",
        target: {
          section: "models",
          itemId: `provider:${provider.id}`,
        },
      });
    }
    for (const harness of settings.externalHarnesses ?? []) {
      const haystack = [
        harness.name,
        harness.id,
        harness.command,
        "external harness acp",
        harness.autoApprove ? "auto-approve auto approve" : "",
      ].join(" ");
      if (!matchesTerms(haystack, terms)) continue;
      connectionResults.push({
        key: `harness:${harness.id}`,
        group: "connections",
        label: harness.name || harness.id,
        meta: harness.autoApprove ? "Auto-approve on" : "External harness",
        target: {
          section: "models",
          itemId: `harness:${harness.id}`,
        },
      });
    }
  }

  // Configured MCP servers
  const mcpResults: SettingsSearchResult[] = [];
  if (settings) {
    for (const [name, entry] of Object.entries(settings.mcpServers)) {
      const haystack = [
        name,
        entry.url ?? "",
        entry.command ?? "",
        entry.auth ? "oauth" : "",
        "mcp",
      ].join(" ");
      if (!matchesTerms(haystack, terms)) continue;
      mcpResults.push({
        key: `mcp:${name}`,
        group: "mcp",
        label: name,
        meta: entry.url ? "HTTP" : "stdio",
        target: {
          section: "mcp",
          itemId: name,
          controlId: `mcp.server.${name}`,
        },
      });
    }
  }

  // Discovered skills
  const skillResults: SettingsSearchResult[] = [];
  for (const skill of skills) {
    const haystack = [
      skill.name,
      skill.description,
      skill.scope === "user" ? "global" : "space",
      skill.disableModelInvocation ? "manual only" : "",
    ].join(" ");
    if (!matchesTerms(haystack, terms)) continue;
    skillResults.push({
      key: `skill:${skill.path}`,
      group: "skills",
      label: skill.name,
      meta: skill.scope === "user" ? "Global" : "Space",
      target: {
        section: "skills",
        itemId: skill.name,
      },
    });
  }

  const groups: SettingsSearchGroup[] = [];
  const pushGroup = (id: SearchResultGroupId, results: SettingsSearchResult[]) => {
    if (results.length > 0) {
      groups.push({ id, label: GROUP_LABELS[id], results: results.slice(0, 8) });
    }
  };

  pushGroup("settings", settingsResults);
  pushGroup("agent-overrides", agentResults);
  pushGroup("connections", connectionResults);
  pushGroup("mcp", mcpResults);
  pushGroup("skills", skillResults);

  return groups;
}

function capitalize(value: string): string {
  if (value.length === 0) return value;
  return value[0]!.toUpperCase() + value.slice(1);
}

function bareModelName(value: string): string {
  const slash = value.indexOf("/");
  return slash >= 0 ? value.slice(slash + 1) : value;
}
