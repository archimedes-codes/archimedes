import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { ReactElement, ReactNode } from "react";
import { CloudUpload, KeyRound, Link2, RefreshCw } from "lucide-react";
import {
  leverEnrol,
  leverLock,
  leverPair,
  leverStatus,
  leverSyncNow,
  leverUnlock,
  getSettings,
  type AppSettings,
  type LeverPairErrorKind,
  type LeverLockOutcome,
  type LeverReplaceOutcome,
  type LeverStatus as LeverStatusState,
  type LeverSyncOutcome,
} from "@/lib/tauri";
import { describeIpcError } from "@/lib/ipcError";
import { useRemoteTarget } from "@/store/remoteTarget";
import { useSettings } from "@/store/settings";
import SpaceSyncLinksCard from "./SpaceSyncLinksCard";
import ReplaceCorpusDialog from "./ReplaceCorpusDialog";
import { MutedCaption } from "@/components/MutedCaption";
import { cn } from "@/components/lib/utils";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import {
  SettingsBadge,
  SettingsDataRow,
  SettingsGroupCard,
} from "./primitives";

/**
 * Settings → Sync: the one screen that makes total sync reachable from a stock
 * install. Three things and no more —
 *
 *  1. **the enable switch** (`AppSettings.lever.enabled`), which is the whole write
 *     path: `saveSettings` writes the COMPLETE document, so turning sync on needs no
 *     new Rust command and this section adds none.
 *  2. **the pairing form** — a base URL and a code the user minted on lever's `/mint`,
 *     calling `leverPair`. INLINE, not a dialog, because it has exactly one caller and
 *     a dialog for one caller is a second place to look for the same button.
 *  3. **the enrolment form** — a password field calling `leverEnrol`, which generates a
 *     random vault key, seals it under the password and stores the wrap (ADR 0149);
 *  4. **the trigger's refusal** — `leverSyncNow`'s `lever_not_enrolled`, rendered as its own
 *     sentence beside the enrolment card it sends the user to.
 *
 * ⚠ **WHY THE FOURTH IS HERE AND NOT BEHIND A BUTTON.** The trigger has no button in this
 * section: the corpus cycle runs on the sync loop's own timer (`lever/sync_loop.rs`'s
 * `Tick::Corpus`), so the only way a user meets the trigger from the panel is through the
 * REFUSAL it produces — an unenrolled install whose tick cannot seal. Rendering that kind
 * as a distinct sentence is what turns "sync is on and nothing happens" into "enrol a
 * password first", and collapsing it into Rust's generic sentence would put the residue
 * report's "worst UX shape available" back on screen.
 *
 * ⚠ **THE PASSWORD NEVER LEAVES THE DOM NODE IT WAS TYPED INTO, and that is the one rule
 * this file exists to keep.** It is an argument to a PBKDF2 derivation and nothing else:
 * it is NOT written to disk, NOT logged, NOT put in the settings document, NOT sent
 * anywhere but the one `invoke`, and NOT held in component state past the call. The
 * enrolment field is therefore UNCONTROLLED with a `ref`, and its value is blanked in the
 * same synchronous block that hands it to Rust — see `EnrolmentCard` for the measured
 * failure of the `useState` and controlled-field shapes this replaces. A password in the
 * React tree for as long as the panel is mounted would be a different secret lifetime from
 * the one ADR 0149 settled on ("typed once, at enrolment, and it never leaves the command
 * that seals"). Unless the separate local-only OS-keyring preference is enabled, the
 * recovered key remains process-memory only; with that preference enabled, the backend
 * also stores it in this device&apos;s OS credential store for restart restore.
 *
 * ⚠ **AND THE ERROR STATES ARE RENDERED DISTINCTLY, each with Rust's own `kind()`
 * verbatim.** Collapsing them was a review finding on the notifier: "already claimed"
 * and "expired" both mean mint another code, but "ownerless" means the device's OWNER
 * has to claim it, "write failed" means the code is spent and a NEW one is needed, and
 * "bad password" is a typo that costs nothing to retype. A user whose device is
 * unowned needs to be TOLD, not left staring at a silent failure.
 */

