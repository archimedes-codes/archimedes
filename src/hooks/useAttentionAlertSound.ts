import { useEffect } from "react";
import { listenAttentionAlertSound } from "../lib/tauri";
import { playAlertCue } from "../lib/alertSound";
import { useRemoteTarget } from "../store/remoteTarget";

/**
 * The APP-SCOPED Attention-alert cue listener (ADR 0133) — mounted with `App`
 * beside `useAttentionAlert()` and `useAttentionAlertClick()`, NOT with the
 * workspace: the workspace unmounts while the Settings page is open and an alert
 * legitimately fires there, which is `App.tsx`'s own stated reason for the click
 * listener and applies here unchanged. A cue mounted inside the view ternary
 * would not exist at the moment the alert arrives.
 *
 * The payload's `sound` is handed to `playAlertCue` VERBATIM. That is the whole
 * client-side contract of ADR 0133's no-clamping rule: the id arrives straight
 * from `settings.json`, `system` / `none` / a hand-edited `"Pop"` all reach the
 * lookup and find no entry, and the lookup's miss — not a check in this hook — is
 * what keeps the window quiet. A guard here would be a second, divergent copy of
 * the same rule.
 *
 * NO SETTINGS READ, DELIBERATELY, and it is a correctness claim rather than
 * economy: the id travels on the event, so this effect registers exactly once
 * per mount and holds no store subscription. Reading the settings store here
 * would re-run the effect on every settings write — and a re-registration in the
 * middle of an alert's delivery is how a cue gets dropped or doubled. The value
 * the cue needs is already in the payload; Rust read the document when it decided
 * to emit.
 *
 * The cleanup repeats `useAttentionAlertClick`'s pattern exactly (the wrapper's
 * `listen()` is async, so cleanup awaits the pending registration before
 * unlistening): React StrictMode re-runs the effect in dev, and a listener that
 * never gets unregistered plays every cue twice.
 */
export function useAttentionAlertSound(): void {
  const isRemoteTarget = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  useEffect(() => {
    if (isRemoteTarget) return;
    const unlistenPromise = listenAttentionAlertSound((payload) => {
      // Fire-and-forget: never `await` a cue here. A decoder that stalls must
      // not hold up the event callback, and `playAlertCue` returns `void` so
      // there is nothing to await even by accident.
      playAlertCue(payload.sound);
    });
    return () => {
      unlistenPromise.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [isRemoteTarget]);
}
