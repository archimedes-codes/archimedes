/**
 * The lever notification signals (card #115, plan D6): ONE command, and the
 * whole IPC half of "tell the user's phone something happened".
 *
 * The command holds NO POLICY, and this wrapper holds none either — the decision
 * is made upstream in `src/lib/leverNotifier.ts`, which reads the two facts that
 * already exist in the renderer (`AttentionSnapshot.waitingIds` for a question,
 * `attention.ts`'s `settled` pulse for a finish) and relays the verdict here.
 * Rust validates lever's two-value vocabulary, logs the Session id, and hands the
 * send to the seam in `commands/lever.rs`.
 *
 * WHAT THE WIRE CARRIES IS ONE KIND AND ONE SESSION ID, and both absences are
 * decisions rather than trimming:
 *
 * - lever's body is a single `{"kind": …}` key and its handler decodes with
 *   `DisallowUnknownFields`, so a `to`, a `subject`, a `body` or a `session_id`
 *   is a **400**, not a hint. Subject and body are composed by lever from a
 *   `switch kind` over two fixed literals — no device-supplied text ever reaches
 *   a message sent under lever's own `From:`.
 * - `sessionId` is therefore NOT sent to lever. It goes to Rust, which LOGS it
 *   (the only record of which Session a signal was about) and checks it names a
 *   Session this app holds before anything is sent.
 *
 * The send IS wired: `lever/notify.rs` installs an `impl Notifier` over
 * `LeverClient::post_notification` from `lib.rs`'s `.setup()`. Two refusals
 * remain and they are DIFFERENT states, not one:
 * `{kind: "lever_not_paired"}` — this device has no stored credential, so there
 * is no server to ask; and `{kind: "lever_not_wired"}` — the slot is empty
 * (startup never ran, or a test cleared it). A device with lever DISABLED has
 * nothing installed either, and `lib.rs` logs which of the three it is.
 * `src/lib/leverNotifier.ts` swallows any rejection the same way an attention
 * alert that cannot be booked is swallowed: a signal nobody asked for must never
 * break the chat.
 */

import { invoke } from "@tauri-apps/api/core";
import type { LeverNotifyOutcome } from "../types";

/**
 * The two notification kinds lever emits (`internal/notify/notifier.go`:
 * `KindQuestion = "question"`, `KindFinished = "finished"`).
 *
 * A union and not a bare `string`, because the two words are lever's wire
 * vocabulary and a third one is refused by Rust with
 * `{kind: "lever_unknown_kind"}` rather than sent to be answered with a 400.
 */
export type LeverNotifyKind = "question" | "finished";

/**
 * Relay one notification signal to lever (the landed `lever_notify`).
 *
 * `sessionId` names the Session the signal is about and is logged by Rust, never
 * sent: lever's decoder refuses a `session_id` key with a 400. Rust also checks
 * it names a Session this app holds before anything is sent, so an id resolved
 * from something other than the store is a rejection rather than mail about a
 * Session the user cannot find.
 *
 * BOTH answers are `Ok` — see {@link LeverNotifyOutcome}. A failure is a
 * rejection, so a caller that must not break the chat catches it.
 */
export async function leverNotify(
  kind: LeverNotifyKind,
  sessionId: string,
): Promise<LeverNotifyOutcome> {
  // The arg keys are camelCase here and map to the Rust `kind` / `session_id`
  // parameters; the command NAME is pinned in `src/lib/tauri.test.ts`, the only
  // place a drift can be caught (no Rust test registers this command over IPC).
  return invoke<LeverNotifyOutcome>("lever_notify", { kind, sessionId });
}

// ---------------------------------------------------------------------------
// Pairing (total sync — the entry point)
// ---------------------------------------------------------------------------

/**
 * ⚠ **DECLARED HERE AND NOT IN `src/lib/tauri/types.ts`, and that is a
 * DELIBERATE DEVIATION from the house pattern rather than an oversight.**
 * `types.ts` is baselined at its ledger row with ZERO headroom
 * (`scripts/file-size-baseline.txt`), and the size ratchet refuses
 * `measured_count > baseline_count` — so an interface added there would redden
 * `check-file-size.sh` and the repair would be a ledger edit outside this
 * feature's ownership. The pairing outcome is declared beside its one wrapper
 * instead, which is also where a reader looks for it: the type and the command
 * that answers it are one subject.
 */
