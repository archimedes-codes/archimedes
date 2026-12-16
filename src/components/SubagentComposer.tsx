import { useRef, useState } from "react";
import { ArrowUp, SquareIcon } from "lucide-react";
import { cancelSession } from "../lib/tauri";
import { describeIpcError } from "../lib/ipcError";
import { dispatchSubagentFollowUp } from "../store/subagentFollowUp";
import { agentLabel, type SubagentEntry } from "../store/subagents";
import { useSessions } from "../store/sessions";
import { useQueuedPrompts } from "../store/queuedPrompts";
import { useSettings } from "../store/settings";
import { useSpinQuip } from "../hooks/useSpinQuip";
import { useSpinnerStyle } from "../hooks/useSpinnerStyle";
import { useAutoGrowComposer } from "../hooks/useAutoGrowComposer";
import { WorkingIndicator } from "./chat/WorkingIndicator";
import { IpcErrorLine } from "./IpcErrorLine";
import { MutedCaption } from "./MutedCaption";
import { Button } from "./ui/button";

/**
 * Main-view composer island for a Subagent session, matching `ComposerRow`'s
 * visual grammar (`rounded-xl bg-composer p-3 m-1 shrink-0`).
 *
 * - While the subagent is `running`, submitting enqueues into `useQueuedPrompts`
 *   under `entry.sessionId` (displayed & editable in `QueueRows` directly above
 *   this composer) and forwards automatically when the subagent completes.
 * - Once the subagent has finished, submitting routes a `@<agentName>` follow-up
 *   to the parent session (sending immediately if idle, or queuing if busy).
 */
export function SubagentComposer({
  entry,
  onBackToParent,
}: {
  entry: SubagentEntry;
  onBackToParent: () => void;
}) {
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const isRunning = entry.status === "running";
  const configuredSpinnerStyle = useSettings(
    (s) => s.settings?.spinnerStyle ?? null,
  );
  const quip = useSpinQuip(isRunning);
  const spinnerStyle = useSpinnerStyle(configuredSpinnerStyle, quip);
  useAutoGrowComposer(textareaRef, draft);

  const submit = async () => {
    const trimmed = draft.trim();
    if (!trimmed || sending) return;
    setError(null);

    if (isRunning) {
      useQueuedPrompts.getState().enqueue(entry.sessionId, {
        id: crypto.randomUUID(),
        text: trimmed,
        attachments: [],
        state: "queued",
      });
      setDraft("");
      return;
    }

    setSending(true);
    setDraft("");
    let switched = false;
    try {
      await dispatchSubagentFollowUp(
        entry.parentSessionId,
        entry.agentName,
        trimmed,
        {
          onStarted: () => {
            switched = true;
            const sessions = useSessions.getState();
            if (sessions.activeSessionId !== entry.parentSessionId) {
              sessions.openSession(entry.parentSessionId);
            }
            onBackToParent();
          },
        },
      );
    } catch (err) {
      if (!switched) {
        setDraft(trimmed);
        setError(describeIpcError(err));
      }
    } finally {
      if (!switched) setSending(false);
    }
  };

  const handleStop = () => {
    setError(null);
    void cancelSession(entry.sessionId).catch((err) => {
      setError(describeIpcError(err));
    });
  };

  return (
    <div
      data-testid="subagent-composer-island"
      className="relative m-1 shrink-0 rounded-[20px] bg-composer px-4 py-3"
    >
      {error && <IpcErrorLine error={error} className="mb-2" />}
      <textarea
        ref={textareaRef}
        value={draft}
        onChange={(e) => {
          setDraft(e.target.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            void submit();
          }
        }}
        placeholder={
          isRunning
            ? `Queue a follow-up for ${agentLabel(entry.agentName)}…`
            : `Ask ${agentLabel(entry.agentName)} for follow-up changes…`
        }
        rows={2}
        className="block max-h-32 w-full resize-none overflow-y-auto bg-transparent whitespace-pre-wrap [overflow-wrap:anywhere] text-ui-base text-foreground caret-foreground outline-none selection:bg-primary/25 placeholder:text-foreground-subtlest"
      />
      <div className="mt-1 flex flex-wrap items-center gap-2">
        {isRunning ? (
          <WorkingIndicator
            agentState="working"
            workingOrInTurn={true}
            compacting={undefined}
            spinnerStyle={spinnerStyle}
            quip={quip}
          />
        ) : (
          <MutedCaption className="min-w-0 flex-1 truncate">
            Follow-ups route through the parent session
          </MutedCaption>
        )}
        <div className="ml-auto flex shrink-0 items-center gap-1.5">
          {isRunning && (
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              aria-label="Stop subagent"
              title={`Stop ${entry.agentName}`}
              onClick={handleStop}
              className="text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
            >
              <SquareIcon className="size-3.5" />
            </Button>
          )}
          <Button
            type="button"
            size="icon-md"
            aria-label={isRunning ? "Queue message" : "Send follow-up"}
            title={
              isRunning
                ? "Queue follow-up (delivers when subagent finishes)"
                : "Send follow-up via parent session"
            }
            disabled={sending || draft.trim() === ""}
            onClick={() => void submit()}
            className="bg-primary text-primary-foreground shadow-xs"
          >
            <ArrowUp className="size-4" />
          </Button>
        </div>
      </div>
    </div>
  );
}
