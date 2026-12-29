import { useCallback, useEffect, useState, type ReactElement } from "react";
import { SearchIcon } from "lucide-react";
import { listSkills, type ShadowedSkill, type SkillInfo } from "@/lib/tauri";
import { isMentionableSkillName } from "@/lib/skills";
import { useSessions } from "@/store/sessions";
import { Input } from "@/components/ui/input";
import { MutedCaption } from "@/components/MutedCaption";
import {
  SettingsBadge,
  SettingsDataRow,
  SettingsGroupCard,
} from "./primitives";
import GitRemotesCard from "./GitRemotesCard";

/**
 * The `manual only` tooltip for a model-hidden skill (ADR 0036): states both
 * timings (prompt listing updates on new sessions; `read_skill` refuses live)
 * and only promises a `$` mention when the mention grammar can carry the name.
 */
function manualOnlyTooltip(name: string): string {
  const effect =
    "Hidden from the Agent — the prompt listing updates on new sessions; " +
    "read_skill refuses it now.";
  return isMentionableSkillName(name)
    ? `${effect} Send it yourself with $${name.toLowerCase()}`
    : `${effect} This name can't be typed as a mention`;
}

/**
 * Visible `$`-free reason shown on a skill whose name cannot be typed as a `$`
 * mention (issue #10, amending ADR 0036).
 */
export const UNMENTIONABLE_ROW_REASON =
  "This name can't be typed as a mention — rename the Skill to give it one";

/**
 * Shadowing report heading keyed on the WINNER's scope (ADR 0065).
 */
function shadowHeading(winnerScope: "space" | "user", count: number): string {
  return `${count} ${count === 1 ? "skill is" : "skills are"} shadowed by a ${
    winnerScope === "space" ? "space" : "global"
  } skill with the same name`;
}

/**
 * The Settings → Skills section: install, update, and remove Git-hosted skill
 * repositories synced into `~/.agents/skills/` (and optional agents into
 * `~/.agents/agents/`), plus a live searchable catalog of discovered skills.
 */
export default function SkillsSection(): ReactElement {
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const [skills, setSkills] = useState<SkillInfo[]>([]);
  const [query, setQuery] = useState("");

  const refreshSkillsCatalog = useCallback(async () => {
    try {
      const next = await listSkills(activeSpacePath);
      setSkills(next);
    } catch {
      // Discovery is total; degrade silently in non-webview environments.
    }
  }, [activeSpacePath]);

  useEffect(() => {
    let cancelled = false;
    listSkills(activeSpacePath)
      .catch(() => [] as SkillInfo[])
      .then((skillList) => {
        if (cancelled) return;
        setSkills(skillList);
      });
    return () => {
      cancelled = true;
    };
  }, [activeSpacePath]);

  const needle = query.trim().toLowerCase();
  const filteredSkills =
    needle === ""
      ? skills
      : skills.filter(
          (skill) =>
            skill.name.toLowerCase().includes(needle) ||
            skill.description.toLowerCase().includes(needle),
        );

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

  return (
    <div className="flex flex-col gap-4" data-testid="skills-section">
      <GitRemotesCard mode="skills" onMutated={refreshSkillsCatalog} />

      {/* Discovered skills catalog */}
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex flex-col gap-3">
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div>
                <div className="text-ui-base font-medium text-foreground">
                  Discovered skills
                </div>
                <MutedCaption as="p" className="mt-0.5">
                  {activeSpacePath === null
                    ? "Showing user-level skills from ~/.agents/skills/ and ~/.pi/agent/skills/."
                    : "Showing project + user-level skills for the active Space."}
                </MutedCaption>
              </div>
              {skills.length > 0 && (
                <SettingsBadge>
                  {filteredSkills.length === skills.length
                    ? `${skills.length} ${skills.length === 1 ? "skill" : "skills"}`
                    : `${filteredSkills.length} of ${skills.length}`}
                </SettingsBadge>
              )}
            </div>

            <div className="relative">
              <SearchIcon
                className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-foreground-subtle"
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
          </div>
        </SettingsDataRow>

        {filteredSkills.length === 0 ? (
          <SettingsDataRow className="py-5 text-center">
            <span className="text-ui-sm text-foreground-subtle">
              {skills.length === 0
                ? "No skills discovered yet. Install a Git remote above to get started."
                : `No skills match "${query}".`}
            </span>
          </SettingsDataRow>
        ) : (
          filteredSkills.map((skill) => {
            const mentionable = isMentionableSkillName(skill.name);
            return (
              <SettingsDataRow key={skill.path}>
                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-mono text-ui-sm font-medium text-foreground">
                        {mentionable ? `$${skill.name}` : skill.name}
                      </span>
                      <SettingsBadge>{skill.scope}</SettingsBadge>
                      {skill.disableModelInvocation ? (
                        <SettingsBadge title={manualOnlyTooltip(skill.name)}>
                          manual only
                        </SettingsBadge>
                      ) : null}
                    </div>
                    {skill.description ? (
                      <p className="mt-1 text-ui-sm leading-5 text-foreground-subtle">
                        {skill.description}
                      </p>
                    ) : null}
                    {!mentionable ? (
                      <p
                        className="mt-1 text-ui-xs text-foreground-subtle"
                        title={UNMENTIONABLE_ROW_REASON}
                      >
                        {UNMENTIONABLE_ROW_REASON}
                      </p>
                    ) : null}
                  </div>
                </div>
              </SettingsDataRow>
            );
          })
        )}

        {shadowGroups.length > 0 ? (
          <SettingsDataRow>
            <div
              data-testid="skills-shadow-report"
              className="flex min-w-0 flex-col gap-1.5"
            >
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
          </SettingsDataRow>
        ) : null}
      </SettingsGroupCard>
    </div>
  );
}
