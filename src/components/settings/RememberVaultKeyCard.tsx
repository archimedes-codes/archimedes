import type { ReactElement } from "react";
import { KeyRound } from "lucide-react";
import type { AppSettings } from "@/lib/tauri";
import { MutedCaption } from "@/components/MutedCaption";
import { Switch } from "@/components/ui/switch";
import { SettingsBadge, SettingsDataRow, SettingsGroupCard } from "./primitives";

/**
 * LOCAL-ONLY OS-keyring preference for this device's vault key.
 *
 * This field is deliberately outside Lever's synced settings projection. Saving
 * it changes only `settings.json`; it must not change `enabled`, the notification
 * flags, or `controlEnabled`, and it must not be presented as a corpus sync
 * preference.
 */
export default function RememberVaultKeyCard({
  lever,
  onSave,
}: {
  lever: NonNullable<AppSettings["lever"]>;
  onSave: (patch: Partial<AppSettings>) => void;
}): ReactElement {
  const remembered = lever.rememberVaultKey ?? false;
  const label = "Remember vault key on this device (OS keyring)";
  return (
    <div data-testid="sync-remember-vault-key-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex items-center justify-between gap-4">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-ui-base font-medium text-foreground">
                <KeyRound className="size-4 shrink-0 text-foreground-subtle" />
                <span>{label}</span>
                {!remembered && <SettingsBadge>Off</SettingsBadge>}
              </div>
              <MutedCaption as="p" className="mt-1">
                Local only: enrolment and password unlock store this device&apos;s vault
                key in the OS credential store so restart can restore it without your
                password. Not synced and does not change synced settings. Off by default;
                anyone with access to this device&apos;s credential store may access the
                key. Lock &amp; forget removes it when keyring removal succeeds.
              </MutedCaption>
            </div>
            <Switch
              checked={remembered}
              aria-label={label}
              onCheckedChange={(checked) =>
                onSave({ lever: { ...lever, rememberVaultKey: checked } })
              }
            />
          </div>
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}
