import { Button } from "./ui/button";
import { sessionRowIn } from "../lib/sessionLookup";
import { useSessions } from "../store/sessions";
import { useSubagents } from "../store/subagents";
import { useRemoteTarget } from "../store/remoteTarget";

export interface WorktreeSidePaneActionProps {
  /** The surrounding App view is an ordinary Spaces workspace. */
  enabled: boolean;
  onOpen: (sessionId: string) => void;
}

/** The only side-pane entry point for the local worktree flow. */
export default function WorktreeSidePaneAction({
  enabled,
  onOpen,
}: WorktreeSidePaneActionProps) {
  const activeSessionId = useSessions((s) => s.activeSessionId);
  const activeRow = useSessions((s) => {
    if (!s.activeSessionId) return undefined;
    return sessionRowIn(
      [...s.sessions, ...s.historySessions, ...s.archivedSessions],
      s.activeSessionId,
    );
  });
  const spaces = useSessions((s) => s.spaces);
  const isRemote = useRemoteTarget((s) => s.activeTarget.kind === "remote");
  const isSubagent = useSubagents((s) =>
    activeSessionId ? Boolean(s.entries[activeSessionId]) : false,
  );
  const busy = useSessions((s) => {
    const id = s.activeSessionId;
    return id ? Boolean(s.inTurn[id] || s.compacting[id]) : false;
  });
  const ordinarySpaceSession = Boolean(
    activeRow && spaces.some((space) => space.path === activeRow.cwd),
  );
  const eligible = enabled && activeSessionId && !isRemote && !isSubagent && ordinarySpaceSession;

  return eligible ? (
    <Button
      type="button"
      variant="outline"
      size="sm"
      disabled={busy}
      title={busy ? "Wait for the session to become idle" : undefined}
      onClick={() => onOpen(activeSessionId)}
    >
      Enter worktree
    </Button>
  ) : null;
}
