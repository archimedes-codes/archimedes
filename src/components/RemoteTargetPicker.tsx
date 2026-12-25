import { Monitor } from "lucide-react";
import { useEffect, useState } from "react";
import { remoteListTargets, type RemoteTargetSummary } from "../lib/tauri";
import { useRemoteTarget } from "../store/remoteTarget";
import {
  currentTargetGeneration,
  isCurrentTargetGeneration,
} from "../store/targetGeneration";

/** The launch destination selector shared by the New Task and Task detail dialogs.
 *
 * A native select keeps the footer's existing button census intact: the picker is a
 * combobox, not another aria-labelled button. It is rendered only when the target
 * store already knows about an online paired remote.
 *
 * ON MOUNT it fetches a FRESH `remoteListTargets` and writes the result into the
 * store's `targets` so an expired cached target (its presence lease lapsed while
 * the dialog was closed) is replaced by the live list. The fetch failure degrades
 * to the cached list, never to an empty picker that looks like "nothing paired".
 * The effect is cancellation-guarded so a late response from an unmounted picker
 * (or one superseded by a target switch) cannot overwrite newer store state. */
export function RemoteTargetPicker({
  value,
  onChange,
  disabled = false,
}: {
  value: string | null;
  onChange: (deviceId: string | null) => void;
  disabled?: boolean;
}) {
  const targets = useRemoteTarget((state) => state.targets);
  const switching = useRemoteTarget((state) => state.switching);
  const setTargets = useRemoteTarget((state) => state.setTargets);
  const [freshTargets, setFreshTargets] = useState<RemoteTargetSummary[] | null>(null);

  // On mount, fetch a FRESH target list and publish it into the store so the
  // cached (possibly expired) list is replaced. Cancellation-guarded: a late
  // response after unmount or a target switch must not paint stale targets.
  useEffect(() => {
    if (switching) {
      setFreshTargets(null);
      return;
    }
    let cancelled = false;
    // Discovery belongs to the target generation that mounted this picker.
    // Unmount alone cannot protect the shared store: a switch/disconnect may
    // happen while this promise is still pending, and the late result must not
    // overwrite the newer target's targets or freshTargets.
    const generation = currentTargetGeneration();
    void Promise.resolve(remoteListTargets())
      .then((list) => {
        if (
          cancelled ||
          !list ||
          !isCurrentTargetGeneration(generation)
        )
          return;
        setFreshTargets(list.targets);
        setTargets(list.targets);
      })
      .catch(() => {
        // A failed refresh degrades to the cached list — never to an empty
        // picker that reads as "nothing paired".
        if (!cancelled && isCurrentTargetGeneration(generation))
          setFreshTargets(null);
      });
    return () => {
      cancelled = true;
    };
  }, [switching, setTargets]);

  const shown = freshTargets ?? targets;
  const online = shown.filter(
    (target) => !target.isSelf && Date.parse(target.expiresAt) > Date.now(),
  );
  if (online.length === 0) return null;

  return (
    <label className="flex shrink-0 items-center gap-1.5 text-ui-xs text-foreground-subtle">
      <Monitor className="size-3.5" aria-hidden />
      <span>Run on:</span>
      <select
        aria-label="Run on target"
        value={value ?? ""}
        disabled={disabled || switching}
        onChange={(event) => onChange(event.target.value || null)}
        className="max-w-40 cursor-pointer rounded-md border border-card-border bg-surface px-2 py-1 text-ui-xs text-foreground disabled:cursor-not-allowed disabled:opacity-50"
      >
        <option value="">This PC</option>
        {online.map((target) => (
          <option key={target.deviceId} value={target.deviceId}>
            {target.name}
          </option>
        ))}
      </select>
    </label>
  );
}
