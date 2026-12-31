import type { ReactElement } from "react";
import type { AppSettings } from "@/lib/tauri";
import { Switch } from "@/components/ui/switch";
import { SettingsGroupCard, SettingsRow } from "./primitives";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";
import LinuxCompatCard from "./LinuxCompatCard";

export interface StartupSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
  platform?: string | null;
}

/**
 * Settings → Startup & behaviour: tray close behaviour, start at login,
 * and Linux-only WebKitGTK/Wayland compatibility overrides.
 */
export default function StartupSection({
  settings,
  onSave,
  platform,
}: StartupSectionProps): ReactElement | null {
  if (settings === null) return null;

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.startup.title}
        subtitle={SECTION_HEADERS.startup.subtitle}
      />

      <SettingsSectionGroup title="Window & login">
        <SettingsGroupCard>
          <SettingsRow
            label="Hide to tray instead of quitting"
            description="Closing the window hides it to the system tray instead of quitting. Click the tray icon to reopen, or use the tray's menu to quit."
            settingId="startup.closeToTray"
            control={
              <Switch
                checked={settings.closeToTray}
                aria-label="Hide to tray instead of quitting"
                onCheckedChange={(checked) => onSave({ closeToTray: checked })}
              />
            }
          />
          <SettingsRow
            label="Start at login"
            description="Launch Archimedes when you log in (in the tray on macOS and Windows; normally on Linux). Turning this off removes the login entry."
            settingId="startup.startAtLogin"
            control={
              <Switch
                checked={settings.startAtLogin}
                aria-label="Start at login"
                onCheckedChange={(checked) => onSave({ startAtLogin: checked })}
              />
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>

      {platform === "linux" ? (
        <SettingsSectionGroup
          title="Linux compatibility"
          description="Graphics and display overrides read at startup. Restart Archimedes after changing."
        >
          <LinuxCompatCard settings={settings} onSave={onSave} />
        </SettingsSectionGroup>
      ) : null}
    </div>
  );
}
