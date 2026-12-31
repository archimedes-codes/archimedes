import { useMemo, type ReactElement } from "react";
import { ArrowRightIcon } from "lucide-react";
import type { AccessPolicy, AppSettings } from "@/lib/tauri";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { detachedSessions, useSessions } from "@/store/sessions";
import { SettingsGroupCard, SettingsRow } from "./primitives";
import {
  SettingsPageHeader,
  SettingsSectionGroup,
  SettingsStatusIndicator,
} from "./SettingsLayout";
import { SECTION_HEADERS, type SettingsSection } from "./settingsSections";

export interface SpacesSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
  onNavigate?: (section: SettingsSection) => void;
}

function policyLabel(policy: AccessPolicy | undefined): string {
  switch (policy ?? "allow") {
    case "sandboxed":
      return "Sandboxed";
    case "ask":
      return "Ask me";
    case "allow":
      return "Don't ask";
  }
}

/**
 * Settings → Spaces: coding workspace trust defaults plus concise links to
 * Space-scoped permissions, tools, and detached sessions.
 */
export default function SpacesSection({
  settings,
  onSave,
  onNavigate,
}: SpacesSectionProps): ReactElement | null {
  const spaces = useSessions((s) => s.spaces);
  const sessions = useSessions((s) => s.sessions);
  const historySessions = useSessions((s) => s.historySessions);
  const archivedSessions = useSessions((s) => s.archivedSessions);

  const detachedCount = useMemo(
    () =>
      detachedSessions(spaces, historySessions, archivedSessions, sessions)
        .length,
    [spaces, historySessions, archivedSessions, sessions],
  );

  if (settings === null) return null;

  const rulesCount = settings.filePolicy?.rules?.length ?? 0;
  const policySummary = [
    `Reads: ${policyLabel(settings.filePolicy?.reads)}`,
    `Writes: ${policyLabel(settings.filePolicy?.writes)}`,
    `Shell: ${policyLabel(settings.filePolicy?.shell)}`,
    rulesCount > 0
      ? `${rulesCount} ${rulesCount === 1 ? "rule" : "rules"}`
      : null,
  ]
    .filter(Boolean)
    .join(" · ");

  const toolsSummary =
    settings.enabledTools.length === 0
      ? "All built-in tools enabled"
      : `${settings.enabledTools.length} ${settings.enabledTools.length === 1 ? "tool" : "tools"} selected`;

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.spaces.title}
        subtitle={SECTION_HEADERS.spaces.subtitle}
      />

      <SettingsSectionGroup title="Trust defaults">
        <SettingsGroupCard>
          <SettingsRow
            label={
              <span className="flex flex-wrap items-center gap-2">
                <span>Trust new Spaces by default</span>
                {settings.defaultTrustNewSpaces ? (
                  <SettingsStatusIndicator tone="warning">
                    Prompts skipped
                  </SettingsStatusIndicator>
                ) : null}
              </span>
            }
            description="New Spaces start trusted and skip permission prompts, including writing to instruction directories unless denied by a rule."
            settingId="spaces.defaultTrustNewSpaces"
            control={
              <Switch
                checked={settings.defaultTrustNewSpaces}
                aria-label="Trust new Spaces by default"
                onCheckedChange={(checked) =>
                  onSave({ defaultTrustNewSpaces: checked })
                }
              />
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      <SettingsSectionGroup title="Related configuration">
        <SettingsGroupCard>
          <SettingsRow
            label="File & shell permissions"
            description={policySummary}
            control={
              onNavigate ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => onNavigate("permissions")}
                  className="gap-1.5 text-foreground-subtle hover:text-foreground"
                >
                  Permissions
                  <ArrowRightIcon className="size-3.5" aria-hidden="true" />
                </Button>
              ) : null
            }
          />
          <SettingsRow
            label="Enabled tools"
            description={toolsSummary}
            control={
              onNavigate ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => onNavigate("tools")}
                  className="gap-1.5 text-foreground-subtle hover:text-foreground"
                >
                  Tools
                  <ArrowRightIcon className="size-3.5" aria-hidden="true" />
                </Button>
              ) : null
            }
          />
          <SettingsRow
            label="Detached sessions"
            description={
              detachedCount === 0
                ? "All stored sessions belong to open Spaces."
                : `${detachedCount} ${detachedCount === 1 ? "session" : "sessions"} stored from closed Spaces.`
            }
            control={
              onNavigate ? (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => onNavigate("sessions")}
                  className="gap-1.5 text-foreground-subtle hover:text-foreground"
                >
                  View
                  <ArrowRightIcon className="size-3.5" aria-hidden="true" />
                </Button>
              ) : null
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>
    </div>
  );
}