export interface LeverPairOutcome {
  /** `true` on every resolved pairing — a credential is on disk. */
  paired: boolean;
  /**
   * The lever **user id** written into `lever-device.json`'s `owner_hint`.
   *
   * ⚠ IT IS IDENTITY, NEVER A DEVICE NAME. It is the AAD's user half: every
   * record this install seals is authenticated under it, so a device name there
   * would seal this device's records under one AAD and every other device's
   * under another.
   */
  ownerHint: string;
  /** The device's human-supplied label, cosmetic — shown beside the owner. */
  deviceName?: string | null;
}

/**
 * The seven pairing refusals, each with the `kind` Rust puts on the wire.
 *
 * A union and not a bare `string`, because the panel renders each state
 * distinctly and collapsing them was a review finding on the notifier: "already
 * claimed" and "expired" both mean mint another code, but "ownerless" means the
 * device's owner has to claim it, and "write failed" means the code is spent and
 * a NEW one is needed.
 */
export type LeverPairErrorKind =
  | "lever_bad_url"
  | "lever_bad_code"
  | "lever_pairing_consumed"
  | "lever_pairing_gone"
  | "lever_unreachable"
  | "lever_write_failed"
  | "lever_ownerless";

/**
 * Pair this install with a lever deployment: claim a code, store the credential,
 * and refuse an ownerless device (the landed `lever_pair`).
 *
 * The user mints the code on lever's website `/mint` (there is no programmatic
 * mint in the API), pastes it here, and the claim buys a device token that Rust
 * writes 0600 to `lever-device.json`. Rust reads the device's OWNER from
 * `GET /v1/devices/current` and REFUSES the pairing when it comes back empty —
 * `lever_ownerless` — because the owner is the AAD's user half and the wrong AAD
 * is permanent (lever has no delete verb and no GC).
 *
 * ⚠ **A REJECTION IS NOT RETRIED HERE AND THE CODE IS NOT REUSED.** A 409 or a
 * 410 is terminal: lever's claim budget is a token bucket with a real cost to
 * spending, and the code is single-use.
 */
export async function leverPair(baseUrl: string, code: string): Promise<LeverPairOutcome> {
  // The arg keys map to the Rust `base_url` / `code` parameters. The literal
  // `invoke("lever_pair")` is what `scripts/check-commands.sh` counts as this
  // command's consumer, and `src/lib/tauri.test.ts` pins the command NAME.
  return invoke<LeverPairOutcome>("lever_pair", { baseUrl, code });
}

// ---------------------------------------------------------------------------
// Vault enrolment (total sync — the password that wraps the vault key)
// ---------------------------------------------------------------------------

/**
 * ⚠ **DECLARED HERE AND NOT IN `src/lib/tauri/types.ts`**, on the same MEASURED
 * collision the pairing types above record: `types.ts` is baselined at its ledger row
 * with ZERO headroom and the size ratchet refuses `measured_count > baseline_count`, so
 * an interface added there would redden `check-file-size.sh` and the repair would be a
 * ledger edit outside this feature's ownership. Declaring the type beside its one
 * wrapper is also where a reader looks for it: the type and the command that answers it
 * are one subject.
 */
export interface LeverEnrolOutcome {
  /** `true` on every resolved enrolment — the wrap is stored. */
  enrolled: boolean;
  /**
   * The lever **user id** the wrap was sealed under — the AAD's user half, and the key
   * the session's vault-key store is keyed on. Identity, so it is safe to show.
   */
  ownerHint: string;
  /**
   * Whether this process now holds the key it sealed. `true` on every resolved
   * enrolment: `new_vault_key()` runs exactly once per install and its output is never
   * re-derived, so the sealed row is the only durable copy written by first-time
   * enrolment. ⚠ **THE KEY IS NEVER IN THIS PAYLOAD** — it lives in the process's memory
   * only. After a restart, an already-enrolled device uses `leverUnlock`; first-time
   * enrolment remains the separate flow for an account with no stored wrap.
   */
  keyHeldInSession: boolean;
}

