import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import type { KeyboardEvent, ReactElement } from "react";
import { SearchIcon, XIcon } from "lucide-react";

import { MutedCaption } from "@/components/MutedCaption";
import { cn } from "@/components/lib/utils";
import {
  listAgentDefinitionReports,
  listSkills,
  type AgentDefinitionReportDto,
  type SkillInfo,
} from "@/lib/tauri";
import {
  getUpdatePending,
  subscribe as subscribeUpdateStore,
} from "@/lib/updateStore";
import { useSessions } from "@/store/sessions";
import { useSettings } from "@/store/settings";
import { useSettingsNavigation } from "@/store/settingsNavigation";
import { SettingsSidebarButton } from "./primitives";
import {
  SIDEBAR_GROUPS,
  type SettingsSection,
} from "./settingsSections";
import { searchSettings, type SettingsSearchResult } from "./settingsSearch";

export { isSettingsSection, type SettingsSection } from "./settingsSections";

/** The whole navigation rail as DATA — group label then its rows, in order. */
export const SIDEBAR_GROUPS_DATA = SIDEBAR_GROUPS;

export interface SettingsSidebarProps {
  section: SettingsSection;
  onSelectSection: (section: SettingsSection) => void;
  platform?: string | null;
}

/**
 * The Settings navigation rail — mounted inside `LeftSidebarShell` under the
 * `ModeSwitcher` (matching `SpacesList` and `ChatSidebar`) so opening Settings
 * never renders two sidebars side by side.
 *
 * Hosts a first-class global Settings search input at the top. When empty, the
 * five navigation groups render normally; when typing, live grouped results
 * (Settings, Agent overrides, Connections, MCP servers, Skills) replace the
 * list and selecting any result jumps straight to that control.
 */
