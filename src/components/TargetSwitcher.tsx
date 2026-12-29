import { useEffect, useState } from "react";
import { Check, ChevronDown, Monitor, Wifi, WifiOff } from "lucide-react";
import {
  remoteListTargets,
  type RemoteTargetSummary,
} from "../lib/tauri";
import { useRemoteTarget } from "../store/remoteTarget";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";
import { cn } from "./lib/utils";

/**
 * The desktop TargetSwitcher: a compact Radix dropdown mounted directly BELOW
 * `ModeSwitcher` in `LeftSidebarShell`, naming the target this install is
 * talking to.
 *
 * THE TWO ARMS. Local wears a green dot (`bg-success`, the same token the
 * traffic-light `working` state uses) and the label "This PC". A connected
 * remote wears the primary accent (`bg-primary`, the palette's own accent —
 * deliberately DISTINCT from the green so the two targets are never
 * confusable at a glance) and the label "Remote: <DeviceName>".
 *
 * ON OPEN the dropdown fetches a FRESH `remoteListTargets` rather than reading
 * the store's cached `targets`: the presence beat changes while the menu is
 * closed, and a stale list would offer a target that is no longer there (or
 * hide one that just appeared). The fetch failure degrades to the cached list,
 * never to an empty menu that looks like "no targets paired".
 *
 * THE LIST holds "This PC (Local)" plus the live paired targets. Liveness is
 * the PRESENCE LEASE, not the beat's `will`: `will` declares what a target's
 * disappearance means (`offline`/`busy`/`shutdown`) and this implementation
 * beats with `will: "offline"` on every tick, so filtering on it would hide
 * every healthy target. A target whose lease (`expiresAt`) has not yet passed
 * is live; one whose lease has lapsed is not offered. Each row carries a LAN
 * reachability indicator: a `Wifi` glyph when the summary has at least one
 * `lanAddrs` entry (the connect dial has something to dial) and a
 * `WifiOff` glyph when it does not. The indicator is informational; the row is
 * still selectable, because Rust's dial re-resolves candidates itself.
 *
 * A "Disconnect" action appears only while a remote is connected, and every
 * action is disabled while `switching` so a double click cannot race two
 * switches through the store's guard.
 *
 * DRAG-REGION SAFETY. This component lives in the sidebar, BELOW the chrome
 * bar — the only `data-tauri-drag-region="deep"` element in the app — so it can
 * never collide with the window drag region. The trigger still carries
 * `data-tauri-drag-region="false"` for the same reason `SpaceTabs`' pills do:
 * if the sidebar is ever moved under a drag region, the interactive element
 * opts out explicitly rather than relying on where it happens to sit.
 */
export default function TargetSwitcher() {
  const activeTarget = useRemoteTarget((s) => s.activeTarget);
  const targets = useRemoteTarget((s) => s.targets);
  const switching = useRemoteTarget((s) => s.switching);
  const switchToRemote = useRemoteTarget((s) => s.switchToRemote);
  const switchToLocal = useRemoteTarget((s) => s.switchToLocal);
  const error = useRemoteTarget((s) => s.error);
  const [open, setOpen] = useState(false);
  const [freshTargets, setFreshTargets] =
    useState<RemoteTargetSummary[] | null>(null);

  // On open, fetch a FRESH target list. The cached store list is the
  // backstop, not the source: presence beats land while the menu is closed.
  useEffect(() => {
    if (switching || !open) {
      // A switch invalidates the list fetched for the previous target. Do not
      // keep showing freshTargets after the store's cached list was cleared.
      setFreshTargets(null);
      return;
    }
    let cancelled = false;
    void remoteListTargets()
      .then((list) => {
        if (!cancelled) setFreshTargets(list.targets);
      })
      .catch(() => {
        // A failed refresh degrades to the cached list — never to an empty
        // menu that reads as "nothing paired".
        if (!cancelled) setFreshTargets(null);
      });
    return () => {
      cancelled = true;
    };
  }, [open, switching]);

  const shown = freshTargets ?? targets;
  // Liveness = the presence lease has not lapsed. `will` is the beat's
  // disappearance declaration (this implementation always beats
  // `will: "offline"`), so it must NOT be used as a liveness filter.
  const now = Date.now();
  const online = shown.filter(
    (t) => !t.isSelf && (!t.expiresAt || Date.parse(t.expiresAt) > now),
  );
  const isRemote = activeTarget.kind === "remote";

  return (
    <div
      data-testid="target-switcher"
      className="flex shrink-0 items-center px-3 py-2"
    >
      <DropdownMenu open={open} onOpenChange={setOpen}>
        <DropdownMenuTrigger asChild>
          <button
            type="button"
            data-testid="target-switcher-trigger"
            data-tauri-drag-region="false"
            disabled={switching}
            aria-label={
              isRemote
                ? `Remote target: ${activeTarget.name}`
                : "Local target: This PC"
            }
            className={cn(
              "flex h-8 w-full items-center gap-2 rounded-full border border-transparent px-3 text-left text-ui-sm transition-colors",
              "hover:bg-surface-hover focus-visible:outline-none",
              isRemote
                ? "bg-primary/10 text-foreground"
                : "bg-surface text-foreground-subtle",
            )}
          >
            <span
              data-testid="target-switcher-dot"
              className={cn(
                "size-2 shrink-0 rounded-full",
                isRemote ? "bg-primary" : "bg-success",
              )}
            />
            <span className="min-w-0 flex-1 truncate">
              {isRemote ? `Remote: ${activeTarget.name}` : "This PC"}
            </span>
            <ChevronDown className="size-3.5 shrink-0 opacity-60" />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent side="top" align="start" className="w-56">
          <DropdownMenuItem
            data-testid="target-switcher-local"
            disabled={switching || !isRemote}
            onSelect={() => {
              if (!isRemote) return;
              void switchToLocal();
            }}
          >
            <Monitor className="size-4" />
            <span className="flex-1">This PC (Local)</span>
            {!isRemote && <Check className="size-4" />}
          </DropdownMenuItem>
          {online.map((target) => {
            const connected =
              isRemote && activeTarget.deviceId === target.deviceId;
            const reachable = target.lanAddrs.length > 0;
            return (
              <DropdownMenuItem
                key={target.deviceId}
                data-testid={`target-switcher-remote-${target.deviceId}`}
                disabled={switching || connected}
                onSelect={() => {
                  if (connected) return;
                  void switchToRemote(target);
                }}
              >
                {reachable ? (
                  <Wifi className="size-4" data-testid="target-lan-online" />
                ) : (
                  <WifiOff
                    className="size-4"
                    data-testid="target-lan-unreachable"
                  />
                )}
                <span className="min-w-0 flex-1 truncate">{target.name}</span>
                {connected && <Check className="size-4" />}
              </DropdownMenuItem>
            );
          })}
          {isRemote && (
            <DropdownMenuItem
              data-testid="target-switcher-disconnect"
              variant="destructive"
              disabled={switching}
              onSelect={() => {
                void switchToLocal();
              }}
            >
              Disconnect
            </DropdownMenuItem>
          )}
        </DropdownMenuContent>
      </DropdownMenu>
      {error !== null && (
        <p role="alert" data-testid="target-switcher-error" className="px-1 text-ui-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
