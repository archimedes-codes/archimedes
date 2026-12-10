import type { SessionInfo, TaskBadge } from "../../lib/tauri";
import { archivedInSpace, useSessions } from "../../store/sessions";
import { CollapsibleArchivedSection } from "../CollapsibleArchivedSection";
import { ArchivedSessionRow } from "./ArchivedSessionRow";

/**
 * The **active Space's** Archived section: the archived rows whose `cwd` is the
 * selected Space, rendered AFTER that Space's groups and scrolling with the
 * list. Delegates the collapsible shell to `CollapsibleArchivedSection`.
 */
export function ArchivedSection({
  activeSessionId,
  onOpen,
  onDelete,
  badgeMap,
}: {
  activeSessionId: string | null;
  onOpen: (sessionId: string) => void;
  onDelete: (session: SessionInfo) => void;
  badgeMap: Record<string, TaskBadge>;
}) {
  const archived = useSessions((s) => s.archivedSessions);
  const sessions = useSessions((s) => s.sessions);
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  const sessionRecency = useSessions((s) => s.sessionRecency);
  const deleteSession = useSessions((s) => s.deleteSession);
  const visible = archivedInSpace(activeSpacePath, archived, sessions, {
    recency: sessionRecency,
  });
  const holdsActiveRow = visible.some((s) => s.sessionId === activeSessionId);

  const handleDeleteAll = async () => {
    const ids = visible.map((s) => s.sessionId);
    const settled = await Promise.allSettled(
      ids.map((id) => deleteSession(id)),
    );
    for (const result of settled) {
      if (result.status === "rejected") {
        console.error("Failed to delete archived session:", result.reason);
      }
    }
  };

  return (
    <CollapsibleArchivedSection
      count={visible.length}
      holdsActiveRow={holdsActiveRow}
      onDeleteAll={handleDeleteAll}
    >
      {visible.map((session) => (
        <ArchivedSessionRow
          key={session.sessionId}
          session={session}
          active={activeSessionId === session.sessionId}
          onOpen={onOpen}
          onDelete={onDelete}
          recencyMap={sessionRecency}
          badgeMap={badgeMap}
        />
      ))}
    </CollapsibleArchivedSection>
  );
}
