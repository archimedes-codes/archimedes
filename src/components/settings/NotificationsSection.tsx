import type { ReactElement } from "react";
import type { AppSettings } from "@/lib/tauri";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { alertSoundUrl, playAlertCue } from "@/lib/alertSound";
import { SettingsGroupCard, SettingsRow } from "./primitives";
import { SettingsPageHeader, SettingsSectionGroup } from "./SettingsLayout";
import { SECTION_HEADERS } from "./settingsSections";

export interface NotificationsSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
}

const ATTENTION_DELAYS: number[] = [5, 15, 30, 60];

const ALERT_SOUNDS: { value: string; label: string }[] = [
  { value: "system", label: "System default" },
  { value: "none", label: "None" },
  { value: "pop", label: "Message pop" },
  { value: "chime", label: "Chime" },
  { value: "mention", label: "Mention" },
  { value: "alert", label: "Alert" },
];

/**
 * Settings → Notifications: attention alerts (ADR 0038/0039), wait delay,
 * and audible alert cues (ADR 0133).
 */
export default function NotificationsSection({
  settings,
  onSave,
}: NotificationsSectionProps): ReactElement | null {
  if (settings === null) return null;

  const hasPreview = alertSoundUrl(settings.attentionAlertSound) !== undefined;

  return (
    <div className="space-y-6">
      <SettingsPageHeader
        title={SECTION_HEADERS.notifications.title}
        subtitle={SECTION_HEADERS.notifications.subtitle}
      />

      <SettingsSectionGroup title="Attention alerts">
        <SettingsGroupCard>
          <SettingsRow
            label="Alert when the app is waiting on you"
            description="Send an alert when a session finishes or waits on an answer while this window is unfocused. Activity here cancels pending alerts."
            settingId="notifications.attentionAlertsEnabled"
            control={
              <Switch
                checked={settings.attentionAlertsEnabled}
                aria-label="Alert when the app is waiting on you"
                onCheckedChange={(checked) =>
                  onSave({ attentionAlertsEnabled: checked })
                }
              />
            }
          />
          <SettingsRow
            label="Delay before alerting"
            description="How long a session waits before raising an alert. Applies when the next countdown starts."
            settingId="notifications.attentionAlertDelaySecs"
            control={
              <Select
                value={`${settings.attentionAlertDelaySecs}s`}
                onValueChange={(value) =>
                  onSave({
                    attentionAlertDelaySecs: Number(value.replace("s", "")),
                  })
                }
              >
                <SelectTrigger aria-label="Delay before alerting" className="w-48">
                  <SelectValue>
                    {ATTENTION_DELAYS.includes(settings.attentionAlertDelaySecs)
                      ? undefined
                      : `${settings.attentionAlertDelaySecs}s`}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  {ATTENTION_DELAYS.map((secs) => (
                    <SelectItem key={secs} value={`${secs}s`}>
                      {`${secs}s`}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            }
          />
          <SettingsRow
            label="Alert sound"
            description="The sound Archimedes plays itself when an alert arrives while unfocused. Play preview plays the same file an alert plays."
            settingId="notifications.attentionAlertSound"
            controlLayout="wide"
            control={
              <div className="flex w-full items-center justify-end gap-2">
                <Select
                  value={settings.attentionAlertSound}
                  onValueChange={(value) => {
                    onSave({ attentionAlertSound: value });
                    playAlertCue(value);
                  }}
                >
                  <SelectTrigger aria-label="Alert sound" className="min-w-0 flex-1">
                    <SelectValue>
                      {ALERT_SOUNDS.some(
                        (s) => s.value === settings.attentionAlertSound,
                      )
                        ? undefined
                        : settings.attentionAlertSound}
                    </SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    {ALERT_SOUNDS.map((sound) => (
                      <SelectItem key={sound.value} value={sound.value}>
                        {sound.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <Button
                  type="button"
                  variant="tonal"
                  className="shrink-0"
                  onClick={() => playAlertCue(settings.attentionAlertSound)}
                  disabled={!hasPreview}
                >
                  {hasPreview ? "Play preview" : "No sound to preview"}
                </Button>
              </div>
            }
          />
        </SettingsGroupCard>
      </SettingsSectionGroup>
    </div>
  );
}