/** The pairing refusals this section renders a distinct sentence for. */
const PAIRING_KINDS: ReadonlySet<LeverPairErrorKind> = new Set<LeverPairErrorKind>([
  "lever_bad_url",
  "lever_bad_code",
  "lever_pairing_consumed",
  "lever_pairing_gone",
  "lever_unreachable",
  "lever_write_failed",
  "lever_ownerless",
]);

/**
 * The ten enrolment refusals, in the wire's own spelling.
 *
 * A local copy rather than an import of `LeverEnrolErrorKind`, because a `Set` of a
 * type union is a runtime VALUE and the union is only a compile-time one — the set is
 * what makes the panel's "this kind is one I know" branch a check rather than an
 * assertion, and an unknown kind falls through to Rust's own sentence instead of
 * rendering nothing.
 */
const ENROLMENT_KINDS: ReadonlySet<string> = new Set<string>([
  "lever_bad_password",
  "lever_not_paired",
  "lever_ownerless",
  "lever_enrol_crypto",
  "lever_enrol_seal",
  "lever_enrol_unauthenticated",
  "lever_enrol_forbidden",
  "lever_already_enrolled",
  "lever_enrol_write_unknown",
  "lever_unreachable",
]);

/**
 * The trigger's own refusals, in the wire's own spelling — and only the TWO that are the
 * command's OWN.
 *
 * ⚠ **FIVE OF THE EIGHT KINDS `leverSyncNow` CAN ANSWER ARE THE ENROLMENT FAMILY'S,
 * VERBATIM, and they are rendered by {@link EnrolmentRefusal} rather than repeated here**:
 * `lever_not_paired`, `lever_ownerless`, `lever_enrol_unauthenticated`,
 * `lever_enrol_forbidden` and `lever_enrol_seal` are the same five facts a pass can hit
 * that an enrolment can, and the advice is identical. A second copy of their headings would
 * be a second thing to keep in step.
 */
const SYNC_KINDS: ReadonlySet<string> = new Set<string>([
  "lever_not_enrolled",
  "lever_unknown_mode",
]);

/**
 * What a failed call produced, already read off the wire.
 *
 * `kind` is Rust's discriminator and `message` is its sentence; BOTH come from the
 * rejection, and `describeIpcError` reads the `message` out of the `{kind, message}`
 * envelope the hand-written `impl From<…> for InvokeError` builds (ADR 0063).
 */
interface IpcRefusal {
  /** Rust's `kind()`, verbatim — the panel's branch key. */
  kind: string | null;
  /** The sentence to render when `kind` is not one this file knows. */
  message: string;
}

/** Read `{kind, message}` off an `unknown` rejection, defensively. */
function readRefusal(error: unknown): IpcRefusal {
  if (error !== null && typeof error === "object") {
    const record = error as Record<string, unknown>;
    const kind = record["kind"];
    const message = record["message"];
    return {
      kind: typeof kind === "string" ? kind : null,
      message:
        typeof message === "string" && message.length > 0
          ? message
          : describeIpcError(error),
    };
  }
  return { kind: null, message: describeIpcError(error) };
}

export interface SyncSectionProps {
  settings: AppSettings | null;
  onSave: (patch: Partial<AppSettings>) => void;
}

/**
 * Settings → Sync. Returns `null` on a `null` document, the way every other section
 * that takes `settings` does — the page's own loading state owns the empty column.
 */
export default function SyncSection({
  settings,
  onSave,
}: SyncSectionProps): ReactElement | null {
  const activeTarget = useRemoteTarget((s) => s.activeTarget);
  if (settings === null) return null;

  if (activeTarget.kind === "remote") {
    return (
      <div className="space-y-3" data-testid="sync-remote-notice">
        <SettingsGroupCard>
          <SettingsDataRow>
            <div className="flex items-center gap-2 text-ui-base font-medium text-foreground">
              <CloudUpload className="size-4 shrink-0 text-foreground-subtle" />
              <span>Sync &amp; Lever (This PC only)</span>
              <SettingsBadge>Remote: {activeTarget.name}</SettingsBadge>
            </div>
            <MutedCaption as="p" className="mt-1">
              Sync &amp; Lever settings apply to This PC — disconnect from Remote:{" "}
              {activeTarget.name} to manage pairing, vault unlock, space sync links, or
              manual sync.
            </MutedCaption>
          </SettingsDataRow>
        </SettingsGroupCard>
      </div>
    );
  }

  const lever = settings.lever ?? {
    enabled: false,
    notifyQuestions: false,
    notifyFinished: false,
    controlEnabled: false,
  };

  return (
    <div className="space-y-3">
      <SyncStatusProvider>
        <EnableCard lever={lever} onSave={onSave} />
        <ControlCard lever={lever} onSave={onSave} />
        <RememberVaultKeyCard lever={lever} onSave={onSave} />
        <PairingCard />
        <EnrolmentCard />
        <UnlockCard lever={lever} />
        <PairedSpaceLinksCard />
        <SyncCard />
      </SyncStatusProvider>
    </div>
  );
}

