import { useState } from "react";
import { NotebookPenIcon, PlusIcon } from "lucide-react";
import type { ChatSessionRecord } from "../../lib/tauri";
import { relativeTimeFor } from "../../lib/sessionTime";
import { useChildGates } from "../../hooks/useChildGates";
import { sessionStatusOf } from "../../hooks/useSessionStatus";
import { useChat } from "../../store/chat";
import {
  useInteractive,
  type InteractiveRequestData,
} from "../../store/interactive";
import {
  usePermissions,
  type PermissionPromptData,
} from "../../store/permissions";
import { useSessions } from "../../store/sessions";
import { cn } from "../lib/utils";
import { CollapsibleArchivedSection } from "../CollapsibleArchivedSection";
import DeleteSessionDialog from "../DeleteSessionDialog";
import { MutedCaption } from "../MutedCaption";
import {
  SidebarArchivedSessionRow,
  SidebarSessionRow,
} from "../SidebarSessionRow";
import {
  PANE_COMMAND_ACTIVE,
  PANE_COMMAND_INACTIVE,
  PANE_COMMAND_ROW,
  SIDEBAR_COMMAND_BUTTON,
} from "../spaces/sessionRowStyles";
import { Button } from "../ui/button";

const EMPTY_PROMPTS: PermissionPromptData[] = [];
const EMPTY_REQUESTS: InteractiveRequestData[] = [];

/**
 * The Chat Mode's session rail — mounted inside `LeftSidebarShell` under the
 * `ModeSwitcher` (matching `SpacesList`), deliberately
 * separate from the Spaces session list while reusing the exact same
 * `SidebarSessionRow`, `SidebarArchivedSessionRow`, `CollapsibleArchivedSection`,
 * and `DeleteSessionDialog` components.
 */
function ChatSessionRow({
  sess,
  active,
  onSelect,
}: {
  sess: ChatSessionRecord;
  active: boolean;
  onSelect: () => void;
}) {
  const isAttached = useChat((s) =>
    s.attachedSessionIds.includes(sess.sessionId),
  );
  const stopSession = useChat((s) => s.stopSession);
  const archiveSession = useChat((s) => s.archiveSession);
  const messages = useSessions((s) => s.messages[sess.sessionId]);
  const isStalled = useSessions(
    (s) => s.stalled[sess.sessionId] !== undefined,
  );
  const inTurn = useSessions((s) => Boolean(s.inTurn[sess.sessionId]));
  const prompts =
    usePermissions((s) => s.prompts[sess.sessionId]) ?? EMPTY_PROMPTS;
  const requests =
    useInteractive((s) => s.requests[sess.sessionId]) ?? EMPTY_REQUESTS;
  const childGateCount = useChildGates(sess.sessionId).length;
  // A Chat session is intentionally absent from `useSessions.sessions` (ADR 0135),
  // so its liveness comes from `useChat.attachedSessionIds` (minus stalled) or an
  // active turn — feeding the exact same `sessionStatusOf` rule Spaces rows use.
  const isLive = (isAttached && !isStalled) || inTurn;
  const status = sessionStatusOf({
    isLive,
    inTurn,
    prompts,
    requests,
    childGateCount,
  });
  const title = sess.title ?? "Untitled";
  const time = relativeTimeFor(sess.sessionId, messages, {
    [sess.sessionId]: sess.createdAt,
  });

  return (
    <SidebarSessionRow
      title={title}
      active={active}
      time={time}
      status={status}
      isLive={isLive}
      inTurn={inTurn}
      onOpen={onSelect}
      onStop={() => {
        void stopSession(sess.sessionId).catch((err) => {
          console.error("Failed to stop chat session:", err);
        });
      }}
      onArchive={() => {
        void archiveSession(sess.sessionId).catch((err) => {
          console.error("Failed to archive chat session:", err);
        });
      }}
    />
  );
}

function ChatArchivedRow({
  sess,
  active,
  onSelect,
  onDelete,
}: {
  sess: ChatSessionRecord;
  active: boolean;
  onSelect: () => void;
  onDelete: (sess: ChatSessionRecord) => void;
}) {
  const unarchiveSession = useChat((s) => s.unarchiveSession);
  const messages = useSessions((s) => s.messages[sess.sessionId]);
  const title = sess.title ?? "Untitled";
  const time = relativeTimeFor(sess.sessionId, messages, {
    [sess.sessionId]: sess.createdAt,
  });

  return (
    <SidebarArchivedSessionRow
      title={title}
      active={active}
      time={time}
      onOpen={onSelect}
      onUnarchive={() => {
        void unarchiveSession(sess.sessionId).catch((err) => {
          console.error("Failed to unarchive chat session:", err);
        });
      }}
      onDelete={() => onDelete(sess)}
    />
  );
}

/** The list's newest-first order. `chat_list_sessions` answers in its own order;
 *  the rail reads most-recent-first either way, so a refresh cannot reorder the
 *  rows under the cursor. */
