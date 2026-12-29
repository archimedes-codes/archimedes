import { useEffect, useMemo, useRef } from "react";
import type { Message } from "../lib/sessionTypes";
import type { WorkStepMessage } from "../lib/toolGroups";
import { WorkStepBody } from "./WorkStepBody";

const EMPTY: Message[] = [];

/**
 * Scrollable list of a subagent's work steps (`Thought`, `Codemode`, tool calls),
 * matching `WorkingGroupCard`'s expanded step layout while capping the visible
 * height to roughly five collapsed rows (`max-h-44`) and keeping the latest
 * steps scrolled into view while pinned near the bottom.
 */
export function DelegatingRecentSteps({
  messages,
  isStreaming = false,
}: {
  messages?: Message[];
  isStreaming?: boolean;
}) {
  const workMessages = useMemo(
    () =>
      (messages ?? EMPTY).filter(
        (message): message is WorkStepMessage =>
          message.kind === "agent-thought" ||
          (message.kind === "tool-call" && message.title !== "subagent"),
      ),
    [messages],
  );

  const scrollRef = useRef<HTMLDivElement>(null);
  const pinnedRef = useRef(true);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || !pinnedRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [workMessages.length]);

  if (workMessages.length === 0) return null;

  return (
    <div
      ref={scrollRef}
      data-testid="delegating-recent-steps"
      onScroll={(e) => {
        const el = e.currentTarget;
        pinnedRef.current =
          el.scrollHeight - el.scrollTop - el.clientHeight < 32;
      }}
      className="max-h-44 overflow-y-auto pr-1"
    >
      <div className="space-y-2">
        {workMessages.map((message, index) => (
          <WorkStepBody
            key={
              message.kind === "agent-thought"
                ? `thought:${message.messageId}:${index}`
                : message.id ?? index
            }
            message={message}
            isStreaming={isStreaming && index === workMessages.length - 1}
          />
        ))}
      </div>
    </div>
  );
}
