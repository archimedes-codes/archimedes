import { useEffect, useRef, useState, type ReactElement } from "react";
import {
  AlertTriangleIcon,
  ArrowUpRightIcon,
  SearchIcon,
  TrashIcon,
} from "lucide-react";
import type {
  AgentDefinitionReportDto,
  AgentOverride,
  AgentOverrides,
  AppSettings,
  ModelDto,
} from "@/lib/tauri";
import {
  foldAscii,
  orphanedOverrides,
  withOverride,
} from "@/lib/agentOverrides";
import { editedKey, NO_KEYS } from "@/components/agents/agentLabels";
import { useAgentCatalog } from "@/hooks/useAgentCatalog";
import { useAgentOverridesWrites } from "@/hooks/useAgentOverridesWrites";
import { useSessions } from "@/store/sessions";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import { MutedCaption } from "@/components/MutedCaption";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { SettingsDataRow, SettingsGroupCard } from "./primitives";
import { SettingsPageHeader, SettingsSplitView } from "./SettingsLayout";
import { SECTION_HEADERS, type SettingsSection } from "./settingsSections";
import { AgentDetailPane } from "./AgentDetailPane";

interface AgentsSectionProps {
  settings: AppSettings | null;
  models: ModelDto[];
  tools: string[];
  thinkingLevelUnion: string[];
  onNavigate?: (section: SettingsSection) => void;
}

type AgentFilter = "all" | "global" | "space" | "customized";

function bareModel(value: string): string {
  const slash = value.indexOf("/");
  return slash >= 0 ? value.slice(slash + 1) : value;
}

function capitalize(value: string): string {
  return value.length > 0 ? value[0]!.toUpperCase() + value.slice(1) : value;
}

function agentListSubtitle(
  row: AgentDefinitionReportDto,
  stored: AgentOverride | undefined,
): { text: string; isWarning: boolean } {
  if (row.toolsRefused.length > 0) {
    return { text: "Tools restricted", isWarning: true };
  }
  if (stored?.model) {
    return { text: bareModel(stored.model), isWarning: false };
  }
  if (stored?.thinking) {
    return { text: `${capitalize(stored.thinking)} thinking`, isWarning: false };
  }
  if (stored?.tools) {
    return {
      text: `${stored.tools.length} ${stored.tools.length === 1 ? "tool" : "tools"}`,
      isWarning: false,
    };
  }
  if (row.file.model) {
    return { text: bareModel(row.file.model), isWarning: false };
  }
  if (row.file.thinking) {
    return { text: `${capitalize(row.file.thinking)} thinking`, isWarning: false };
  }
  return { text: "Session default", isWarning: false };
}

/**
 * Settings → Agents: master-detail management view.
 * Left pane lets you filter and compare agents at a glance; right pane edits
 * the selected agent with advanced metadata collapsed behind disclosures.
 * Git repository management lives centrally in Settings → Sources.
 */
