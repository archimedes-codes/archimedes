import { useRef, useState, type RefObject } from "react";
import { ArrowUp, SquareIcon } from "lucide-react";
import { useAutoGrowComposer } from "../../hooks/useAutoGrowComposer";
import { useSpinQuip } from "../../hooks/useSpinQuip";
import { useSpinnerStyle } from "../../hooks/useSpinnerStyle";
import { useChat } from "../../store/chat";
import { useSessions } from "../../store/sessions";
import { useSettings } from "../../store/settings";
import { MutedCaption } from "../MutedCaption";
import { Button } from "../ui/button";
import { WorkingIndicator } from "./WorkingIndicator";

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
export interface ChatComposerProps {
  agentState?: "working" | "idle" | "blocked";
  workingOrInTurn?: boolean;
  compacting?: string;
  draft?: string;
  onDraftChange?: (value: string) => void;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  /** A rewind (Resend / Edit) is in flight for this chat. Rust removes the live
   *  worker while it restarts, so a send in this window would fail: submit is
   *  refused and the Send button is disabled (Greptile #255 P1). */
  rewinding?: boolean;
}

export default function ChatComposer({
  agentState,
  workingOrInTurn,
  compacting,
  draft: controlledDraft,
  onDraftChange,
  textareaRef: externalRef,
  rewinding = false,
}: ChatComposerProps = {}) {

  const activeSessionId = useChat((s) => s.activeSessionId);
  const sendPrompt = useChat((s) => s.sendPrompt);
  // `loading` is the store's "a `chat_start_session` / `chat_resume_session` is in
  // flight" flag, and it locks the composer for the same reason `inTurn` does: a
  // submit inside that window targets the WRONG session. A resume has not
  // switched `activeSessionId` yet, so the optimistic line and the `send_prompt`
  // land on the chat the person just walked away from; a start in flight has no
  // id at all yet, which is how one conversation used to be split across two
  // freshly minted chats. `store/chat.ts` shares one in-flight start promise to
  // make the second case harmless, but the front door is still this flag.
  const isLoading = useChat((s) => s.loading);
  // The turn lock is the session store's, keyed on the CHAT session id — the
  // ground truth for "a turn is in flight" (`beginTurn` sets it, `turnCompleted`
  // clears it). A stale `idle` from the previous turn must not unlock the send
  // (`lib/chatSessionDerivations.composerLockDerivations` states the full chain;
  // the compaction and `blocked` legs are not reachable for a Chat session, which
  // has no `/compact` command surface and no child sessions).
  const inTurn = useSessions((s) =>
    activeSessionId ? Boolean(s.inTurn[activeSessionId]) : false,
  );
  const effectiveWorkingOrInTurn = workingOrInTurn ?? inTurn;
  const configuredSpinnerStyle = useSettings(
    (s) => s.settings?.spinnerStyle ?? "random",
  );
  const quip = useSpinQuip(effectiveWorkingOrInTurn);
  const spinnerStyle = useSpinnerStyle(configuredSpinnerStyle, quip);
  const showWorkingIndicator =
    effectiveWorkingOrInTurn ||
    agentState === "blocked" ||
    Boolean(compacting);

  const [uncontrolledDraft, setUncontrolledDraft] = useState("");
  const draft = controlledDraft ?? uncontrolledDraft;
  const setDraft = onDraftChange ?? setUncontrolledDraft;
  const internalRef = useRef<HTMLTextAreaElement>(null);
  const textareaRef = externalRef ?? internalRef;
  useAutoGrowComposer(textareaRef, draft);

  // The Stop action, via the STORE rather than a direct `cancelSession` call: the
  // id it cancels is then `useChat`'s own `activeSessionId`, which is the only
  // chat id this surface is allowed to interrupt.
  const cancelTurn = useChat((s) => s.cancelTurn);

  const stop = () => {
    // Fire-and-forget like `submit`. A failed Stop is recorded in the store's
    // `error` by `cancelTurn` itself, so the button does not swallow it here.
    void cancelTurn();
  };

  const submit = () => {
    const trimmed = draft.trim();
    if (!trimmed || inTurn || isLoading || rewinding) return;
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
        placeholder="Ask anything…"
        rows={2}
        className="block max-h-32 w-full resize-none overflow-y-auto bg-transparent whitespace-pre-wrap [overflow-wrap:anywhere] text-ui-base text-foreground caret-foreground outline-none selection:bg-primary/25 placeholder:text-foreground-subtlest"
      />
      <div className="mt-1 flex flex-wrap items-center gap-2">
        {showWorkingIndicator ? (
          <WorkingIndicator
            agentState={agentState}
            workingOrInTurn={effectiveWorkingOrInTurn}
            compacting={compacting}
            spinnerStyle={spinnerStyle}
            quip={quip}
          />
        ) : (
          <MutedCaption className="min-w-0 flex-1 truncate">
            {isLoading
              ? "Opening the chat…"
              : "Enter to send · Shift+Enter for a new line"}
          </MutedCaption>
        )}
        <div className="ml-auto flex shrink-0 items-center gap-1.5">
          {inTurn ? (
            // THE STOP CONTROL, and why it exists on this surface at all. The send
            // button is disabled for the whole turn and the Escape handler that
            // interrupts a turn on the coding surface lives in `ChatStream`, which
            // Chat mode does not mount — so without this button a long answer could
            // only be interrupted by quitting the app. Rendered ONLY while a turn is
            // in flight (the same `inTurn` that locks the send), because
            // `cancel_session` against an idle session is a command at nothing and a
            // permanently visible control would be the one button here that does
            // nothing. `aria-label` is a fixed string, not a template: the test finds
            // it by name, and a screen-reader user needs the same name every time it
            // appears. The shape is `SubagentComposer`'s Stop button — ghost, icon-sm,
            // `SquareIcon` — beside the send button it replaces nothing.
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label="Stop generating"
              title="Stop generating"
              onClick={stop}
              className="text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
            >
              <SquareIcon className="size-3.5" />
            </Button>
          ) : null}
          <Button
            type="button"
            size="icon-md"
            aria-label="Send message"
            disabled={inTurn || isLoading || rewinding || draft.trim() === ""}
            onClick={submit}
            className="bg-primary text-primary-foreground"
          >
            <ArrowUp className="size-4" />
          </Button>
        </div>
      </div>
    </div>
  );
}