/** Share the latest persisted Lever status between the sync cards. */
function SyncStatusProvider({ children }: { children: ReactNode }): ReactElement {
  const [status, setStatus] = useState<LeverStatusState | null>(null);

  const refresh = useCallback(async () => {
    try {
      setStatus(await leverStatus());
    } catch {
      // Status is best-effort. The existing local pairing/enrolment forms remain
      // usable when the status command or deployment is unavailable.
      setStatus(null);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  return (
    <SyncStatusContext.Provider value={{ status, refresh }}>
      {children}
    </SyncStatusContext.Provider>
  );
}

const SyncStatusContext = createContext<{
  status: LeverStatusState | null;
  refresh: () => Promise<void>;
}>({ status: null, refresh: async () => {} });

/** The enable switch — the only write path this section needs. */
function EnableCard({
  lever,
  onSave,
}: {
  lever: NonNullable<AppSettings["lever"]>;
  onSave: (patch: Partial<AppSettings>) => void;
}): ReactElement {
  return (
    <div data-testid="sync-enable-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex items-center justify-between gap-4">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-ui-base font-medium text-foreground">
                <CloudUpload className="size-4 shrink-0 text-foreground-subtle" />
                <span>Sync this device</span>
                {!lever.enabled && <SettingsBadge>Off</SettingsBadge>}
              </div>
              <MutedCaption as="p" className="mt-1">
                Sends this device&apos;s boards, workflows and tasks to the lever
                deployment you pair below. Coding sessions and messages stay on this
                device. Off by default: the integration is opt-in, because it sends
                your state to a server you configured.
              </MutedCaption>
            </div>
            <Switch
              checked={lever.enabled}
              aria-label="Sync this device"
              onCheckedChange={(checked) =>
                onSave({ lever: { ...lever, enabled: checked } })
              }
            />
          </div>
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}

/**
 * The LOCAL-ONLY control-plane switch.
 *
 * ⚠ **THIS IS NOT A SYNCED PREFERENCE.** `controlEnabled` configures THIS device's
 * control plane — the remote event stream and the control routes (beat, release,
 * targets, stream, commands) — and is deliberately excluded from the wire
 * projection (`lever/settings.rs`'s `SettingsSync::project`). Toggling it must not
 * push a document and must not read as a sync change on any other device. The
 * caption says so in the user's language: this switch is about THIS device only.
 *
 * It is a separate switch from "Sync this device" because opening a control stream
 * is a second channel to the same server and must be a separate, explicit choice —
 * a person who wants the corpus but not the remote-control surface can say so.
 */
function ControlCard({
  lever,
  onSave,
}: {
  lever: NonNullable<AppSettings["lever"]>;
  onSave: (patch: Partial<AppSettings>) => void;
}): ReactElement {
  return (
    <div data-testid="sync-control-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="flex items-center justify-between gap-4">
            <div className="min-w-0 flex-1">
              <div className="flex items-center gap-2 text-ui-base font-medium text-foreground">
                <span>Remote control (this device only)</span>
                {!lever.controlEnabled && <SettingsBadge>Off</SettingsBadge>}
              </div>
              <MutedCaption as="p" className="mt-1">
                Opens an HTTP listener on this computer&apos;s network
                interfaces: other devices on the LAN can reach this computer&apos;s
                remote event stream and control routes, and access requires a
                same-user credential. Local only: it is not synced to other
                devices and does not change what gets synced. Off by default.
              </MutedCaption>
            </div>
            <Switch
              checked={lever.controlEnabled}
              aria-label="Remote control (this device only)"
              onCheckedChange={(checked) =>
                onSave({ lever: { ...lever, controlEnabled: checked } })
              }
            />
          </div>
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}

/**
 * LOCAL-ONLY OS-keyring preference for this device's vault key.
 *
 * This field is deliberately outside Lever's synced settings projection. Saving
 * it changes only `settings.json`; it must not change `enabled`, the notification
 * flags, or `controlEnabled`, and it must not be presented as a corpus sync
 * preference. The backend ships it off and enrol/unlock read it when deciding
 * whether to save or restore the key.
 */
function RememberVaultKeyCard({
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

/**
 * The pairing form: base URL, code, one button.
 *
 * ⚠ A REJECTION IS NOT RETRIED HERE AND THE CODE IS NOT REUSED. A 409 or a 410 is
 * terminal — lever&apos;s claim budget is a token bucket with a real cost to spending,
 * and the code is single-use — so the sentence says what to do (mint another) rather
 * than offering a Retry that would spend a second code.
 */
function PairingCard(): ReactElement {
  const { status, refresh } = useContext(SyncStatusContext);
  const [baseUrl, setBaseUrl] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<IpcRefusal | null>(null);
  const [paired, setPaired] = useState<string | null>(null);

  const pair = useCallback(async () => {
    setBusy(true);
    setRefusal(null);
    try {
      const outcome = await leverPair(baseUrl, code);
      // ⚠ THE CODE IS CLEARED ON SUCCESS. It is single-use, and leaving it in the field
      // is leaving a spent credential on screen for anybody who looks over the shoulder.
      setCode("");
      setPaired(outcome.ownerHint);
      await refresh();
    } catch (error) {
      setRefusal(readRefusal(error));
    } finally {
      setBusy(false);
    }
  }, [baseUrl, code, refresh]);

  return (
    <div data-testid="sync-pairing-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="text-ui-base font-medium text-foreground">
            <span className="inline-flex items-center gap-2">
              <Link2 className="size-4 shrink-0 text-foreground-subtle" />
              Pair this device
            </span>
            {status?.paired && status.baseUrl && (
              <span data-testid="sync-persisted-pairing">
                <SettingsBadge>Paired with {status.baseUrl}</SettingsBadge>
              </span>
            )}
          </div>
          <MutedCaption as="p" className="mt-1">
            Mint a pairing code on your lever deployment&apos;s <code>/mint</code> page,
            then paste it below. The code is single-use: a 409 or a 410 means mint another
            one.
          </MutedCaption>
          <div className="mt-3 flex flex-col gap-2">
            <label className="flex flex-col gap-1">
              <span className="text-ui-sm text-foreground-subtle">Deployment URL</span>
              <Input
                type="text"
                value={baseUrl}
                aria-label="Deployment URL"
                placeholder="https://lever.example"
                onChange={(event) => setBaseUrl(event.currentTarget.value)}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="text-ui-sm text-foreground-subtle">Pairing code</span>
              <Input
                type="text"
                value={code}
                aria-label="Pairing code"
                placeholder="lever_pair_…"
                // ⚠ NO TRIMMING, and the reason is Rust's: `commands/lever.rs` shape-
                // checks the code and refuses an unshaped one with `lever_bad_code`
                // BEFORE the claim limiter is spent. A paste with a trailing newline
                // must become a refusal, not a silently different code.
                onChange={(event) => setCode(event.currentTarget.value)}
              />
            </label>
            <div>
              <Button
                type="button"
                variant="default"
                size="sm"
                disabled={busy || baseUrl.length === 0 || code.length === 0}
                onClick={() => void pair()}
              >
                {busy ? "Pairing…" : "Pair this device"}
              </Button>
            </div>
          </div>
          {refusal !== null && <PairingRefusal refusal={refusal} />}
          {paired !== null && (
            <p
              data-testid="sync-paired"
              role="status"
              className="mt-2 text-ui-sm text-foreground-subtle"
            >
              Paired as {paired}. You can enrol an encryption password and turn sync on.
            </p>
          )}
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}

/**
 * A pairing refusal, rendered as its OWN sentence per kind.
 *
 * ⚠ THE SEVEN STRINGS BELOW ARE THE SEVEN `LeverPairError::kind()` VALUES, and they are
 * here rather than collapsed because the ADVICE differs: `lever_ownerless` sends the
 * user to their device's OWNER, `lever_write_failed` tells them the code is spent and a
 * new one is needed, and `lever_bad_code` is a paste problem. Rust&apos;s own `message`
 * rides under each heading, so nothing is lost by naming the state.
 */
function PairingRefusal({ refusal }: { refusal: IpcRefusal }): ReactElement | null {
  const kind = refusal.kind;
  if (kind === null || !PAIRING_KINDS.has(kind as LeverPairErrorKind)) {
    // An unknown kind still gets Rust's sentence — a refusal is never silent, and a
    // backend that grew a kind must not render an empty line.
    return (
      <p role="alert" data-testid="sync-pairing-error" className="mt-2 text-ui-sm text-destructive">
        {refusal.message}
      </p>
    );
  }
  // ⚠ THE NARROWING IS AN `as` AND NOT A TYPE GUARD, and the reason is that `Set.has`
  // does not narrow: `PAIRING_KINDS` is a `ReadonlySet<LeverPairErrorKind>` and
  // `has` takes a `string`. The set is what makes the branch a RUNTIME check rather
  // than an assertion, so the cast is over a value the check above has already proved.
  const heading = PAIRING_HEADINGS[kind as LeverPairErrorKind];
  return (
    <div role="alert" data-testid="sync-pairing-error" data-kind={kind} className="mt-2">
      <p className="text-ui-sm font-medium text-destructive">{heading}</p>
      <p className="mt-0.5 text-ui-sm text-foreground-subtle">{refusal.message}</p>
    </div>
  );
}

/** The seven pairing states, each with the advice that kind needs. */
const PAIRING_HEADINGS: Record<LeverPairErrorKind, string> = {
  lever_bad_url: "That is not a URL.",
  lever_bad_code: "That is not shaped like a pairing code.",
  lever_pairing_consumed: "That code has already been claimed.",
  lever_pairing_gone: "That code is not valid any more.",
  lever_unreachable: "The deployment could not be reached.",
  lever_write_failed:
    "The credential could not be saved — that code is now spent, so mint a new one.",
  lever_ownerless:
    "This device has no owner on the deployment, so it cannot sync. Ask its owner to claim it.",
};

/**
 * The enrolment form: one password field, one button.
 *
 * ⚠ **THE PASSWORD IS AN UNCONTROLLED FIELD, READ ON DEMAND AND BLANKED IN THE SAME
 * SYNCHRONOUS BLOCK AS THE CALL — and the reason is a MEASURED failure of the obvious
 * shape.** A `useState` holds the value in the React tree for as long as the panel is
 * mounted, which is a different secret lifetime from the one ADR 0149 settled on ("typed
 * once, at enrolment, and it never leaves the command that seals"). So the value lives in
 * a `useRef` instead: not part of the render, so no re-render can capture it.
 *
 * ⚠ **AND THE FIELD IS UNCONTROLLED, which is the half that makes the ref's clearing
 * visible.** A controlled field (`value={password}`) re-arms the DOM node on every
 * render, so blanking the ref and re-rendering puts the OLD characters back on screen —
 * measured, in this file's own development: the field still read the password after the
 * call. `defaultValue=""` + a `ref` is the shape that does not: the ref's value is
 * written on mount and nothing re-writes it, so `field.value = ""` is the last word.
 */
function EnrolmentCard(): ReactElement | null {
  const { status, refresh } = useContext(SyncStatusContext);
  const password = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<IpcRefusal | null>(null);
  const [enrolled, setEnrolled] = useState<boolean>(false);

  const enrol = useCallback(async () => {
    // ⚠ READ, BLANK AND CLEAR THE NODE — all three BEFORE the first `await`, so there is
    // no window in which a re-render, a React DevTools snapshot or an error boundary's
    // tree holds it. `password.current` is null only if the field unmounted mid-click,
    // and `?? ""` keeps that a no-op rather than a throw.
    const typed = password.current?.value ?? "";
    if (password.current) password.current.value = "";
    setBusy(true);
    setRefusal(null);
    try {
      const outcome = await leverEnrol(typed);
      // The key is not in this object and must not be asked for. `new_vault_key()`
      // runs once per install and Rust holds the fresh key in the process's memory for
      // the session (ADR 0149). After a restart, an already-enrolled device uses the
      // Unlock card below; this form is for first-time enrolment only.
      setEnrolled(outcome.enrolled);
      await refresh();
    } catch (error) {
      setRefusal(readRefusal(error));
    } finally {
      setBusy(false);
    }
  }, [refresh]);

  if (status?.paired && status.enrolled === true) return null;

  return (
    <div data-testid="sync-enrolment-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="text-ui-base font-medium text-foreground">
            <span className="inline-flex items-center gap-2">
              <KeyRound className="size-4 shrink-0 text-foreground-subtle" />
              Enrol an encryption password
            </span>
          </div>
          <MutedCaption as="p" className="mt-1">
            Archimedes generates a random vault key and seals it under a key derived from
            this password. <strong>The password is never saved</strong> — it is used once,
            to unwrap the key, and Archimedes keeps the key in memory for this session.
            Unless you enable the local-only OS-keyring preference above and then unlock
            again, the key is not stored in that store and a restart requires unlocking
            with your password. If you forget the password and no key is remembered, the
            sealed data cannot be recovered.
          </MutedCaption>
          <div className="mt-3 flex flex-col gap-2">
            <label className="flex flex-col gap-1">
              <span className="text-ui-sm text-foreground-subtle">
                Encryption password (at least 8 characters)
              </span>
              <Input
                // ⚠ `type="password"` IS THE BROWSER'S HALF OF THE SAME RULE: it keeps
                // the value out of shoulder-surfing and out of autofill heuristics. It
                // is NOT a security boundary — the DOM holds the characters — which is
                // why the blanking above exists as well.
                type="password"
                ref={password}
                defaultValue=""
                autoComplete="new-password"
                spellCheck={false}
                aria-label="Encryption password"
                data-testid="sync-enrol-password"
              />
            </label>
            <div>
              <Button
                type="button"
                variant="default"
                size="sm"
                disabled={busy}
                onClick={() => void enrol()}
              >
                {busy ? "Enrolling…" : "Enrol password"}
              </Button>
            </div>
          </div>
          {refusal !== null && <EnrolmentRefusal refusal={refusal} />}
          {enrolled && (
            <p
              data-testid="sync-enrolled"
              role="status"
              className="mt-2 text-ui-sm text-foreground-subtle"
            >
              Enrolled. Your vault key is sealed and held for this session. Enable the
              local-only OS-keyring preference above if you want this device to remember
              it across restarts.
            </p>
          )}
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}

/**
 * An enrolment refusal, rendered as its OWN sentence per kind.
 *
 * ⚠ **NO HEADING HERE MAY NAME THE PASSWORD, AND NONE DOES** — `lever_bad_password`
 * says the password is too SHORT, which is a fact about its length and not about its
 * value. Rust&apos;s own `message` rides under each heading and carries nothing else:
 * `LeverEnrolError`'s variants cannot even be constructed with a secret in them.
 */
function EnrolmentRefusal({
  refusal,
  testId = "sync-enrol-error",
}: {
  refusal: IpcRefusal;
  /** The `data-testid` the caller's own card renders under. */
  testId?: string;
}): ReactElement | null {
  const kind = refusal.kind;
  // ⚠ **THE SET IS `ENROLMENT_KINDS` OR `SYNC_KINDS`, and the reason is that the trigger
  // answers two kinds this file renders through the SAME table: `lever_not_enrolled` (the
  // advice is the enrolment form's, above) and `lever_unknown_mode` (a caller bug, with its
  // own sentence below). An unknown kind still falls through to Rust's own sentence — a
  // refusal is never silent, and a backend that grew a kind must not render an empty line.
  if (kind === null || !(ENROLMENT_KINDS.has(kind) || SYNC_KINDS.has(kind))) {
    return (
      <p
        role="alert"
        data-testid={testId}
        className="mt-2 text-ui-sm text-destructive"
      >
        {refusal.message}
      </p>
    );
  }
  const heading = ENROLMENT_HEADINGS[kind];
  return (
    <div
      role="alert"
      data-testid={testId}
      data-kind={kind}
      className="mt-2"
    >
      <p className="text-ui-sm font-medium text-destructive">{heading}</p>
      <p className="mt-0.5 text-ui-sm text-foreground-subtle">{refusal.message}</p>
    </div>
  );
}

/** The enrolment states, each with the advice that kind needs. */
const ENROLMENT_HEADINGS: Record<string, string> = {
  lever_bad_password: "That password is too short — at least 8 characters.",
  // ⚠ **THE TRIGGER'S OWN KIND, RENDERED HERE AND NOT IN A SECOND TABLE, and the reason is
  // that the advice is IDENTICAL: "enrol a password".** `leverSyncNow` answers
  // `lever_not_enrolled` for an install that never wrapped a key AND for a process that
  // restarted and holds nothing, and both are answered by the form directly above this
  // table.
  lever_not_enrolled:
    "This install has not enrolled an encryption password, so it cannot sync yet — enrol one above.",
  // ⚠ AND THE TRIGGER'S SECOND OWN KIND: a `mode` that is neither `seed`, `cycle` nor
  // `pull`. It is a caller bug rather than a user state, so the sentence names the three
  // words rather than advising an action.
  lever_unknown_mode: "That is not a sync mode — the three are `seed`, `cycle` and `pull`.",
  lever_not_paired:
    "This device is not paired with a lever deployment, so pair it first.",
  lever_ownerless:
    "This device has no owner on the deployment, so it cannot enrol. Re-pair it.",
  lever_enrol_crypto: "The vault key could not be derived or sealed.",
  lever_enrol_seal: "The stored vault row is not one this build can read.",
  lever_enrol_unauthenticated:
    "Lever rejected this device's credential, so it must pair again.",
  lever_enrol_forbidden:
    "This device has no user on the deployment, so it cannot enrol.",
  // ⚠ A REFUSAL THAT PREVENTS CORPUS LOSS, not a convenience: replacing an existing wrap
  // would mint a new vault key and orphan every record sealed under the old one, and lever
  // has no route that could ever hand it back. The sentence says what the user still HAS
  // — their data — rather than only that the button did not work.
  lever_already_enrolled:
    "This account already has an encryption password, so this build cannot replace it without losing access to what is already sealed under it.",
  // ⚠ **THE UNKNOWN OUTCOME IS NOT "the deployment could not be reached"**: the server
  // may have COMMITTED the wrap after the request left, and Rust has RETAINED the
  // freshly minted vault key for this session. The advice is therefore "retry to
  // finish" — the retry reads the row back and the retained key opens the wrap that
  // (possibly) landed — rather than a check-the-network sentence that would send the
  // user into a retry the panel cannot distinguish from a fresh enrolment.
  lever_enrol_write_unknown:
    "The upload's outcome is unknown — the server may have stored your encryption password. Retrying finishes the enrolment.",
  lever_unreachable: "The deployment could not be reached.",
};

function PairedSpaceLinksCard(): ReactElement | null {
  const { status } = useContext(SyncStatusContext);
  return status?.paired ? <SpaceSyncLinksCard /> : null;
}

function UnlockCard({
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

  if (!status?.paired || status.enrolled !== true) return null;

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
              : "Enter the encryption password to unlock this device. The local OS-keyring preference above controls whether this device remembers the key after unlock."}
          </MutedCaption>
          {!status.unlocked && (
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

function UnlockRefusal({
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

/**
 * The trigger: one button that runs a corpus pass now, and the refusal it renders when the
 * install is not ready.
 *
 * ⚠ **THE CYCLE ALSO RUNS ON THE LOOP'S OWN TIMER, and this button is the EXPLICIT half
 * rather than the only half.** `lever/sync_loop.rs`'s `Tick::Corpus` runs a cycle after
 * every settings push, so a paired device syncs without anyone clicking; what this card
 * adds is the ability to ask NOW rather than on the next tick, and — more importantly — the
 * place a user MEETS the refusal. An unenrolled install's tick cannot seal, and without a
 * surface that says so the symptom is "sync is on and nothing happens".
 *
 * ⚠ **NO PASSWORD AND NO KEY IS ASKED FOR HERE, and that is the whole point of the card's
 * shape.** The vault key lives in Rust's process memory for the session (ADR 0149), so an
 * already-enrolled device that is locked must use the Unlock card above. First-time
 * enrolment remains a separate flow; this card does not ask for or persist a secret.
 */
function SyncCard(): ReactElement {
  const { status } = useContext(SyncStatusContext);
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<IpcRefusal | null>(null);
  const [ran, setRan] = useState<LeverSyncOutcome | null>(null);
  const [replaceOpen, setReplaceOpen] = useState(false);
  const [replaced, setReplaced] = useState<LeverReplaceOutcome | null>(null);

  const run = useCallback(async (mode: "seed" | "cycle" | "pull") => {
    setBusy(true);
    setRefusal(null);
    setRan(null);
    setReplaced(null);
    try {
      setRan(await leverSyncNow(mode));
    } catch (error) {
      setRefusal(readRefusal(error));
    } finally {
      setBusy(false);
    }
  }, []);

  return (
    <div data-testid="sync-now-card">
      <SettingsGroupCard>
        <SettingsDataRow>
          <div className="text-ui-base font-medium text-foreground">
            <span className="inline-flex items-center gap-2">
              <RefreshCw className="size-4 shrink-0 text-foreground-subtle" />
              Sync now
            </span>
          </div>
          <MutedCaption as="p" className="mt-1">
            Sync also runs on its own every two minutes once this device is paired and
            enrolled. <strong>Seed</strong> pushes this device&apos;s whole corpus and does
            not disturb the pull position; <strong>Cycle</strong> pushes what changed and
            brings back what other devices sent; <strong>Pull now</strong> is incremental —
            it applies what other devices sent without pushing anything, may retain
            local-only rows and conflicts, and does not overwrite every local edit. It is
            not a full restore.
          </MutedCaption>
          <div className="mt-3 flex flex-wrap gap-2">
            {status?.unlocked && <SettingsBadge>Unlocked</SettingsBadge>}
            <Button
              type="button"
              variant="default"
              size="sm"
              disabled={busy}
              onClick={() => void run("seed")}
            >
              {busy ? "Working…" : "Seed this device"}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => void run("cycle")}
            >
              Run a cycle
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => void run("pull")}
            >
              Pull now
            </Button>
            <Button
              type="button"
              variant="destructive"
              size="sm"
              disabled={busy}
              onClick={() => {
                setRan(null);
                setRefusal(null);
                setReplaced(null);
                setReplaceOpen(true);
              }}
            >
              Replace local corpus
            </Button>
          </div>
          {refusal !== null && (
            refusal.kind === "lever_not_enrolled" &&
            status?.enrolled === true &&
            !status.unlocked ? (
              <UnlockRefusal refusal={refusal} locked />
            ) : (
              <EnrolmentRefusal refusal={refusal} testId="sync-now-error" />
            )
          )}
          {ran !== null && (
            <p
              data-testid="sync-now-done"
              role="status"
              className="mt-2 text-ui-sm text-foreground-subtle"
            >
              {ran.mode === "seed"
                ? `Seeded — ${ran.pushed} record(s) pushed.`
                : ran.mode === "pull"
                  ? `Pulled — 0 pushed; ${ran.applied} applied over ${ran.pages} page(s).`
                  : `Cycle ran — ${ran.pushed} pushed, ${ran.applied} applied.`}
            </p>
          )}
          {replaced !== null && (
            <p
              data-testid="sync-replace-done"
              role="status"
              className="mt-2 text-ui-sm text-foreground-subtle"
            >
              Replaced — {replaced.applied} applied, {replaced.deleted} deleted, {replaced.skipped} skipped over {replaced.pages} page(s).
            </p>
          )}
          <ReplaceCorpusDialog
            open={replaceOpen}
            onClose={() => setReplaceOpen(false)}
            onReplaced={setReplaced}
          />
        </SettingsDataRow>
      </SettingsGroupCard>
    </div>
  );
}
