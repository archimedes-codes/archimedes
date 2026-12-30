import type { TaskBadge } from "../../lib/tauri";
import { hasSessionIn, sessionFieldOf } from "../../lib/sessionLookup";
import { titleFor } from "../../lib/sessionTitle";
import { relativeTimeFor } from "../../lib/sessionTime";
import { taskBadgeOf } from "../../lib/taskNumber";
import { useSessions } from "../../store/sessions";
import {
  type DragReorderHandlers,
  type DropEdge,
} from "../../hooks/useDragReorder";
import { useSessionStatus } from "../../hooks/useSessionStatus";
import { SidebarSessionRow } from "../SidebarSessionRow";
import { SessionContextMenu } from "./SessionContextMenu";

/**
 * One Spaces session row — binds Spaces' `useSessions` store state to the
 * shared `SidebarSessionRow` component.
 */
export function SessionRow({
  sessionId,
  spaceName,
  active,
  onOpen,
  drag,
  dropEdge,
  recencyMap,
  badgeMap,
}: {
  sessionId: string;
  spaceName: string;
  active: boolean;
  onOpen: (sessionId: string) => void;
  /** This row's `useDragReorder` spread, from the pane's one hook instance. */
  drag?: DragReorderHandlers;
  /** Which edge of this row to mark, or `null` when it is not the target. */
  dropEdge?: DropEdge | null;
  /** The boot recency map, passed DOWN from the pane (which already selects it
   *  for `spaceViewFor`) so this row adds NO subscription of its own. */
  recencyMap: Record<string, number>;
  /** The **Task badge** map, passed DOWN from the pane for the SAME reason as
   *  `recencyMap`. */
  badgeMap: Record<string, TaskBadge>;
}) {
  const messages = useSessions((s) => s.messages[sessionId]);
  const isLive = useSessions((s) => hasSessionIn(s.sessions, sessionId));
  const archiveSession = useSessions((s) => s.archiveSession);
  const storedTitle = useSessions(
    (s) => sessionFieldOf(s, sessionId, "title") ?? null,
  );
  const cwd = useSessions((s) => sessionFieldOf(s, sessionId, "cwd"));
  const status = useSessionStatus(sessionId);
  const inTurn = useSessions((s) => !!s.inTurn[sessionId]);
  const stopSession = useSessions((s) => s.stopSession);
  const time = relativeTimeFor(sessionId, messages, recencyMap);
  const title = titleFor(messages, spaceName, storedTitle);
  const badge = taskBadgeOf(badgeMap, sessionId);

  const handleStop = () => {
    void stopSession(sessionId).catch((err) => {
      console.error("Failed to stop session:", err);
    });
  };
  const handleArchive = () => {
    void archiveSession(sessionId).catch((err) => {
      console.error("Failed to archive session:", err);
    });
  };

  return (
    <SessionContextMenu
      sessionId={sessionId}
      cwd={cwd}
      isLive={isLive}
      onStop={handleStop}
      onArchive={handleArchive}
    >
      <SidebarSessionRow
        title={title}
        active={active}
        time={time}
        status={status}
        isLive={isLive}
        inTurn={inTurn}
        badge={badge}
        drag={drag}
        dropEdge={dropEdge}
        onOpen={() => onOpen(sessionId)}
        onStop={handleStop}
        onArchive={handleArchive}
      />
    </SessionContextMenu>
  );
}