/**
 * The eleven enrolment refusals, each with the `kind` Rust puts on the wire.
 *
 * A union and not a bare `string`, because the panel renders each state distinctly and
 * collapsing them was a review finding on the notifier: "your password is too short"
 * and "pair this device first" have different fixes, and `lever_ownerless` needs the
 * user told rather than left staring at a silent failure.
 *
 * ⚠ `lever_unreachable` is SHARED with {@link LeverPairErrorKind} on purpose — the
 * advice for a claim that did not complete and a vault request that did not complete is
 * the same sentence. Everything else here is enrolment's own.
 *
 * ⚠ `lever_enrol_write_unknown` is NOT the same fact as `lever_unreachable`, even
 * though a transport failure raises both: on the WRITE route the server may have
 * COMMITTED the wrap after the request left, so Rust retains the freshly minted vault
 * key and the panel must offer "finish enrolment" (retry) rather than letting the
 * retry meet `lever_already_enrolled`, which cannot tell "someone else's wrap" from
 * "my own PUT that landed".
 */
export type LeverEnrolErrorKind =
  | "lever_bad_password"
  | "lever_not_paired"
  | "lever_ownerless"
  | "lever_already_enrolled"
  | "lever_enrol_crypto"
  | "lever_enrol_seal"
  | "lever_enrol_unauthenticated"
  | "lever_enrol_forbidden"
  | "lever_enrol_write_unknown"
  | "lever_vault_locked"
  | "lever_unreachable";

/**
 * Enrol an encryption password: Rust generates a random 32-byte vault key, seals it
 * under a PBKDF2 key derived from `password`, and `PUT`s the wrap to
 * `GET /v1/sync/vault` (the landed `lever_enrol`, specified by ADR 0149).
 *
 * ⚠ **THE PASSWORD IS AN ARGUMENT TO A DERIVATION AND NOTHING ELSE.** It crosses the
 * wire once, reaches the KDF, and is dropped: no log line, no error sentence and no
 * field of {@link LeverEnrolOutcome} carries it, and a caller must not hold it past this
 * call — no `useState`, no store, no `localStorage`, no URL. A caller that did would
 * have written the one secret this whole feature exists to never write down.
 *
 * ⚠ **THE VAULT KEY IS NOT IN THE ANSWER, and that absence is the design.** Rust holds
 * it in the process's memory for the session, keyed on `ownerHint`, because
 * `new_vault_key()` runs exactly once per install and its output is never re-derived:
 * the sealed row is the only durable copy written by first-time enrolment. The separate
 * unlock flow reads the existing wrapped key through lever's authenticated key-delivery
 * route (`GET /v1/sync/vault/key`); it does not return the unwrapped key over IPC. An enrolment
 * that returned the key instead would put 32 raw key bytes on the IPC wire, which is the same
 * leak the Rust side's hand-written `Debug` refuses.
 *
 * A REJECTION IS NOT RETRIED HERE. A 401 means pair again; a 403 means this device has
 * no user; `lever_bad_password` is a typo and costs nothing to retype.
 */
export async function leverEnrol(password: string): Promise<LeverEnrolOutcome> {
  // ⚠ THE ARG KEY IS `password`, matching the Rust parameter's name, and the value is
  // forwarded VERBATIM — no trimming. The floor is counted in RUNES by Rust
  // (`MIN_PASSWORD_RUNES`, 8), so a wrapper that trimmed would turn a password with a
  // meaningful trailing space into a DIFFERENT password rather than into a refusal.
  // The literal `invoke("lever_enrol")` is what `scripts/check-commands.sh` counts as
  // this command's consumer.
  return invoke<LeverEnrolOutcome>("lever_enrol", { password });
}

/** The persisted pairing and vault-key state shown in Settings → Sync. */
export interface LeverStatus {
  paired: boolean;
  baseUrl?: string | null;
  /** `null` means Lever could not be reached; it is not a negative enrolment answer. */
  enrolled: boolean | null;
  unlocked: boolean;
}

export interface LeverUnlockOutcome {
  unlocked: boolean;
}

/** The result of a lock attempt, mirroring Rust's `LeverLockOutcome`. */
export interface LeverLockOutcome {
  /** The in-memory key was cleared. */
  locked: boolean;
  /** Whether the OS keyring entry was confirmed removed. */
  keyringRemoved: boolean;
  /** Whether the persisted `rememberVaultKey` preference was disabled. */
  rememberDisabled: boolean;
  /** A UI-ready, secret-free description of a complete or partial lock. */
  status: string;
}

