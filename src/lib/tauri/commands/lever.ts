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