function newestFirst(sessions: ChatSessionRecord[]): ChatSessionRecord[] {
  return sessions
    .slice()
    .sort((a, b) => b.createdAt - a.createdAt || a.sessionId.localeCompare(b.sessionId));
}

export interface ChatSidebarProps {
  /** Called when "New chat" or a session row is clicked, so `App` can dismiss
   *  the Settings overlay and reveal `ChatWorkspace` (matching `SpacesList`). */
  onReturnToWorkspace?: () => void;
}

export default function ChatSidebar({
  onReturnToWorkspace,
}: ChatSidebarProps = {}) {
  const activeSessionId = useChat((s) => s.activeSessionId);
  const scratchpadOpen = useChat((s) => s.scratchpadOpen);
  const setScratchpadOpen = useChat((s) => s.setScratchpadOpen);
  const sessions = useChat((s) => s.sessions);
  const resumeSession = useChat((s) => s.resumeSession);
  const clearActiveSession = useChat((s) => s.clearActiveSession);
  const deleteSession = useChat((s) => s.deleteSession);
  const [pendingDelete, setPendingDelete] = useState<ChatSessionRecord | null>(
    null,
  );

  const activeRows = newestFirst(sessions.filter((s) => !s.archived));
  const archivedRows = newestFirst(sessions.filter((s) => s.archived));
  const archivedHoldsActive =
    !scratchpadOpen &&
    archivedRows.some((s) => s.sessionId === activeSessionId);

  const newChat = () => {
    clearActiveSession();
    onReturnToWorkspace?.();
  };

  const openChat = (sessionId: string) => {
    void resumeSession(sessionId);
    onReturnToWorkspace?.();
  };

  const toggleScratchpad = () => {
    setScratchpadOpen(!scratchpadOpen);
    onReturnToWorkspace?.();
  };

  return (
    <div
      data-testid="chat-sidebar"
      className="flex min-h-0 flex-1 flex-col"
    >
      <div className="flex flex-col gap-1 px-3 pt-2 pb-1">
        <Button
          type="button"
          variant="ghost"
          size="default"
          aria-pressed={scratchpadOpen}
          onClick={toggleScratchpad}
          className={cn(
            SIDEBAR_COMMAND_BUTTON,
            PANE_COMMAND_ROW,
            scratchpadOpen ? PANE_COMMAND_ACTIVE : PANE_COMMAND_INACTIVE,
          )}
        >
          <NotebookPenIcon className="size-4" />
          <span className="flex-1 text-left">Scratchpad</span>
        </Button>
      </div>

      <div className="flex items-center justify-between px-3 py-1.5">
        <span className="pl-3 text-ui-sm font-medium text-foreground-subtlest">
          Chats
        </span>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label="New chat"
          title="New chat"
          onClick={newChat}
          className="text-foreground-subtle hover:bg-m3-secondary-container/70 hover:text-m3-on-secondary-container"
        >
          <PlusIcon className="size-4" />
        </Button>
      </div>

      <nav
        aria-label="Chat history"
        className="flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-3 pb-2"
      >
        {activeRows.length === 0 ? (
          <MutedCaption as="p" className="px-2 py-1">
            No chats yet — your first prompt starts one.
          </MutedCaption>
        ) : (
          activeRows.map((sess) => (
            <ChatSessionRow
              key={sess.sessionId}
              sess={sess}
              active={!scratchpadOpen && activeSessionId === sess.sessionId}
              onSelect={() => openChat(sess.sessionId)}
            />
          ))
        )}

        {archivedRows.length > 0 && (
          <CollapsibleArchivedSection
            count={archivedRows.length}
            holdsActiveRow={archivedHoldsActive}
            emptyText="No archived chats."
            noun="chat"
            onDeleteAll={async () => {
              const ids = archivedRows.map((s) => s.sessionId);
              const settled = await Promise.allSettled(
                ids.map((id) => deleteSession(id)),
              );
              for (const result of settled) {
                if (result.status === "rejected") {
                  console.error(
                    "Failed to delete archived chat session:",
                    result.reason,
                  );
                }
              }
            }}
          >
            {archivedRows.map((sess) => (
              <ChatArchivedRow
                key={sess.sessionId}
                sess={sess}
                active={!scratchpadOpen && activeSessionId === sess.sessionId}
                onSelect={() => openChat(sess.sessionId)}
                onDelete={setPendingDelete}
              />
            ))}
          </CollapsibleArchivedSection>
        )}
      </nav>

      {pendingDelete && (
        <DeleteSessionDialog
          title={pendingDelete.title ?? "Untitled"}
          onClose={() => setPendingDelete(null)}
          onConfirm={() => {
            const target = pendingDelete.sessionId;
            setPendingDelete(null);
            void deleteSession(target).catch((err) => {
              console.error("Failed to delete chat session:", err);
            });
          }}
        />
      )}
    </div>
  );
}
