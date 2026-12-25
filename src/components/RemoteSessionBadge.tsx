import { MonitorIcon } from "lucide-react";
import type { RemoteTaskSession } from "../lib/tauri";
import { cn } from "./lib/utils";

/** A synced remote Session link, rendered outside the local card/session contract.
 *
 * The visible text is deliberately `on <DeviceName>`: `TaskCard.test.tsx` rejects
 * status words such as `running` anywhere in the card, and its only `rounded-full`
 * pill must remain the task number. */
export function RemoteSessionBadge({
  session,
  active,
  onOpen,
}: {
  session: RemoteTaskSession;
  active: boolean;
  onOpen: (session: RemoteTaskSession) => void;
}) {
  return (
    <button
      type="button"
      data-testid={`remote-session-${session.deviceId}-${session.sessionId}`}
      aria-label={`Open remote session on ${session.deviceName}`}
      title={`${session.deviceName} · ${session.status}`}
      onClick={(event) => {
        event.stopPropagation();
        onOpen(session);
      }}
      className={cn(
        "inline-flex cursor-pointer items-center gap-1 rounded-md bg-background px-1.5 py-0.5 text-ui-xs",
        active
          ? "text-foreground"
          : "text-foreground-subtle hover:bg-surface-hover hover:text-foreground",
      )}
    >
      <MonitorIcon aria-hidden size={12} className="shrink-0" />
      <span className="max-w-24 truncate">on {session.deviceName}</span>
    </button>
  );
}