export default function SettingsSidebar({
  section,
  onSelectSection,
  platform,
}: SettingsSidebarProps): ReactElement {
  const updatePending = useSyncExternalStore(
    subscribeUpdateStore,
    getUpdatePending,
  );
  const settings = useSettings((s) => s.settings);
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const searchQuery = useSettingsNavigation((s) => s.searchQuery);
  const setSearchQuery = useSettingsNavigation((s) => s.setSearchQuery);
  const jumpTo = useSettingsNavigation((s) => s.jumpTo);
  const clearFocusTarget = useSettingsNavigation((s) => s.clearFocusTarget);
  const storePlatform = useSettingsNavigation((s) => s.platform);
  const resolvedPlatform = platform ?? storePlatform;

  const [agents, setAgents] = useState<AgentDefinitionReportDto[]>([]);
  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [activeIndex, setActiveIndex] = useState(0);

  const isSearching = searchQuery.trim() !== "";

  // Drop stale discovery catalogs when switching spaces even if search is closed.
  useEffect(() => {
    setAgents([]);
    setSkills([]);
  }, [activeSpacePath]);

  // Lazy-fetch dynamic discovery catalogs ONLY once the user actually starts
  // searching so mounting Settings fires zero extra IPC calls.
  useEffect(() => {
    if (!isSearching) return;
    let cancelled = false;
    listAgentDefinitionReports(activeSpacePath)
      .then((rows) => {
        if (!cancelled) setAgents(rows);
      })
      .catch(() => {});
    listSkills(activeSpacePath)
      .then((rows) => {
        if (!cancelled) setSkills(rows);
      })
      .catch(() => {});
    return () => {
      cancelled = true;
    };
  }, [isSearching, activeSpacePath]);

  const searchGroups = useMemo(
    () =>
      searchSettings({
        query: searchQuery,
        settings,
        agents,
        skills,
        platform: resolvedPlatform,
      }),
    [searchQuery, settings, agents, skills, resolvedPlatform],
  );

  const flatResults = useMemo(
    () => searchGroups.flatMap((group) => group.results),
    [searchGroups],
  );

  const clampedActiveIndex =
    flatResults.length === 0
      ? 0
      : Math.min(activeIndex, flatResults.length - 1);
  const activeOptionId =
    isSearching && flatResults.length > 0
      ? `settings-search-option-${clampedActiveIndex}`
      : undefined;

  useEffect(() => {
    setActiveIndex(0);
  }, [searchQuery]);

  useEffect(() => {
    if (!isSearching || !activeOptionId) return;
    document
      .getElementById(activeOptionId)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [isSearching, activeOptionId]);

  const activateResult = (result: SettingsSearchResult) => {
    jumpTo(result.target);
    onSelectSection(result.target.section);
    setSearchQuery("");
  };

  const handleSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      if (searchQuery !== "") {
        event.preventDefault();
        setSearchQuery("");
      }
      return;
    }
    if (!isSearching || flatResults.length === 0) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActiveIndex(
        (idx) =>
          (Math.min(idx, flatResults.length - 1) + 1) % flatResults.length,
      );
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setActiveIndex(
        (idx) =>
          (Math.min(idx, flatResults.length - 1) - 1 + flatResults.length) %
          flatResults.length,
      );
    } else if (event.key === "Enter") {
      event.preventDefault();
      const target = flatResults[clampedActiveIndex] ?? flatResults[0];
      if (target) activateResult(target);
    }
  };

  let runningIndex = 0;

  return (
    <nav
      data-testid="settings-sidebar"
      aria-label="Settings sections"
      className="flex min-h-0 flex-1 flex-col overflow-hidden px-3 py-3"
    >
      {/* First-class global settings search */}
      <div className="relative mb-3 shrink-0">
        <SearchIcon
          className="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-foreground-subtle"
          aria-hidden="true"
        />
        <input
          type="search"
          role="combobox"
          aria-expanded={isSearching}
          aria-controls="settings-search-results"
          aria-activedescendant={activeOptionId}
          value={searchQuery}
          onChange={(e) => setSearchQuery(e.currentTarget.value)}
          onKeyDown={handleSearchKeyDown}
          placeholder="Search settings…"
          aria-label="Search settings"
          className="h-8 w-full rounded-full border border-m3-outline-variant bg-m3-surface-low pr-8 pl-8 text-ui-sm text-foreground placeholder:text-foreground-subtle transition-colors focus:border-border-hover focus:bg-input"
        />
        {isSearching ? (
          <button
            type="button"
            aria-label="Clear search"
            onClick={() => setSearchQuery("")}
            className="absolute top-1/2 right-2 flex size-5 -translate-y-1/2 items-center justify-center rounded-full text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
          >
            <XIcon className="size-3" aria-hidden="true" />
          </button>
        ) : null}
      </div>

      {isSearching ? (
        <div
          id="settings-search-results"
          role="listbox"
          data-testid="settings-search-results"
          className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto pr-0.5"
        >
          {searchGroups.length === 0 ? (
            <div className="px-2 py-6 text-center text-ui-sm text-foreground-subtle">
              No matching settings
            </div>
          ) : (
            searchGroups.map((group) => (
              <div key={group.id} className="flex flex-col gap-0.5">
                <MutedCaption className="px-2.5 pb-1 text-[11px] font-semibold uppercase tracking-[0.06em]">
                  {group.label}
                </MutedCaption>
                {group.results.map((result) => {
                  const idx = runningIndex++;
                  const selected = idx === clampedActiveIndex;
                  return (
                    <button
                      key={result.key}
                      id={`settings-search-option-${idx}`}
                      role="option"
                      aria-selected={selected}
                      type="button"
                      onMouseEnter={() => setActiveIndex(idx)}
                      onClick={() => activateResult(result)}
                      className={cn(
                        "flex w-full items-center justify-between gap-2 rounded-xl px-2.5 py-1.5 text-left transition-colors",
                        selected
                          ? "bg-m3-secondary-container text-m3-on-secondary-container"
                          : "text-foreground hover:bg-surface-hover",
                      )}
                    >
                      <span className="min-w-0 flex-1 truncate text-ui-sm font-medium">
                        {result.label}
                      </span>
                      <span
                        className={cn(
                          "shrink-0 text-ui-xs",
                          selected
                            ? "text-m3-on-secondary-container/80"
                            : "text-foreground-subtle",
                        )}
                      >
                        {result.meta}
                      </span>
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto pr-0.5">
          {SIDEBAR_GROUPS.map((group) => (
            <div key={group.label} className="flex flex-col gap-0.5">
              <MutedCaption className="px-3.5 pb-0.5 text-[11px] font-semibold uppercase tracking-[0.06em]">
                {group.label}
              </MutedCaption>
              {group.items.map((item) => (
                <SettingsSidebarButton
                  key={item.id}
                  icon={item.icon}
                  label={item.label}
                  active={section === item.id}
                  indicator={item.id === "updates" ? updatePending : false}
                  onClick={() => {
                    clearFocusTarget();
                    onSelectSection(item.id);
                  }}
                />
              ))}
            </div>
          ))}
        </div>
      )}
    </nav>
  );
}
