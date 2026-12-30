import { useState, type ReactNode } from "react";
import {
  ArchiveIcon,
  ArchiveXIcon,
  CopyIcon,
  FolderOpenIcon,
  MonitorIcon,
  SendIcon,
  SquareIcon,
  Trash2Icon,
} from "lucide-react";
import {
  externalOpen,
  remoteListTargets,
  sendSessionToRemote,
  type RemoteTargetSummary,
} from "../../lib/tauri";
import { describeIpcError } from "../../lib/ipcError";
import { useRemoteTarget } from "../../store/remoteTarget";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "../ui/context-menu";

export interface SessionContextMenuProps {
  sessionId: string;
  cwd?: string;
  isLive?: boolean;
  onStop?: () => void;
  onArchive?: () => void;
  onUnarchive?: () => void;
  onDelete?: () => void;
  children: ReactNode;
}

/**
 * Right-click context menu for a sidebar session row.
 *
 * Includes standard session actions (Stop when live, Archive / Unarchive,
 * Delete when archived) and — whenever this install is Local and other paired
 * devices are visible — a "Send session to" flyout submenu that transfers the
 * session and its transcript over LAN and hands it off to the selected peer.
 */
export function SessionContextMenu({
  sessionId,
  cwd,
  isLive = false,
  onStop,
  onArchive,
  onUnarchive,
  onDelete,
  children,
}: SessionContextMenuProps) {
  const activeTarget = useRemoteTarget((s) => s.activeTarget);
  const targets = useRemoteTarget((s) => s.targets);
  const [sendingTo, setSendingTo] = useState<string | null>(null);

  const canSendToRemote = activeTarget.kind === "local" && targets.length > 0;
  const hasPrimaryActions =
    (isLive && Boolean(onStop)) ||
    Boolean(onArchive) ||
    Boolean(onUnarchive) ||
    Boolean(onDelete);

  const handleOpenChange = (open: boolean) => {
    if (!open || activeTarget.kind !== "local") return;
    // Refresh visible peers lazily when opening the menu so newly-online
    // devices appear without needing to open the target picker first.
    void remoteListTargets()
      .then((res) => {
        if (useRemoteTarget.getState().activeTarget.kind === "local") {
          useRemoteTarget.getState().setTargets(res.targets);
        }
      })
      .catch(() => {
        // Non-fatal: unpaired or Lever unreachable simply keeps the cached list.
      });
  };

  const handleSendTo = (target: RemoteTargetSummary) => {
    if (sendingTo !== null) return;
    setSendingTo(target.deviceId);
    void sendSessionToRemote(sessionId, target.deviceId)
      .catch((err) => {
        const message = describeIpcError(err);
        console.error(
          `Failed to send session ${sessionId} to ${target.name}:`,
          err,
        );
        useRemoteTarget.setState({ error: message });
      })
      .finally(() => {
        setSendingTo(null);
      });
  };

  return (
    <ContextMenu onOpenChange={handleOpenChange}>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent>
        {isLive && onStop && (
          <ContextMenuItem onSelect={onStop}>
            <SquareIcon className="size-4" />
            <span>Stop</span>
          </ContextMenuItem>
        )}
        {onArchive && (
          <ContextMenuItem onSelect={onArchive}>
            <ArchiveIcon className="size-4" />
            <span>Archive</span>
          </ContextMenuItem>
        )}
        {onUnarchive && (
          <ContextMenuItem onSelect={onUnarchive}>
            <ArchiveXIcon className="size-4" />
            <span>Unarchive</span>
          </ContextMenuItem>
        )}
        {onDelete && (
          <ContextMenuItem variant="destructive" onSelect={onDelete}>
            <Trash2Icon className="size-4" />
            <span>Delete</span>
          </ContextMenuItem>
        )}
        {hasPrimaryActions && <ContextMenuSeparator />}
        {activeTarget.kind === "local" && cwd && (
          <ContextMenuItem
            onSelect={() => {
              void externalOpen(cwd).catch((err) => {
                console.error("Failed to open working directory:", err);
              });
            }}
          >
            <FolderOpenIcon className="size-4" />
            <span>Open working directory</span>
          </ContextMenuItem>
        )}
        <ContextMenuItem
          onSelect={() => {
            void navigator.clipboard?.writeText(sessionId).catch((err) => {
              console.error("Failed to copy session ID:", err);
            });
          }}
        >
          <CopyIcon className="size-4" />
          <span>Copy session ID</span>
        </ContextMenuItem>
        {canSendToRemote && (
          <>
            <ContextMenuSeparator />
            <ContextMenuSub>
              <ContextMenuSubTrigger>
                <SendIcon className="size-4" />
                <span>Send session to</span>
              </ContextMenuSubTrigger>
              <ContextMenuSubContent>
                {targets.map((target) => (
                  <ContextMenuItem
                    key={target.deviceId}
                    disabled={sendingTo !== null}
                    onSelect={() => handleSendTo(target)}
                  >
                    <MonitorIcon className="size-4 text-foreground-subtle" />
                    <span className="truncate">{target.name}</span>
                  </ContextMenuItem>
                ))}
              </ContextMenuSubContent>
            </ContextMenuSub>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}
