import { MessageSquare, Plus } from "lucide-react";
import type { ChatSessionRecord } from "../../lib/tauri";
import { useChat } from "../../store/chat";
import { cn } from "../lib/utils";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";

/**
 * The Chat Mode's session rail — its OWN history list, deliberately separate from
 * the Spaces sidebar.
 *
 * WHY IT EXISTS AT ALL. Task 7's isolation puts a Chat session in none of
 * `useSessions.sessions` / `historySessions` / `archivedSessions`, which is what
 * keeps Chat rows out of the Spaces sidebar. That is a feature of the coding
 * surface and a gap on this one — a person who chatted yesterday would find
 * nothing to click today — so the Chat area carries its own list, backed by
 * `chat_list_sessions` (app-wide, no argument: a Chat session belongs to no
 * Space).
 *
 * THE ROWS ARE TITLES, NOT IDS. `ChatSessionRecord.title` is nullable because the
 * read LEFT JOINs `sessions` for it — the marker row is the durable fact and the
 * title is the decoration — so an untitled session still has to read as
 * something, and `Untitled` is what it reads as.
 */

/** The one row shape this rail renders, in both its states. */
const ROW_BASE =
  "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left text-ui-sm transition-colors";
const ROW_ACTIVE = "bg-selected font-medium text-foreground";
const ROW_IDLE =
  "text-foreground-subtle hover:bg-surface-hover hover:text-foreground";

/** The list's newest-first order. `chat_list_sessions` answers in its own order;
 *  the rail reads most-recent-first either way, so a refresh cannot reorder the
 *  rows under the cursor. */
function newestFirst(sessions: ChatSessionRecord[]): ChatSessionRecord[] {
  return sessions
    .slice()
    .sort((a, b) => b.createdAt - a.createdAt || a.sessionId.localeCompare(b.sessionId));
}

export default function ChatSidebar() {
  const activeSessionId = useChat((s) => s.activeSessionId);
  const sessions = useChat((s) => s.sessions);
  const resumeSession = useChat((s) => s.resumeSession);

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
    // `setState` rather than a store action because the Chat surface has no
    // "close the session" verb to own: the state field is one `string | null` and
    // a `clearActiveSession()` on the interface would be a one-line wrapper around
    // it. `TasksBoard.tsx:269` is the precedent for a component writing a store
    // field directly.
    useChat.setState({ activeSessionId: null });
  };

  return (
    <aside
      data-testid="chat-sidebar"
      aria-label="Chat sessions"
      style={{ width: 208 }}
      className="flex min-h-0 shrink-0 flex-col gap-2 overflow-y-auto border-r border-border px-2.5 py-2"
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
              <button
                key={sess.sessionId}
                type="button"
                aria-pressed={active}
                title={sess.sessionId}
                onClick={() => void resumeSession(sess.sessionId)}
                className={cn(ROW_BASE, active ? ROW_ACTIVE : ROW_IDLE)}
              >
                <MessageSquare className="size-3.5 shrink-0" />
                <span className="min-w-0 flex-1 truncate">
                  {sess.title ?? "Untitled"}
                </span>
              </button>
            );
          })
        )}
      </nav>
    </aside>
  );
}
