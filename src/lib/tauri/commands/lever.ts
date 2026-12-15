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
 * ⚠ THE SEND IS NOT WIRED YET. `lever/client.rs` is built by a sibling task in
 * the same wave, so `commands/lever.rs` reaches the transport through a seam
 * (`Notifier` / `set_notifier`) and the registration is the wiring task's. Until
 * it lands, a notify REJECTS with `{kind: "lever_not_wired", message: …}` — an
 * unpaired device is refused out loud rather than answered "queued" for a send
 * that never happened. `src/lib/leverNotifier.ts` swallows a rejection the same
 * way an attention alert that cannot be booked is swallowed: a signal nobody
 * asked for must never break the chat.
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