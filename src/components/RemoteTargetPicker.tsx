import { Monitor } from "lucide-react";
import { useRemoteTarget } from "../store/remoteTarget";

/** The launch destination selector shared by the New Task and Task detail dialogs.
 *
 * A native select keeps the footer's existing button census intact: the picker is a
 * combobox, not another aria-labelled button. It is rendered only when the target
 * store already knows about an online paired remote. */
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
  const online = targets.filter(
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
