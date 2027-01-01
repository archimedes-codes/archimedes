import type { ReactElement } from "react";
import type { AppSettings, ModelDto } from "@/lib/tauri";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromCatalog } from "@/components/ModelPickerDialog";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { SettingsGroupCard, SettingsRow } from "./primitives";
import AutoCompactThresholdInput from "./AutoCompactThresholdInput";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";

/** The General section's props (every piece of state stays in `SettingsPage`). */
interface GeneralSectionProps {
  settings: AppSettings | null;
  models: ModelDto[];
  /** Retained optional for legacy test callers while enabled tools live in `ToolsSection`. */
  tools?: string[];
  /** The immediate-save pattern. */
  onSave: (patch: Partial<AppSettings>) => void;
  /** Retained optional for legacy test callers while enabled tools live in `ToolsSection`. */
  onToggleTool?: (name: string) => void;
  /** Re-trigger the guided onboarding flow from Step 1. */
  onRunOnboarding?: () => void;
  /** Retained optional for legacy test callers while Linux compat lives in `StartupSection`. */
  platform?: string | null;
}

/**
 * Settings → General: focused on session naming and guided setup.
 * Notifications, Startup & behaviour, and Enabled tools each have dedicated
 * sections so General never becomes a dumping ground.
 */
export default function GeneralSection({
  settings,
  models,
  onSave,
  onRunOnboarding,
}: GeneralSectionProps): ReactElement | null {
  if (settings === null) return null;
  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.general.title}
        subtitle={SECTION_HEADERS.general.subtitle}
      />

      <SettingsSectionGroup title="Session naming">
        <SettingsGroupCard>
          <SettingsRow
            label="Name sessions automatically"
            description="Generate a short title after the first exchange. A session keeps the name it already has — naming never overwrites one."
            settingId="general.sessionNamingEnabled"
            control={
              <Switch
                checked={settings.sessionNamingEnabled}
                aria-label="Name sessions automatically"
                onCheckedChange={(checked) =>
                  onSave({ sessionNamingEnabled: checked })
                }
              />
            }
          />
          <SettingsRow
            label="Session naming model"
            description="Model used to write session titles (uses the session's own model when unset)."
            settingId="general.sessionNamingModel"
            control={
              <ModelPicker
                label="Session naming model"
                value={settings.sessionNamingModel ?? ""}
                placeholder="Session's own model"
                items={[
                  ...modelItemsFromCatalog(
                    models.map((model) => `${model.provider}/${model.id}`),
                    settings.providers,
                  ),
                  { value: "", name: "Session's own model" },
                ]}
                onSelect={(value) =>
                  onSave({ sessionNamingModel: value === "" ? null : value })
                }
              />
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      <SettingsSectionGroup title="Session behavior">
        <SettingsGroupCard>
          <SettingsRow
            label="Auto-compact threshold"
            description="Tokens remaining before the context window is full when automatic compaction starts in new and running sessions (32,000 by default)."
            settingId="general.autoCompactThresholdTokens"
            control={
              <AutoCompactThresholdInput
                value={settings.autoCompactThresholdTokens}
                onCommit={(value) =>
                  onSave({ autoCompactThresholdTokens: value })
                }
              />
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      {onRunOnboarding ? (
        <SettingsSectionGroup title="Setup">
          <SettingsGroupCard>
            <SettingsRow
              label="Onboarding"
              description="Re-run the guided setup flow to connect a model, explore workflows and starter skills, and open a Space."
              settingId="general.onboarding"
              control={
                <Button
                  type="button"
                  variant="tonal"
                  onClick={onRunOnboarding}
                >
                  Run onboarding
                </Button>
              }
            />
          </SettingsGroupCard>
        </SettingsSectionGroup>
      ) : null}
    </div>
  );
}