export default function AgentsSection({
  settings,
  models,
  tools,
  thinkingLevelUnion,
  onNavigate,
}: AgentsSectionProps): ReactElement | null {
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const focusTarget = useSettingsNavigation((s) => s.focusTarget);
  const clearFocusTarget = useSettingsNavigation((s) => s.clearFocusTarget);
  const lastHandledTokenRef = useRef<number | null>(null);
  const rows = useAgentCatalog(activeSpacePath);
  const { rolledBackWrites, patchAgentOverrides } = useAgentOverridesWrites();

  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState<AgentFilter>("all");
  const [selectedName, setSelectedName] = useState<string | null>(null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);
  const [revealedTarget, setRevealedTarget] = useState<{
    agentName: string;
    reveal: string;
    token: number;
  } | null>(null);
  const [edits, setEdits] = useState<{ rolls: number; keys: Set<string> }>(
    () => ({ rolls: 0, keys: new Set() }),
  );

  // Honor search jump targeting a specific agent name.
  useEffect(() => {
    if (focusTarget?.section !== "agents" || !focusTarget.itemId) return;
    if (lastHandledTokenRef.current === focusTarget.token) return;
    const match = rows.find(
      (r) => foldAscii(r.name) === foldAscii(focusTarget.itemId!),
    );
    if (match) {
      lastHandledTokenRef.current = focusTarget.token;
      setSelectedName(match.name);
      setMobileDetailOpen(true);
      setQuery("");
      setFilter("all");
      setRevealedTarget(
        focusTarget.reveal
          ? {
              agentName: match.name,
              reveal: focusTarget.reveal,
              token: focusTarget.token,
            }
          : null,
      );
      if (!focusTarget.controlId) {
        clearFocusTarget();
      }
    }
  }, [focusTarget, rows, clearFocusTarget]);

  if (settings === null) return null;

  const edited: ReadonlySet<string> =
    edits.rolls === rolledBackWrites ? edits.keys : NO_KEYS;

  const noSpaceOpen = activeSpacePath === null;
  const needle = query.trim().toLowerCase();

  const storedFor = (name: string): AgentOverride | undefined =>
    Object.entries(settings.agentOverrides).find(
      ([key]) => foldAscii(key) === foldAscii(name),
    )?.[1];

  const filtered = rows.filter((r) => {
    if (needle !== "") {
      const matchesQuery =
        r.name.toLowerCase().includes(needle) ||
        r.description.toLowerCase().includes(needle);
      if (!matchesQuery) return false;
    }
    if (filter === "global" && r.scope !== "user") return false;
    if (filter === "space" && r.scope !== "space") return false;
    if (filter === "customized") {
      const stored = storedFor(r.name);
      if (
        !stored ||
        (stored.model === undefined &&
          stored.thinking === undefined &&
          stored.tools === undefined)
      ) {
        return false;
      }
    }
    return true;
  });

  const activeRow =
    filtered.find((r) => r.name === selectedName) ?? filtered[0] ?? null;

  const orphans =
    rows.length === 0 || noSpaceOpen
      ? []
      : orphanedOverrides(settings.agentOverrides, rows);

  const enabledTools =
    settings.enabledTools.length === 0 ? null : settings.enabledTools;

  const handlePatch = (
    name: string,
    field: keyof AgentOverride,
    value: string | string[] | undefined,
  ) => {
    const key = editedKey(name, field);
    setEdits((prev) => ({
      rolls: rolledBackWrites,
      keys: new Set(prev.rolls === rolledBackWrites ? prev.keys : NO_KEYS).add(
        key,
      ),
    }));
    void patchAgentOverrides(
      withOverride(settings.agentOverrides, name, field, value),
    );
  };

  const handleReset = (name: string) => {
    setEdits((prev) => {
      const keys = new Set(
        prev.rolls === rolledBackWrites ? prev.keys : NO_KEYS,
      );
      keys.add(editedKey(name, "model"));
      keys.add(editedKey(name, "thinking"));
      keys.add(editedKey(name, "tools"));
      return { rolls: rolledBackWrites, keys };
    });
    const folded = foldAscii(name);
    const next: AgentOverrides = {};
    for (const [key, entry] of Object.entries(settings.agentOverrides)) {
      if (foldAscii(key) !== folded) {
        next[key] = entry;
      }
    }
    void patchAgentOverrides(next);
  };

  const handleRemoveOrphan = (name: string) => {
    const next: AgentOverrides = { ...settings.agentOverrides };
    delete next[name];
    void patchAgentOverrides(next);
  };

  const activeReveal =
    activeRow &&
    revealedTarget &&
    foldAscii(revealedTarget.agentName) === foldAscii(activeRow.name)
      ? { reveal: revealedTarget.reveal, token: revealedTarget.token }
      : focusTarget?.section === "agents" &&
          activeRow &&
          focusTarget.itemId &&
          foldAscii(focusTarget.itemId) === foldAscii(activeRow.name) &&
          focusTarget.reveal
        ? { reveal: focusTarget.reveal, token: focusTarget.token }
        : null;

  return (
    <div className="space-y-5" data-testid="agents-section">
      <SettingsPageHeader
        title={SECTION_HEADERS.agents.title}
        subtitle={SECTION_HEADERS.agents.subtitle}
        actions={
          onNavigate ? (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={() => onNavigate("sources")}
              className="gap-1.5 text-foreground-subtle hover:text-foreground"
            >
              Manage sources
              <ArrowUpRightIcon className="size-3.5" aria-hidden="true" />
            </Button>
          ) : undefined
        }
      />

      {rows.length === 0 ? (
        <SettingsGroupCard>
          <div className="flex flex-col items-start gap-3 px-6 py-7">
            <p className="text-ui-sm text-foreground-subtle">
              No agent definitions found.
              {noSpaceOpen ? " Open a Space or install a Git source to add agents." : ""}
            </p>
            {onNavigate ? (
              <Button
                type="button"
                variant="tonal"
                size="sm"
                onClick={() => onNavigate("sources")}
              >
                Manage sources
              </Button>
            ) : null}
          </div>
        </SettingsGroupCard>
      ) : (
        <SettingsSplitView
          hasSelection={mobileDetailOpen && activeRow !== null}
          onBack={() => setMobileDetailOpen(false)}
          backLabel="All agents"
          listWidthClass="md:w-[270px] lg:w-[300px]"
          list={
            <div className="flex min-h-0 flex-1 flex-col">
              <div className="space-y-2 border-b border-m3-outline-variant/80 p-3">
                <div className="relative">
                  <SearchIcon
                    className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-foreground-subtle"
                    aria-hidden="true"
                  />
                  <Input
                    type="search"
                    value={query}
                    onChange={(e) => setQuery(e.currentTarget.value)}
                    placeholder="Filter agents…"
                    aria-label="Search agents"
                    className="h-8 pl-8 text-ui-sm"
                  />
                </div>
                <div className="flex items-center justify-between gap-2">
                  <Select
                    value={filter}
                    onValueChange={(v) => setFilter(v as AgentFilter)}
                  >
                    <SelectTrigger
                      aria-label="Filter agents by scope"
                      className="h-7 w-32 text-ui-xs"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="all">All ({rows.length})</SelectItem>
                      <SelectItem value="global">Global</SelectItem>
                      <SelectItem value="space">Space</SelectItem>
                      <SelectItem value="customized">Customized</SelectItem>
                    </SelectContent>
                  </Select>
                  {noSpaceOpen ? (
                    <MutedCaption className="truncate">Global only</MutedCaption>
                  ) : null}
                </div>
              </div>

              <div className="flex flex-1 flex-col overflow-y-auto py-1">
                {filtered.length === 0 ? (
                  <div className="px-4 py-6 text-center text-ui-sm text-foreground-subtle">
                    {query.trim() !== ""
                      ? `No agents match "${query}".`
                      : "No agents in this filter."}
                  </div>
                ) : (
                  filtered.map((row) => {
                    const stored = storedFor(row.name);
                    const isSelected = activeRow?.name === row.name;
                    const subtitle = agentListSubtitle(row, stored);
                    return (
                      <button
                        key={row.path}
                        type="button"
                        aria-pressed={isSelected}
                        onClick={() => {
                          setSelectedName(row.name);
                          setRevealedTarget(null);
                          setMobileDetailOpen(true);
                        }}
                        className={cn(
                          "relative flex w-full flex-col gap-0.5 px-4 py-2.5 text-left transition-colors",
                          isSelected
                            ? "bg-m3-secondary-container/70 text-m3-on-secondary-container"
                            : "text-foreground hover:bg-surface-hover",
                        )}
                      >
                        {isSelected ? (
                          <span
                            aria-hidden="true"
                            className="absolute inset-y-1.5 left-0 w-1 rounded-r-full bg-primary"
                          />
                        ) : null}
                        <div className="flex items-center justify-between gap-2">
                          <span className="truncate text-ui-sm font-medium">
                            {row.name}
                          </span>
                          {subtitle.isWarning ? (
                            <AlertTriangleIcon
                              className="size-3.5 shrink-0 text-warning"
                              aria-hidden="true"
                            />
                          ) : null}
                        </div>
                        <span
                          className={cn(
                            "truncate text-ui-xs",
                            subtitle.isWarning
                              ? "text-warning"
                              : isSelected
                                ? "text-m3-on-secondary-container/80"
                                : "text-foreground-subtle",
                          )}
                        >
                          {subtitle.text}
                        </span>
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          }
          detail={
            activeRow ? (
              <AgentDetailPane
                row={activeRow}
                needle={needle}
                stored={storedFor(activeRow.name)}
                models={models}
                providers={settings.providers}
                thinkingLevelUnion={thinkingLevelUnion}
                tools={tools}
                enabledTools={enabledTools}
                edited={edited}
                reveal={activeReveal?.reveal}
                revealToken={activeReveal?.token}
                onPatch={handlePatch}
                onReset={handleReset}
              />
            ) : (
              <div className="flex flex-1 items-center justify-center p-8 text-ui-sm text-foreground-subtle">
                Select an agent to view or override its configuration.
              </div>
            )
          }
        />
      )}

      {orphans.length > 0 ? (
        <SettingsGroupCard>
          <SettingsDataRow className="px-5 py-3.5">
            <div className="space-y-2">
              <div className="text-ui-sm font-medium text-foreground">
                Stale overrides
              </div>
              <MutedCaption as="p">
                These overrides no longer match a discovered agent definition.
              </MutedCaption>
              <div className="flex flex-col gap-1">
                {orphans.map((name) => (
                  <div
                    key={name}
                    className="flex min-w-0 items-center justify-between gap-2 rounded-lg bg-surface px-3 py-1.5 text-ui-sm"
                  >
                    <span className="min-w-0 flex-1 truncate font-medium text-foreground-subtle">
                      {name}
                    </span>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      aria-label={`Remove ${name} override`}
                      onClick={() => handleRemoveOrphan(name)}
                    >
                      <TrashIcon className="size-3.5" />
                    </Button>
                  </div>
                ))}
              </div>
            </div>
          </SettingsDataRow>
        </SettingsGroupCard>
      ) : null}
    </div>
  );
}
