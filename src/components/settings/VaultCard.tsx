import { useContext, useRef, useState } from "react";
import type { ReactElement } from "react";
import { KeyRound } from "lucide-react";
import {
  leverLock,
  leverUnlock,
  getSettings,
  type AppSettings,
  type LeverLockOutcome,
} from "@/lib/tauri";
import { useSettings } from "@/store/settings";
import { MutedCaption } from "@/components/MutedCaption";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SettingsBadge, SettingsDataRow, SettingsGroupCard } from "./primitives";
import { SyncStatusContext, readRefusal, type IpcRefusal } from "./syncShared";

/**
 * The Vault card and its refusal renderer, extracted from `SyncSection.tsx` on
 * ADR 0113's subject-boundary rule: `SyncSection.tsx` was crossing the 700-line
 * seed threshold, and the vault unlock/lock card is a subject of its own.
 *
 * ⚠ ** Greptile finding #3:** the card renders for EVERY paired device,
 * independent of server enrolment. `enrolled === null` means Lever is unreachable
 * (offline) — the local Lock must still be available so the user can clear the
 * process key. Password unlock is gated on `enrolled === true`, since an
 * unenrolled or unknown device has no wrap to unlock.
 */
export function UnlockCard({
  lever,
}: {
  lever: NonNullable<AppSettings["lever"]>;
}): ReactElement | null {
  const { status, refresh } = useContext(SyncStatusContext);
  const password = useRef<HTMLInputElement>(null);
  const [unlockBusy, setUnlockBusy] = useState(false);
  const [lockBusy, setLockBusy] = useState(false);
  const [refusal, setRefusal] = useState<IpcRefusal | null>(null);
  const [lockOutcome, setLockOutcome] = useState<LeverLockOutcome | null>(null);
  const [lockError, setLockError] = useState<IpcRefusal | null>(null);

  if (!status?.paired) return null;

  const unlock = async () => {
    const typed = password.current?.value ?? "";
    if (password.current) password.current.value = "";
    setUnlockBusy(true);
    setRefusal(null);
    setLockOutcome(null);
    setLockError(null);
    try {
      await leverUnlock(typed);
      await refresh();
    } catch (error) {
      setRefusal(readRefusal(error));
    } finally {
      setUnlockBusy(false);
    }
  };

  const lock = async () => {
    setLockBusy(true);
    setRefusal(null);
    setLockOutcome(null);
    setLockError(null);
    try {
      const outcome = await leverLock();
      setLockOutcome(outcome);
      // Rust disables this preference as part of Lock. Re-read the document through
      // the existing settings store so the rendered switch reflects that write; do
      // NOT call onSave here. `onSave` writes the COMPLETE document from the stale
      // props and can undo Rust's settings update or overwrite a concurrent edit.
      if (outcome.rememberDisabled) {
        try {
          const fresh = await getSettings();
          useSettings.getState().setSettings(fresh);
        } catch {
          // The lock outcome and status refresh still report the backend result. A
          // failed read must not trigger a stale whole-document save.
        }
      }
      await refresh();
    } catch (error) {
      setLockError(readRefusal(error));
    } finally {
      setLockBusy(false);
    }
  };

  const lockComplete =
    lockOutcome !== null &&
    lockOutcome.locked &&
    lockOutcome.keyringRemoved &&
    lockOutcome.rememberDisabled;

  return (
    <div data-testid="sync-unlock-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex items-center gap-2 text-ui-base font-medium text-foreground">
            <KeyRound className="size-4 shrink-0 text-foreground-subtle" />
            <span>Vault</span>
            <SettingsBadge>{status.unlocked ? "Unlocked" : "Locked"}</SettingsBadge>
          </div>
          <MutedCaption as="p" className="mt-1">
            Paired with {status.baseUrl}. {status.unlocked
              ? lever.rememberVaultKey
                ? "The vault key is held for this session and this device is configured to remember it in the local OS keyring."
                : "The vault key is held for this session only; restarting requires your encryption password."
              : status.enrolled === true
                ? "Enter the encryption password to unlock this device. The local OS-keyring preference above controls whether this device remembers the key after unlock."
                : status.enrolled === false
                  ? "This device has not enrolled an encryption password yet — enrol one below. The Lock button clears any key held in this process."
                  : "Lever is unreachable, so enrolment status is unknown. The Lock button clears any key held in this process; unlock requires a connection."}
          </MutedCaption>
          {!status.unlocked && status.enrolled === true && (
            <div className="mt-3 flex flex-col gap-2">
              <Input
                type="password"
                ref={password}
                defaultValue=""
                autoComplete="current-password"
                spellCheck={false}
                aria-label="Vault password"
                data-testid="sync-unlock-password"
              />
              <div>
                <Button type="button" size="sm" disabled={unlockBusy || lockBusy} onClick={() => void unlock()}>
                  {unlockBusy ? "Unlocking…" : "Unlock vault"}
                </Button>
              </div>
            </div>
          )}
          <div className="mt-3">
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={unlockBusy || lockBusy}
              onClick={() => void lock()}
            >
              {lockBusy ? "Locking…" : "Lock & forget vault key"}
            </Button>
          </div>
          {refusal !== null && <UnlockRefusal refusal={refusal} />}
          {lockError !== null && (
            <p role="alert" data-testid="sync-lock-error" className="mt-2 text-ui-sm text-destructive">
              {lockError.message}
            </p>
          )}
          {lockOutcome !== null && (
            <p
              data-testid="sync-lock-outcome"
              role={lockComplete ? "status" : "alert"}
              className={cn(
                "mt-2 text-ui-sm",
                lockComplete ? "text-foreground-subtle" : "text-destructive",
              )}
            >
              {lockComplete
                ? "Vault locked. The key was removed from this process and the OS keyring, and Remember vault key was turned off."
                : `${lockOutcome.status} Memory: ${lockOutcome.locked ? "key cleared" : "key may remain"}. OS keyring: ${lockOutcome.keyringRemoved ? "entry removed" : "removal not confirmed; an entry may remain"}. Remember vault key: ${lockOutcome.rememberDisabled ? "turned off" : "may still be enabled"}.`}
            </p>
          )}
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}

export function UnlockRefusal({
  refusal,
  locked = false,
}: {
  refusal: IpcRefusal;
  /** Whether the refusal describes an enrolled device whose key is not held. */
  locked?: boolean;
}): ReactElement {
  const headings: Record<string, string> = {
    lever_wrong_password: "That password does not open this vault.",
    lever_bad_password: "Enter a password of at least 8 characters.",
    lever_not_enrolled: locked
      ? "This device is locked. Unlock the vault above."
      : "This account has not enrolled an encryption password — enrol one above.",
    lever_vault_locked:
      "This vault operation was superseded by a lock or another vault operation. Unlock with the encryption password again.",
    lever_unreachable: "The deployment could not be reached.",
  };
  const kind = refusal.kind ?? "";
  return (
    <div role="alert" data-testid="sync-unlock-error" data-kind={kind || undefined} className="mt-2">
      <p className="text-ui-sm font-medium text-destructive">
        {headings[kind] ?? "The vault could not be unlocked."}
      </p>
      <p className="mt-0.5 text-ui-sm text-foreground-subtle">{refusal.message}</p>
    </div>
  );
}
