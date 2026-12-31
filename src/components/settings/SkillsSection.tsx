import { useEffect, useMemo, useRef, useState, type ReactElement } from "react";
import {
  AlertTriangleIcon,
  ArrowUpRightIcon,
  ChevronRightIcon,
  SearchIcon,
} from "lucide-react";
import {
  listSkillRemotes,
  listSkills,
  type ShadowedSkill,
  type SkillInfo,
  type SkillRemoteDto,
} from "@/lib/tauri";
import { isMentionableSkillName } from "@/lib/skills";
import { useSessions } from "@/store/sessions";
import { useSettingsNavigation } from "@/store/settingsNavigation";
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
import { MutedCaption } from "@/components/MutedCaption";
import { SettingsGroupCard } from "./primitives";
import {
  SettingsDisclosure,
  SettingsPageHeader,
  SettingsSplitView,
} from "./SettingsLayout";
import { SECTION_HEADERS, type SettingsSection } from "./settingsSections";
import {
  manualOnlyTooltip,
  SkillDetailPane,
  UNMENTIONABLE_ROW_REASON,
} from "./SkillDetailPane";
import { shortSourceName } from "./sourceHelpers";

export { UNMENTIONABLE_ROW_REASON };

type ScopeFilter = "all" | "user" | "space";

function shadowHeading(winnerScope: "space" | "user", count: number): string {
  return `${count} ${count === 1 ? "skill is" : "skills are"} shadowed by a ${
    winnerScope === "space" ? "space" : "global"
  } skill with the same name`;
}

export interface SkillsSectionProps {
  onNavigate?: (section: SettingsSection) => void;
}

/**
 * Settings → Skills: compact, scannable management table (Name · Scope · Source)
 * paired with a detail inspector on selection. Git repository management lives
 * centrally in Settings → Sources.
 */
