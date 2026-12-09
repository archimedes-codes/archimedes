import { Plus } from "lucide-react";
import type { ChatSessionRecord } from "../../lib/tauri";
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
import { MutedCaption } from "../MutedCaption";
import { SessionStatusMark } from "../SessionStatusMark";
import { Button } from "../ui/button";

const EMPTY_PROMPTS: PermissionPromptData[] = [];
const EMPTY_REQUESTS: InteractiveRequestData[] = [];

/**
 * The Chat Mode's session rail — mounted inside `LeftSidebarShell` under the
 * `ModeSwitcher` (matching `MailSidebar` and `SpacesList`), deliberately
 * separate from the Spaces session list.
 *
 * WHY IT EXISTS AT ALL. Task 7's isolation puts a Chat session in none of
 * `useSessions.sessions` / `historySessions` / `archivedSessions`, which is what
 * keeps Chat rows out of the Spaces sidebar. That is a feature of the coding
 * surface and a gap on this one — a person who chatted yesterday would find
 * nothing to click today — so Chat mounts its own list in the left pane, backed
 * by `chat_list_sessions` (app-wide, no argument: a Chat session belongs to no
 * Space).
 *
 * THE ROWS ARE TITLES, NOT IDS. `ChatSessionRecord.title` is nullable because the
 * read LEFT JOINs `sessions` for it — the marker row is the durable fact and the
 * title is the decoration — so an untitled session still has to read as
 * something, and `Untitled` is what it reads as.
 */

/** The one row shape this rail renders, matching `SessionListRow` in Spaces. */
const ROW_BASE =
  "flex w-full items-center gap-2 rounded-lg px-2 py-1.5 text-left text-ui-base text-foreground transition-colors";
const ROW_ACTIVE = "bg-selected";
const ROW_IDLE = "hover:bg-surface-hover";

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

  return (
    <button
      type="button"
      aria-pressed={active}
      title={sess.title ?? "Untitled"}
      onClick={onSelect}
      className={cn(ROW_BASE, active ? ROW_ACTIVE : ROW_IDLE)}
    >
      <SessionStatusMark status={status} active={active} size={16} dotSize={8} />
      <span
        className="min-w-0 flex-1 overflow-hidden whitespace-nowrap"
        style={{
          maskImage:
            "linear-gradient(to right, black calc(100% - 1.5rem), transparent)",
          WebkitMaskImage:
            "linear-gradient(to right, black calc(100% - 1.5rem), transparent)",
        }}
      >
        {sess.title ?? "Untitled"}
      </span>
    </button>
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
  const sessions = useChat((s) => s.sessions);
  const resumeSession = useChat((s) => s.resumeSession);
  const clearActiveSession = useChat((s) => s.clearActiveSession);

  const rows = newestFirst(sessions);

  const newChat = () => {
    // Clears the active id and returns the surface to its no-session state, and
    // deliberately does NOT call `useChat.startSession`. Starting on click would
    // write an empty `chat_sessions` row for every mis-click, and the first
    // prompt mints the session by itself (`sendPrompt` starts one when there is
    // none) — so the enabled composer IS the "new chat" action and this button
    // only steps back to it. `ChatSidebar.test.tsx` pins that no session is
    // started here by replacing the store action with a spy.
    //
    // THE STORE VERB IS LOAD-BEARING, not a tidy wrapper. A chat clicked a moment
    // ago may still be opening, and a resume that FAILS restores the chat that was
    // selected before it — for as long as it still owns the newest `resumeToken`.
    // A bare `useChat.setState({ activeSessionId: null })` cleared the field but
    // left that ownership intact, so a resume failing after this click wrote the
    // dismissed chat straight back and the next message went to the old
    // conversation. `clearActiveSession` takes the newer token, which is what
    // invalidates those in-flight rollbacks; the earlier "a store action would just
    // be a one-line wrapper around a `string | null`" reasoning was simply wrong,
    // because the wrapper owns closure state this component cannot reach.
    clearActiveSession();
    onReturnToWorkspace?.();
  };

  return (
    <div
      data-testid="chat-sidebar"
      className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-2.5 py-2"
    >
      <Button
        type="button"
        variant="default"
        size="lg"
        className="w-full justify-center bg-primary text-primary-foreground"
        onClick={newChat}
      >
        <Plus className="size-3.5" />
        New chat
      </Button>

      <nav aria-label="Chat history" className="flex flex-col gap-0.5">
        <MutedCaption className="px-2 pb-1 uppercase tracking-wide">
          Chats
        </MutedCaption>
        {rows.length === 0 ? (
          <MutedCaption as="p" className="px-2 py-1">
            No chats yet — your first prompt starts one.
          </MutedCaption>
        ) : (
          rows.map((sess) => {
            const active = activeSessionId === sess.sessionId;
            return (
              <ChatSessionRow
                key={sess.sessionId}
                sess={sess}
                active={active}
                onSelect={() => {
                  void resumeSession(sess.sessionId);
                  onReturnToWorkspace?.();
                }}
              />
            );
          })
        )}
      </nav>
    </div>
  );
}
