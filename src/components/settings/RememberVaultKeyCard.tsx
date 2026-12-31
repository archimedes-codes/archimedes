import { useContext } from "react";
import type { ReactElement } from "react";
import { KeyRound } from "lucide-react";
import type { AppSettings } from "@/lib/tauri";
import { MutedCaption } from "@/components/MutedCaption";
import { Switch } from "@/components/ui/switch";
import { SettingsBadge, SettingsDataRow, SettingsGroupCard } from "./primitives";
import { SyncStatusContext } from "./syncShared";

/**
 * LOCAL-ONLY OS-keyring preference for this device's vault key.
 *
 * This field is deliberately outside Lever's synced settings projection. Saving
 * it changes only `settings.json`; it must not change `enabled`, the notification
 * flags, or `controlEnabled`, and it must not be presented as a corpus sync
 * preference.
 *
 * ⚠ **GUIDANCE WHEN ENABLING WHILE ALREADY UNLOCKED (Greptile finding #4).** The
 * switch only saves the preference — it does NOT write the current key to the
 * OS keyring. An already-unlocked user who enables "Remember" is told how to
 * persist the current key: lock, re-enable, and unlock again. The backend writes
 * the key to the keyring during the explicit unlock/enrolment commit
 * (`commit_operation` reads the preference at commit time), so the guidance names
 * that sequence rather than claiming a keyring write that did not happen.
 */
export default function RememberVaultKeyCard({
  lever,
  onSave,
}: {
  lever: NonNullable<AppSettings["lever"]>;
  onSave: (patch: Partial<AppSettings>) => void;
}): ReactElement {
  const { status } = useContext(SyncStatusContext);
  const remembered = lever.rememberVaultKey ?? false;
  const label = "Remember vault key on this device (OS keyring)";
  const showUnlockGuidance =
    !remembered && status?.paired === true && status?.unlocked === true;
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
                Local only: enrolment and password unlock try to store this device&apos;s vault
                key in the OS credential store so restart can restore it without your
                password. A keyring write can fail; the in-memory key remains available
                for this session. Not synced and does not change synced settings. Off by default;
                anyone with access to this device&apos;s credential store may access the
                key. Lock &amp; forget removes it when keyring removal succeeds.
              </MutedCaption>
              {showUnlockGuidance && (
                <MutedCaption
                  as="p"
                  className="mt-1"
                  data-testid="sync-remember-unlock-guidance"
                >
                  The vault is already unlocked, so enabling this does not store the
                  current key yet. To try to persist it, lock the vault, enable this
                  switch, and unlock again with your encryption password. The unlock
                  asks the OS keyring to store the key; if that store is unavailable,
                  the in-memory key still works for this session but restart restore
                  may not.
                </MutedCaption>
              )}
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