/** The structured refusals returned by `lever_unlock`. */
export type LeverUnlockErrorKind =
  | "lever_bad_password"
  | "lever_not_paired"
  | "lever_ownerless"
  | "lever_not_enrolled"
  | "lever_wrong_password"
  | "lever_unlock_kdf_unsupported"
  | "lever_unauthenticated"
  | "lever_forbidden"
  | "lever_vault_locked"
  | "lever_unreachable";

/** Read pairing, enrolment and process-local unlock state. */
export async function leverStatus(): Promise<LeverStatus> {
  return invoke<LeverStatus>("lever_status");
}

/** Unlock an already-enrolled vault with the typed password. */
export async function leverUnlock(password: string): Promise<LeverUnlockOutcome> {
  // `config_dir` is Tauri managed state on the Rust command, not an IPC argument.
  return invoke<LeverUnlockOutcome>("lever_unlock", { password });
}

/** Lock this device's vault and report exactly which persistent state was removed. */
export async function leverLock(): Promise<LeverLockOutcome> {
  // Both directories are Tauri managed state; the renderer sends no payload.
  return invoke<LeverLockOutcome>("lever_lock");
}

export interface LeverReplaceOutcome {
  /** How many remote records landed (upserted or deleted by tombstone). */
  applied: number;
  /** In-scope local rows deleted because they were absent remotely. */
  deleted: number;
  /** Legacy coding-session records skipped; their local rows were preserved. */
  skipped: number;
  /** The snapshot boundary the local cursor advanced to, never backward. */
  cursor: number;
  /** How many snapshot pages were fetched. */
  pages: number;
}

/** The Replace-specific refusals, in Rust's wire spelling. */
export type LeverReplaceErrorKind =
  | "lever_not_enrolled"
  | "lever_not_paired"
  | "lever_ownerless"
  | "lever_enrol_unauthenticated"
  | "lever_enrol_forbidden"
  | "lever_enrol_seal"
  | "lever_snapshot_unsupported"
  | "lever_snapshot_incomplete"
  | "lever_snapshot_invalid"
  | "lever_replace_conflict"
  | "lever_cursor_ahead"
  | "lever_unreachable";

/** The structured refusal returned by `lever_replace_corpus`. */
export interface LeverReplaceError {
  kind: LeverReplaceErrorKind;
  message: string;
}

/**
 * Replace the in-scope synced corpus from one complete Lever snapshot.
 *
 * This is a separate destructive command, not a fourth `leverSyncNow` mode. The
 * caller must obtain explicit confirmation first; this wrapper performs no
 * confirmation and sends no arguments.
 */
export async function leverReplaceCorpus(): Promise<LeverReplaceOutcome> {
  return invoke<LeverReplaceOutcome>("lever_replace_corpus");
}

// ---------------------------------------------------------------------------
// The trigger (total sync — seed once, then a cycle on the loop's timer)
// ---------------------------------------------------------------------------

/**
 * ⚠ **DECLARED HERE AND NOT IN `src/lib/tauri/types.ts`**, on the same MEASURED
 * collision the pairing and enrolment types above record: `types.ts` is baselined at its
 * ledger row with ZERO headroom and the size ratchet refuses `measured_count >
 * baseline_count`, so an interface added there would redden `check-file-size.sh` and the
 * repair would be a ledger edit outside this feature's ownership. Declaring the type beside
 * its one wrapper is also where a reader looks for it.
 */
export interface LeverSyncOutcome {
  /** Which pass ran — `"seed"`, `"cycle"` or `"pull"`, Rust's own spelling. */
  mode: "seed" | "cycle" | "pull";
  /** How many records the push sent. */
  pushed: number;
  /**
   * The cursor the last page named — and on a SEED, the cursor the pass was LEFT AT,
   * because a seed does not move it. A seed pushes and does not pull, so there is no page
   * to name a cursor from and `0` is the honest answer rather than the stored one.
   */
  cursor: number;
  /** How many pull requests the pass spent. */
  pages: number;
  /**
   * How many records the pull APPLIED — the far side's edits, which is the number a user
   * watching a second device's changes arrive is watching.
   */
  applied: number;
  // ⚠ **`keyRecovered` WAS DELETED FROM THIS MIRROR, and the deletion mirrors Rust's.**
  // It was documented as "whether this pass recovered the key by opening the sealed blob",
  // a state no pass can reach (`seal::vault_unwrap` has no non-test caller), so it travelled
  // as a hard-coded `false` on every single call. An always-`false` bool reads as a feature
  // a caller can branch on, which is worse than no field at all.
  //
  // Key recovery uses lever's existing delivery route (`GET /v1/sync/vault/key`) and the
  // separate unlock flow. The sync outcome still reports only whether the process holds
  // the key: a caller that wants that fact asks the session-store read, not a new field.
}

