import type { ReactElement } from "react";
import { AlertTriangleIcon, ArrowRightIcon } from "lucide-react";
import type { SkillInfo, SkillRemoteDto } from "@/lib/tauri";
import { isMentionableSkillName } from "@/lib/skills";
import { Button } from "@/components/ui/button";

export const UNMENTIONABLE_ROW_REASON =
  "This name can't be typed as a mention — rename the Skill to give it one";

export function manualOnlyTooltip(name: string): string {
  const effect =
    "Hidden from the Agent — the prompt listing updates on new sessions; " +
    "read_skill refuses it now.";
  return isMentionableSkillName(name)
    ? `${effect} Send it yourself with $${name.toLowerCase()}`
    : `${effect} This name can't be typed as a mention`;
}

/**
 * Detail panel for a selected skill inside Settings → Skills.
 * Shows full description, invocation availability, source repository link,
 * and filesystem location without bloating the main skills list.
 */
export function SkillDetailPane({
  skill,
  sourceRemote,
  onOpenSource,
}: {
  skill: SkillInfo;
  sourceRemote: SkillRemoteDto | null;
  onOpenSource?: (remoteId: string) => void;
}): ReactElement {
  const mentionable = isMentionableSkillName(skill.name);
  const scopeLabel = skill.scope === "user" ? "Global" : "Space";

  return (
    <div
      data-testid={`skill-detail-${skill.name}`}
      className="flex flex-1 flex-col gap-6 p-6"
    >
      <div className="space-y-2 border-b border-m3-outline-variant/80 pb-4">
        <h2 className="m3-title-large-emph font-mono text-foreground">
          {mentionable ? `$${skill.name}` : skill.name}
        </h2>
        <p className="text-ui-xs text-foreground-subtle">
          <span>{scopeLabel}</span>
          {sourceRemote
            ? ` · ${sourceRemote.name}`
            : skill.scope === "space"
              ? ""
              : " · Local"}
          {skill.disableModelInvocation ? " · Manual only" : ""}
        </p>

        {!mentionable ? (
          <div
            className="flex items-start gap-2 rounded-xl border border-warning/40 bg-warning/10 px-3 py-2 text-ui-xs text-warning"
            title={UNMENTIONABLE_ROW_REASON}
          >
            <AlertTriangleIcon
              className="mt-0.5 size-3.5 shrink-0"
              aria-hidden="true"
            />
            <span>{UNMENTIONABLE_ROW_REASON}</span>
          </div>
        ) : null}

        {skill.disableModelInvocation ? (
          <div
            title={manualOnlyTooltip(skill.name)}
            className="rounded-xl border border-m3-outline-variant bg-m3-surface-low px-3 py-2 text-ui-xs text-foreground-subtle"
          >
            <span className="font-medium text-foreground">Manual only</span>
            {" — "}
            {manualOnlyTooltip(skill.name)}
          </div>
        ) : null}
      </div>

      {skill.description ? (
        <div className="space-y-1.5">
          <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
            Description
          </div>
          <p className="text-ui-sm leading-relaxed text-foreground">
            {skill.description}
          </p>
        </div>
      ) : null}

      <div className="space-y-2">
        <div className="m3-label-medium-emph uppercase tracking-[0.08em] text-foreground-subtle">
          Details
        </div>
        <dl className="grid grid-cols-1 gap-y-2.5 text-ui-sm sm:grid-cols-[120px_minmax(0,1fr)]">
          <dt className="text-foreground-subtle">Scope</dt>
          <dd className="text-foreground">{scopeLabel}</dd>

          <dt className="text-foreground-subtle">Invocation</dt>
          <dd className="text-foreground">
            {skill.disableModelInvocation
              ? "Manual only"
              : "Model + manual ($mention)"}
          </dd>

          <dt className="text-foreground-subtle">Source</dt>
          <dd className="flex flex-wrap items-center gap-2 text-foreground">
            {sourceRemote ? (
              <>
                <span>{sourceRemote.name}</span>
                {onOpenSource ? (
                  <Button
                    type="button"
                    variant="ghost"
                    size="xs"
                    onClick={() => onOpenSource(sourceRemote.id)}
                    className="h-6 gap-1 px-1.5 text-ui-xs text-foreground-subtle hover:text-foreground"
                  >
                    View in Sources
                    <ArrowRightIcon className="size-3" aria-hidden="true" />
                  </Button>
                ) : null}
              </>
            ) : (
              <span className="text-foreground-subtle">
                {skill.scope === "space" ? "Space repository" : "Local directory"}
              </span>
            )}
          </dd>

          <dt className="text-foreground-subtle">Location</dt>
          <dd
            className="truncate font-mono text-ui-xs text-foreground-subtle"
            title={skill.path}
          >
            {skill.path}
          </dd>
        </dl>
      </div>
    </div>
  );
}
