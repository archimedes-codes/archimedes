import type { SessionInfo, TaskBadge } from "../../lib/tauri";
import { titleFor } from "../../lib/sessionTitle";
import { relativeTimeFor } from "../../lib/sessionTime";
import { taskBadgeOf } from "../../lib/taskNumber";
import { useSessions } from "../../store/sessions";
import { SidebarArchivedSessionRow } from "../SidebarSessionRow";
import { SessionContextMenu } from "./SessionContextMenu";
import { spaceNameFor } from "./sessionRowStyles";

/**
 * One archived Spaces session row — binds Spaces' `useSessions` store state to
 * the shared `SidebarArchivedSessionRow` component.
 */
export function ArchivedSessionRow({
  session,
  active,
  onOpen,
  onDelete,
  recencyMap,
  badgeMap,
}: {
  session: SessionInfo;
  active: boolean;
  onOpen: (sessionId: string) => void;
  onDelete: (session: SessionInfo) => void;
  recencyMap: Record<string, number>;
  badgeMap: Record<string, TaskBadge>;
}) {
  const messages = useSessions((s) => s.messages[session.sessionId]);
  const spaces = useSessions((s) => s.spaces);
  const unarchiveSession = useSessions((s) => s.unarchiveSession);
  const spaceName = spaceNameFor(session.cwd, spaces);
  const title = titleFor(messages, spaceName, session.title);
  const time = relativeTimeFor(session.sessionId, messages, recencyMap);
  const badge = taskBadgeOf(badgeMap, session.sessionId);

  const handleUnarchive = () => {
    void unarchiveSession(session.sessionId).catch((err) => {
      console.error("Failed to unarchive session:", err);
    });
  };
  const handleDelete = () => onDelete(session);

  return (
    <SessionContextMenu
      sessionId={session.sessionId}
      cwd={session.cwd}
      onUnarchive={handleUnarchive}
      onDelete={handleDelete}
    >
      <SidebarArchivedSessionRow
        title={title}
        active={active}
        time={time}
        badge={badge}
        onOpen={() => onOpen(session.sessionId)}
        onUnarchive={handleUnarchive}
        onDelete={handleDelete}
      />
    </SessionContextMenu>
  );
}