export default function SkillsSection({
  onNavigate,
}: SkillsSectionProps): ReactElement {
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const focusTarget = useSettingsNavigation((s) => s.focusTarget);
  const jumpTo = useSettingsNavigation((s) => s.jumpTo);
  const clearFocusTarget = useSettingsNavigation((s) => s.clearFocusTarget);
  const lastHandledTokenRef = useRef<number | null>(null);

  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [remotes, setRemotes] = useState<SkillRemoteDto[]>([]);
  const [query, setQuery] = useState("");
  const [scopeFilter, setScopeFilter] = useState<ScopeFilter>("all");
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [mobileDetailOpen, setMobileDetailOpen] = useState(false);

  useEffect(() => {
    let cancelled = false;
    listSkills(activeSpacePath)
      .catch(() => [] as SkillInfo[])
      .then((skillList) => {
        if (!cancelled) setSkills(skillList);
      });
    listSkillRemotes()
      .catch(() => [] as SkillRemoteDto[])
      .then((remoteList) => {
        if (!cancelled) setRemotes(remoteList);
      });
    return () => {
      cancelled = true;
    };
  }, [activeSpacePath]);

  // Honor search jump targeting a specific skill name.
  useEffect(() => {
    if (focusTarget?.section !== "skills" || !focusTarget.itemId) return;
    if (lastHandledTokenRef.current === focusTarget.token) return;
    const match = skills.find(
      (s) => s.name.toLowerCase() === focusTarget.itemId!.toLowerCase(),
    );
    if (match) {
      lastHandledTokenRef.current = focusTarget.token;
      setSelectedPath(match.path);
      setMobileDetailOpen(true);
      setQuery("");
      setScopeFilter("all");
      if (!focusTarget.controlId) {
        clearFocusTarget();
      }
    }
  }, [focusTarget, skills, clearFocusTarget]);

  const remoteBySkill = useMemo(() => {
    const map = new Map<string, SkillRemoteDto>();
    for (const remote of remotes) {
      for (const skillName of remote.installedSkills) {
        const key = skillName.toLowerCase();
        if (!map.has(key)) map.set(key, remote);
      }
    }
    return map;
  }, [remotes]);

  const needle = query.trim().toLowerCase();
  const filteredSkills = skills.filter((skill) => {
    if (scopeFilter !== "all" && skill.scope !== scopeFilter) return false;
    if (needle === "") return true;
    const remote =
      skill.scope === "user"
        ? remoteBySkill.get(skill.name.toLowerCase())
        : undefined;
    return (
      skill.name.toLowerCase().includes(needle) ||
      skill.description.toLowerCase().includes(needle) ||
      (remote?.name.toLowerCase().includes(needle) ?? false)
    );
  });

  const activeSkill =
    filteredSkills.find((s) => s.path === selectedPath) ??
    filteredSkills[0] ??
    null;

  const shadows = skills
    .flatMap((s) => s.shadowed ?? [])
    .filter((s) => needle === "" || s.name.toLowerCase().includes(needle));

  const shadowGroups: { scope: "space" | "user"; losers: ShadowedSkill[] }[] =
    [];
  for (const loser of shadows) {
    const winner = skills.find(
      (s) => s.name.toLowerCase() === loser.name.toLowerCase(),
    );
    const scope = winner?.scope ?? loser.scope;
    const group = shadowGroups.find((g) => g.scope === scope);
    if (group) group.losers.push(loser);
    else shadowGroups.push({ scope, losers: [loser] });
  }

  const handleOpenSource = (remoteId: string) => {
    jumpTo({ section: "sources", itemId: remoteId });
    onNavigate?.("sources");
  };

  return (
    <div className="space-y-5" data-testid="skills-section">
      <SettingsPageHeader
        title={SECTION_HEADERS.skills.title}
        subtitle={SECTION_HEADERS.skills.subtitle}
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

      {/* Search + Scope filter toolbar */}
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative min-w-[200px] flex-1">
          <SearchIcon
            className="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-foreground-subtle"
            aria-hidden="true"
          />
          <Input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.currentTarget.value)}
            placeholder="Search skills…"
            aria-label="Search skills"
            className="pl-8"
          />
        </div>
        <Select
          value={scopeFilter}
          onValueChange={(v) => setScopeFilter(v as ScopeFilter)}
        >
          <SelectTrigger aria-label="Filter by scope" className="w-36">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="all">All scopes</SelectItem>
            <SelectItem value="user">Global</SelectItem>
            <SelectItem value="space">Space</SelectItem>
          </SelectContent>
        </Select>
        {skills.length > 0 ? (
          <span className="text-ui-xs text-foreground-subtle">
            {filteredSkills.length === skills.length
              ? `${skills.length} ${skills.length === 1 ? "skill" : "skills"}`
              : `${filteredSkills.length} of ${skills.length}`}
          </span>
        ) : null}
      </div>

      {skills.length === 0 ? (
        <SettingsGroupCard>
          <div className="flex flex-col items-start gap-3 px-6 py-7">
            <p className="text-ui-sm text-foreground-subtle">
              No skills discovered yet. Install a Git source to add skill packs.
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
          hasSelection={mobileDetailOpen && activeSkill !== null}
          onBack={() => setMobileDetailOpen(false)}
          backLabel="All skills"
          listWidthClass="md:w-[360px] lg:w-[440px]"
          list={
            <div className="flex min-h-0 flex-1 flex-col">
              {/* Compact table header */}
              <div className="grid grid-cols-[minmax(0,1fr)_64px_92px_16px] items-center gap-2 border-b border-m3-outline-variant/80 px-4 py-2 text-ui-xs font-medium text-foreground-subtle">
                <span>Name</span>
                <span>Scope</span>
                <span>Source</span>
                <span className="sr-only">Open</span>
              </div>

              <div className="flex max-h-[540px] flex-1 flex-col divide-y divide-m3-outline-variant/40 overflow-y-auto">
                {filteredSkills.length === 0 ? (
                  <div className="px-4 py-6 text-center text-ui-sm text-foreground-subtle">
                    {query.trim() !== ""
                      ? `No skills match "${query}".`
                      : "No skills in this filter."}
                  </div>
                ) : (
                  filteredSkills.map((skill) => {
                    const mentionable = isMentionableSkillName(skill.name);
                    const isSelected = activeSkill?.path === skill.path;
                    const remote =
                      skill.scope === "user"
                        ? remoteBySkill.get(skill.name.toLowerCase()) ?? null
                        : null;
                    const sourceLabel = remote
                      ? shortSourceName(remote.name)
                      : skill.scope === "space"
                        ? "Space"
                        : "Local";

                    return (
                      <button
                        key={skill.path}
                        type="button"
                        aria-pressed={isSelected}
                        onClick={() => {
                          setSelectedPath(skill.path);
                          setMobileDetailOpen(true);
                        }}
                        className={cn(
                          "relative grid w-full grid-cols-[minmax(0,1fr)_64px_92px_16px] items-center gap-2 px-4 py-2.5 text-left transition-colors",
                          isSelected
                            ? "bg-m3-secondary-container/70 text-m3-on-secondary-container"
                            : "text-foreground hover:bg-surface-hover",
                        )}
                      >
                        {isSelected ? (
                          <span
                            aria-hidden="true"
                            className="absolute inset-y-1 left-0 w-1 rounded-r-full bg-primary"
                          />
                        ) : null}
                        <span className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate font-mono text-ui-xs font-medium">
                            {mentionable ? `$${skill.name}` : skill.name}
                          </span>
                          {!mentionable ? (
                            <AlertTriangleIcon
                              className="size-3 shrink-0 text-warning"
                              aria-label={UNMENTIONABLE_ROW_REASON}
                            />
                          ) : null}
                          {skill.disableModelInvocation ? (
                            <span
                              title={manualOnlyTooltip(skill.name)}
                              className="shrink-0 text-[10px] font-medium text-foreground-subtle"
                            >
                              manual
                            </span>
                          ) : null}
                        </span>
                        <span className="truncate text-ui-xs text-foreground-subtle">
                          {skill.scope === "user" ? "Global" : "Space"}
                        </span>
                        <span
                          className="truncate text-ui-xs text-foreground-subtle"
                          title={remote?.name ?? sourceLabel}
                        >
                          {sourceLabel}
                        </span>
                        <ChevronRightIcon
                          className="size-3.5 shrink-0 text-foreground-subtlest"
                          aria-hidden="true"
                        />
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          }
          detail={
            activeSkill ? (
              <SkillDetailPane
                skill={activeSkill}
                sourceRemote={
                  activeSkill.scope === "user"
                    ? remoteBySkill.get(activeSkill.name.toLowerCase()) ?? null
                    : null
                }
                onOpenSource={onNavigate ? handleOpenSource : undefined}
              />
            ) : (
              <div className="flex flex-1 items-center justify-center p-8 text-ui-sm text-foreground-subtle">
                Select a skill to inspect its description and source.
              </div>
            )
          }
        />
      )}

      {shadowGroups.length > 0 ? (
        <SettingsGroupCard>
          <div
            data-testid="skills-shadow-report"
            className="px-5 py-1"
          >
            <SettingsDisclosure
              label={`Shadowed skills (${shadows.length})`}
              defaultOpen
            >
              <div className="flex min-w-0 flex-col gap-2">
                {shadowGroups.map((group) => (
                  <div
                    key={group.scope}
                    className="flex min-w-0 flex-col gap-0.5"
                  >
                    <p className="text-ui-xs font-medium text-foreground-subtle">
                      {shadowHeading(group.scope, group.losers.length)}
                    </p>
                    {group.losers.map((loser) => (
                      <MutedCaption
                        as="div"
                        key={loser.path}
                        className="flex min-w-0 items-center gap-2 font-mono"
                      >
                        <span className="min-w-0 shrink-0 truncate">
                          {loser.name}
                        </span>
                        <span className="min-w-0 truncate" title={loser.path}>
                          {loser.path}
                        </span>
                      </MutedCaption>
                    ))}
                  </div>
                ))}
              </div>
            </SettingsDisclosure>
          </div>
        </SettingsGroupCard>
      ) : null}
    </div>
  );
}
