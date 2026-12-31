import type { ReactElement } from "react";
import { ArrowDown, ArrowUp, Code2, MessageSquare } from "lucide-react";
import type { AppSettings } from "@/lib/tauri";
import {
  effectiveModeOrder,
  modeForLaunch,
  type AppMode,
} from "@/store/appMode";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { SettingsDataRow, SettingsGroupCard } from "./primitives";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";

export interface ModesSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
}

interface ModeMeta {
  label: string;
  description: string;
  switchLabel: string;
  icon: typeof Code2;
}

const MODE_META: Record<AppMode, ModeMeta> = {
  spaces: {
    label: "Spaces",
    description: "Coding workspaces, tasks, workflows, and sessions.",
    switchLabel: "Spaces mode always enabled",
    icon: Code2,
  },
  chat: {
    label: "Chat",
    description:
      "Conversational assistant. Turning this off only hides the switcher button.",
    switchLabel: "Show Chat in the mode switcher",
    icon: MessageSquare,
  },
};

/**
 * Settings → Modes: enable/disable optional workspace modes and reorder their
 * left-to-right order in the mode switcher.
 */
export default function ModesSection({
  settings,
  onSave,
}: ModesSectionProps): ReactElement | null {
  if (settings === null) return null;

  const order = effectiveModeOrder(settings.modeOrder, settings.primaryMode);
  const launchMode = modeForLaunch(
    settings.primaryMode,
    settings.chatEnabled,
    settings.modeOrder,
  );

  const move = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= order.length) return;
    const next = [...order];
    const [moved] = next.splice(index, 1);
    next.splice(target, 0, moved);
    onSave({ modeOrder: next, primaryMode: next[0] });
  };

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.modes.title}
        subtitle={SECTION_HEADERS.modes.subtitle}
      />

      <SettingsSectionGroup
        title="Workspace modes"
        description="The topmost enabled mode opens first at launch. Settings always stays on the right."
      >
        <div data-testid="modes-order-card">
          <SettingsGroupCard>
            {order.map((modeKey, index) => {
              const meta = MODE_META[modeKey];
              const Icon = meta.icon;
              const enabled = modeKey === "chat" ? settings.chatEnabled : true;
              const isLaunch = modeKey === launchMode;

              return (
                <SettingsDataRow
                  key={modeKey}
                  settingId={index === 0 ? "modes.workspaceModes" : undefined}
                  className="px-5 py-3.5"
                >
                  <div
                    data-testid={`mode-row-${modeKey}`}
                    className="flex items-center justify-between gap-4"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <Icon
                          className="size-4 shrink-0 text-foreground-subtle"
                          aria-hidden="true"
                        />
                        <span className="m3-title-small-emph text-foreground">
                          {meta.label}
                        </span>
                        {isLaunch ? (
                          <span className="text-ui-xs font-medium text-primary">
                            Primary
                          </span>
                        ) : null}
                        {!enabled ? (
                          <span className="text-ui-xs font-medium text-foreground-subtle">
                            Hidden
                          </span>
                        ) : null}
                      </div>
                      <div className="mt-1 text-ui-sm leading-5 text-foreground-subtle">
                        {meta.description}
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-1.5">
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`Move ${meta.label} up`}
                        title={`Move ${meta.label} up`}
                        disabled={index === 0}
                        onClick={() => move(index, -1)}
                      >
                        <ArrowUp className="size-3.5" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        aria-label={`Move ${meta.label} down`}
                        title={`Move ${meta.label} down`}
                        disabled={index === order.length - 1}
                        onClick={() => move(index, 1)}
                      >
                        <ArrowDown className="size-3.5" />
                      </Button>
                      {modeKey === "spaces" ? (
                        <Switch
                          checked
                          disabled
                          aria-label={meta.switchLabel}
                        />
                      ) : (
                        <Switch
                          checked={enabled}
                          aria-label={meta.switchLabel}
                          onCheckedChange={(checked) =>
                            onSave({ chatEnabled: checked })
                          }
                        />
                      )}
                    </div>
                  </div>
                </SettingsDataRow>
              );
            })}
          </SettingsGroupCard>
        </div>
      </SettingsSectionGroup>
    </div>
  );
}
