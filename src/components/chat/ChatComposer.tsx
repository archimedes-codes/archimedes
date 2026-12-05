import { useRef, useState } from "react";
import { ArrowUp } from "lucide-react";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
import { useChat } from "../../store/chat";
import { useSessions } from "../../store/sessions";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";

/**
 * The Chat Mode's composer — a plain textarea and a send button.
 *
 * WHY `ComposerRow` IS NOT REUSED. `chat/ComposerRow.tsx` is entangled with the
 * four-prefix mention picker (`$` skills / `#` MCP servers / `@` agents / `?`
 * file completion), and every one of those catalogs is fetched against a **Space
 * cwd** (`useMentionCatalogs(spacePath)`, where `spacePath` comes from
 * `useActiveSpaceCwd`). A Chat session has no Space — its cwd is the tenant's own
 * `chat-workspace/` directory and the wire carries no path at all — so reusing the
 * row would mean either a catalog fetch against a cwd the tenant does not own or a
 * picker permanently fed empty catalogs plus the keyboard handling that goes with
 * them. The `ComposerRow` props it would still need (`picker`, `filtered`,
 * `activeIndex`, `selectMention`, the five attachment handlers) are the price, and
 * none of them buys anything here. The shape copied instead is
 * `mail/MailSessionSidecar.tsx`'s composer island: the same draft cell, the same
 * `submit`, the same `Enter` / `Shift+Enter` split.
 */
export default function ChatComposer() {
  const activeSessionId = useChat((s) => s.activeSessionId);
  const sendPrompt = useChat((s) => s.sendPrompt);
  // The turn lock is the session store's, keyed on the CHAT session id — the
  // ground truth for "a turn is in flight" (`beginTurn` sets it, `turnCompleted`
  // clears it). A stale `idle` from the previous turn must not unlock the send
  // (`lib/chatSessionDerivations.composerLockDerivations` states the full chain;
  // the compaction and `blocked` legs are not reachable for a Chat session, which
  // has no `/compact` command surface and no child sessions).
  const inTurn = useSessions((s) =>
    activeSessionId ? Boolean(s.inTurn[activeSessionId]) : false,
  );

  const [draft, setDraft] = useState("");
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  useAutoGrowComposer(textareaRef, draft);

  const submit = () => {
    const trimmed = draft.trim();
    if (!trimmed || inTurn) return;
    setDraft("");
    // Fire-and-forget by contract: `sendPrompt` resolves once the optimistic
    // half has landed, and the turn itself settles on its own.
    void sendPrompt(trimmed);
  };

  return (
    <div
      data-testid="chat-composer"
      className="relative m-1 shrink-0 rounded-xl bg-composer p-3"
    >
      <textarea
        ref={textareaRef}
        aria-label="Chat message"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            submit();
          }
        }}
        placeholder="Ask the agent anything…"
        rows={2}
        className="block max-h-32 w-full resize-none overflow-y-auto bg-transparent whitespace-pre-wrap [overflow-wrap:anywhere] text-ui-base text-foreground caret-foreground outline-none selection:bg-primary/25 placeholder:text-foreground-subtlest"
      />
      <div className="mt-1 flex items-center gap-2">
        <MutedCaption className="min-w-0 flex-1 truncate">
          {inTurn ? "Working…" : "Enter to send · Shift+Enter for a new line"}
        </MutedCaption>
        <Button
          type="button"
          size="icon-md"
          aria-label="Send message"
          disabled={inTurn || draft.trim() === ""}
          onClick={submit}
          className="bg-primary text-primary-foreground"
        >
          <ArrowUp className="size-4" />
        </Button>
      </div>
    </div>
  );
}