/**
 * The seven ways a sync pass is refused, each with the `kind` Rust puts on the wire.
 *
 * ⚠ **FIVE ARE THE ENROLMENT FAMILY'S, VERBATIM, and that is deliberate rather than
 * lazy.** `lever_not_paired`, `lever_ownerless`, `lever_enrol_unauthenticated`,
 * `lever_enrol_forbidden` and `lever_enrol_seal` are the same five facts a pass can hit
 * that an enrolment can, and the panel's advice for each is identical. The TWO that are
 * this command's OWN are `lever_not_enrolled` and `lever_unknown_mode`.
 *
 * ⚠ **`lever_not_enrolled` IS THE ONE THE PANEL BRANCHES ON HARDEST.** It is the
 * difference between "seed your corpus" and "seed a corpus nobody can ever recover":
 * `GET /v1/sync/vault` answers **200** with `has_vault_key: false` for every user who
 * never wrapped a key and NEITHER push route is vault-gated, so without the refusal a
 * device can push a whole corpus having never wrapped one — and lever has no delete verb
 * and no GC, so those rows are permanent.
 */
export type LeverSyncErrorKind =
  | "lever_not_enrolled"
  | "lever_not_paired"
  | "lever_ownerless"
  | "lever_enrol_unauthenticated"
  | "lever_enrol_forbidden"
  | "lever_enrol_seal"
  | "lever_unreachable"
  | "lever_unknown_mode";

/**
 * Run ONE sync pass now: `"seed"` pushes the whole corpus, `"cycle"` drains the park,
 * pushes the dirty set and applies every page that comes back, and `"pull"` drains the
 * park and applies every page WITHOUT pushing anything (the landed `lever_sync_now`).
 *
 * ⚠ **PULL IS INCREMENTAL, NOT A FULL RESTORE.** It starts at the stored cursor, applies
 * remote updates/tombstones through the normal apply path, preserves local-only rows and
 * the existing conflict rules, and does not overwrite every local edit. Pre-existing
 * dirty rows stay on the queue unpushed. Replace is a separate confirmed command
 * (Task 5) and is NOT a mode of this one.
 *
 * ⚠ **THE UNWRAPPED KEY IS IN RUST'S PROCESS MEMORY AND NOWHERE ELSE, so a restart locks
 * the vault.** Rust holds it for the life of the process, keyed on the lever user id, and
 * NEVER writes it to disk; a process restart requires `leverUnlock` for an
 * already-enrolled device, while an account with no stored wrap still needs first-time
 * enrolment. A caller must not hold a password or a key past a call — no `useState`, no
 * store, no `localStorage` — and there is nothing in this payload to hold.
 *
 * ⚠ **A SEED ON AN UNENROLLED USER IS REFUSED WITH `lever_not_enrolled`, and the reason is
 * worth reading before changing the branch.** Neither push route is vault-gated, so the
 * refusal is the only thing between "seeded" and "seeded, unrecoverably".
 *
 * A REJECTION IS NOT RETRIED HERE. A 401 means pair again; a 403 means this device has no
 * user; `lever_unknown_mode` is a caller bug and costs nothing to fix at the call site.
 */
export async function leverSyncNow(mode: "seed" | "cycle" | "pull"): Promise<LeverSyncOutcome> {
  // The arg key is `mode`, matching the Rust parameter's name, and the value is forwarded
  // VERBATIM — no trimming and no case folding, because Rust refuses a third word with
  // `lever_unknown_mode` rather than normalising it into a different argument. The literal
  // `invoke("lever_sync_now")` is what `scripts/check-commands.sh` counts as this command's
  // consumer.
  return invoke<LeverSyncOutcome>("lever_sync_now", { mode });
}
