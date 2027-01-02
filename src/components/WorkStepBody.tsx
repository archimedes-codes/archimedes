import type { ReactNode } from "react";
import type { WorkStepMessage } from "../lib/toolGroups";
import { Reasoning, ReasoningTrigger, ReasoningContent } from "./Reasoning";
import CodemodeCard from "./CodemodeCard";
import ToolCallCard from "./ToolCallCard";

/** Shared member renderer for Working groups and compact work previews. */
export function WorkStepBody({
  message,
  isStreaming = false,
}: {
  message: WorkStepMessage;
  isStreaming?: boolean;
}): ReactNode {
  if (message.kind === "agent-thought") {
    return (
      <Reasoning
        isStreaming={isStreaming}
        autoCollapseKey={isStreaming ? null : "complete"}
      >
        <ReasoningTrigger streamingText={message.text} />
        <ReasoningContent>{message.text}</ReasoningContent>
      </Reasoning>
    );
  }

  if (message.title === "codemode") {
    return (
      <CodemodeCard
        title={message.title}
        status={message.status}
        rawInput={message.rawInput}
        rawOutput={message.rawOutput}
        isStreaming={isStreaming}
        streamingArgs={message.streamingArgs}
      />
    );
  }

  return (
    <ToolCallCard
      title={message.title}
      status={message.status}
      diff={message.diff}
      rawInput={message.rawInput}
      rawOutput={message.rawOutput}
      streamingArgs={message.streamingArgs}
    />
  );
}
