import type { ReactNode } from "react";
import {
  CopyIcon,
  FolderOpenIcon,
  PlusIcon,
  ShieldCheckIcon,
  ShieldOffIcon,
  XIcon,
} from "lucide-react";
import { externalOpen, type SpaceRow } from "../../lib/tauri";
import { useRemoteTarget } from "../../store/remoteTarget";
import { useSessions } from "../../store/sessions";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "../ui/context-menu";

export interface SpaceTabContextMenuProps {
  space: SpaceRow;
  onCloseSpace: () => void;
  children: ReactNode;
}

/**
 * Right-click context menu for a Space tab in the top tab strip.
 */
export function SpaceTabContextMenu({
  space,
  onCloseSpace,
  children,
}: SpaceTabContextMenuProps) {
  const isLocal = useRemoteTarget((s) => s.activeTarget.kind === "local");
  const selectSpace = useSessions((s) => s.selectSpace);
  const startSessionInActiveSpace = useSessions(
    (s) => s.startSessionInActiveSpace,
  );
  const setSpaceTrusted = useSessions((s) => s.setSpaceTrusted);

  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>{children}</ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem
          onSelect={() => {
            selectSpace(space.path);
            void startSessionInActiveSpace().catch((err) => {
              console.error("Failed to start new session:", err);
            });
          }}
        >
          <PlusIcon className="size-4" />
          <span>New session</span>
        </ContextMenuItem>
        {isLocal && (
          <ContextMenuItem
            onSelect={() => {
              void externalOpen(space.path).catch((err) => {
                console.error("Failed to open Space folder:", err);
              });
            }}
          >
            <FolderOpenIcon className="size-4" />
            <span>Open folder</span>
          </ContextMenuItem>
        )}
        <ContextMenuItem
          onSelect={() => {
            void navigator.clipboard?.writeText(space.path).catch((err) => {
              console.error("Failed to copy Space path:", err);
            });
          }}
        >
          <CopyIcon className="size-4" />
          <span>Copy path</span>
        </ContextMenuItem>
        {isLocal && (
          <ContextMenuItem
            onSelect={() => {
              setSpaceTrusted(space.path, !space.trusted);
            }}
          >
            {space.trusted ? (
              <>
                <ShieldOffIcon className="size-4" />
                <span>Untrust Space</span>
              </>
            ) : (
              <>
                <ShieldCheckIcon className="size-4" />
                <span>Trust Space</span>
              </>
            )}
          </ContextMenuItem>
        )}
        <ContextMenuSeparator />
        <ContextMenuItem onSelect={onCloseSpace}>
          <XIcon className="size-4" />
          <span>Close Space</span>
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}
