import { useEffect, useRef, type KeyboardEvent } from "react";
import { ArrowLeft, SquareIcon, X } from "lucide-react";
import { cancelSession } from "../lib/tauri";
import { cleanModelName, formatThinkingIndicator } from "../lib/toolOutput";
import { unmatchedAgentTooltip } from "../lib/subagentActivity";
import { useSubagents } from "../store/subagents";
import { useSubagentSelection } from "../store/subagentSelection";
import { useQueuedPrompts } from "../store/queuedPrompts";
import { flushSubagentQueuedPrompts } from "../store/subagentFollowUp";
import { useSessions } from "../store/sessions";
import { useInteractive } from "../store/interactive";
import { usePermissions } from "../store/permissions";
import {
  childGateKey,
  childGatesOf,
  isInlineChildGate,
} from "../hooks/useChildGates";
import { SubagentTranscript } from "./SubagentTranscript";
import { SubagentComposer } from "./SubagentComposer";
import { InlineGateRow } from "./InlineGateRow";
import { MutedCaption } from "./MutedCaption";
import { StatusIcon, STATUS_CHIP_STYLES } from "./SubagentStatusIcon";
import MessageBubble from "./MessageBubble";
import QueueRows from "./chat/QueueRows";
import { Button } from "./ui/button";
import { cn } from "./lib/utils";

/**
 * Renders any pending inline gates (`ask` / permission) owned by THIS subagent
 * session right inside its main-view transcript. Isolated into a child
 * component so gate churn in unrelated sessions never re-renders
 * `SubagentDetailHost`.
 */
function SubagentInlineGates({ sessionId }: { sessionId: string }) {
  const entry = useSubagents((s) => s.entries[sessionId]);
  const requests = useInteractive((s) => s.requests);
  const prompts = usePermissions((s) => s.prompts);
  if (!entry) return null;
  const gates = childGatesOf({ [sessionId]: entry }, requests, prompts, null).filter(
    (g) => isInlineChildGate(g) && g.childSessionId === sessionId,
  );
  if (gates.length === 0) return null;
  return (
    <div className="flex flex-col gap-3 pt-2" data-testid="subagent-inline-gates">
      {gates.map((g) => (
        <InlineGateRow key={childGateKey(g)} gate={g} />
      ))}
    </div>
  );
}

/**
 * Scrollable transcript body for the selected subagent: shows the delegated
 * task prompt bubble at the top, streams `SubagentTranscript`, and displays any
 * pending inline gates at the bottom. Auto-scrolls when pinned near the bottom.
 */
function SubagentTranscriptBody({
  sessionId,
  task,
  startedAt,
}: {
  sessionId: string;
  task: string;
  startedAt: number;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(true);
  const messageCount = useSessions((s) => s.messages[sessionId]?.length ?? 0);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || !pinnedRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [sessionId, messageCount]);

  return (
    <div
      ref={scrollRef}
      data-testid="subagent-transcript-scroll"
      onScroll={(e) => {
        const el = e.currentTarget;
        pinnedRef.current =
          el.scrollHeight - el.scrollTop - el.clientHeight < 64;
      }}
      className="flex-1 overflow-y-auto overflow-x-hidden p-4"
    >
      <div className="flex w-full min-w-0 flex-col gap-3">
        {task.trim() !== "" && (
          <MessageBubble message={{ kind: "user", text: task, at: startedAt }} />
        )}
        <SubagentTranscript sessionId={sessionId} />
        <SubagentInlineGates sessionId={sessionId} />
      </div>
    </div>
  );
}

/**
 * The main-view Subagent workspace — mounted in the center column of `App`
 * in place of `ChatStream` whenever a subagent is selected (via the sidebar's
 * nested subagent rows or a `SubagentDelegatingCard` row).
 *
 * Matches the main chat layout (`rounded-xl bg-chat` transcript island +
 * `QueueRows` + `rounded-xl bg-composer` composer island) while leaving
 * `SpacesList` on the left and `SidePane` on the right uncovered.
 *
 * Keeps the outer wrapper in the DOM with `hidden` when nothing is selected,
 * and handles `Escape` via a React `onKeyDown` that stops propagation so
 * closing the subagent view never reaches `window`.
 */
export default function SubagentDetailHost() {
  const selectedId = useSubagentSelection((s) => s.selectedSessionId);
  const selected = useSubagents((s) =>
    selectedId ? s.entries[selectedId] : undefined,
  );
  const select = useSubagentSelection((s) => s.select);

  const handleEsc = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      select(null);
    }
  };

  const modelLabel = selected?.model ? cleanModelName(selected.model) : undefined;
  const thinkingLabel = selected?.thinkingLevel
    ? (formatThinkingIndicator(selected.thinkingLevel) ?? selected.thinkingLevel)
    : undefined;

  return (
    <div
      role="dialog"
      aria-label={`${selected?.agentName ?? ""} — transcript`}
      onKeyDown={handleEsc}
      className={cn(
        "flex min-w-0 min-h-0 flex-1 flex-col",
        selected ? "" : "hidden",
      )}
    >
      {selected && (
        <>
          <main className="m-1 flex min-w-0 min-h-0 flex-1 flex-col rounded-[20px] bg-chat">
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-m3-outline-variant/60 px-4 py-2.5">
              <div className="flex min-w-0 items-center gap-2">
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  onClick={() => select(null)}
                  aria-label="Back to parent session"
                  title="Back to parent session"
                  className="shrink-0 text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
                >
                  <ArrowLeft className="size-4" />
                </Button>
                <StatusIcon status={selected.status} />
                <span className="min-w-0 truncate capitalize m3-title-small-emph text-foreground">
                  {selected.agentName}
                </span>
                <span
                  className={cn(
                    "shrink-0 text-ui-xs",
                    STATUS_CHIP_STYLES[selected.status],
                  )}
                >
                  {selected.status}
                </span>
                {selected.nameResolution === "unmatched" && (
                  <MutedCaption
                    className="shrink-0 text-warning"
                    title={unmatchedAgentTooltip(selected.agentName)}
                  >
                    no matching Agent
                  </MutedCaption>
                )}
                {modelLabel && (
                  <MutedCaption className="hidden shrink-0 font-mono sm:inline">
                    · {modelLabel}
                  </MutedCaption>
                )}
                {thinkingLabel && (
                  <span className="hidden shrink-0 font-mono text-ui-xs text-foreground-subtle sm:inline">
                    {thinkingLabel}
                  </span>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-1">
                {selected.status === "running" && (
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      void cancelSession(selected.sessionId).catch((err) => {
                        console.error("Failed to stop subagent:", err);
                      });
                    }}
                    aria-label={`Stop ${selected.agentName}`}
                    className="h-7 gap-1.5 px-2 text-ui-xs text-foreground-subtle hover:bg-surface-hover hover:text-foreground"
                  >
                    <SquareIcon className="size-3" />
                    Stop
                  </Button>
                )}
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  onClick={() => select(null)}
                  aria-label="Close subagent transcript"
                  className={cn(
                    "rounded-none border-0 transition-none hover:bg-transparent",
                    "flex size-6 shrink-0 items-center justify-center text-foreground-subtle hover:text-foreground",
                  )}
                >
                  <X className="size-4" />
                </Button>
              </div>
            </div>
            <SubagentTranscriptBody
              sessionId={selected.sessionId}
              task={selected.task}
              startedAt={selected.startedAt}
            />
          </main>
          <QueueRows
            sessionId={selected.sessionId}
            onSendNow={(promptId) => {
              const promoted = useQueuedPrompts
                .getState()
                .promoteToHead(selected.sessionId, promptId);
              if (!promoted) return;
              if (selected.status === "running") {
                void cancelSession(selected.sessionId).catch((err) => {
                  console.error("Failed to stop subagent:", err);
                });
              } else {
                void flushSubagentQueuedPrompts(
                  selected.sessionId,
                  selected.parentSessionId,
                  selected.agentName,
                );
              }
            }}
          />
          <SubagentComposer
            entry={selected}
            onBackToParent={() => select(null)}
          />
        </>
      )}
    </div>
  );
}
