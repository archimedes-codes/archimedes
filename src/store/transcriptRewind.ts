import type { Message } from "../lib/sessionTypes";
import { rewindSession } from "../lib/tauri";
import {
  extractEditableUserText,
  findUserMessageIndex,
  trailingUserCountFor,
  type UserMessage,
} from "../lib/transcriptRewind";
import { useSessions } from "./sessions";
import { useChat } from "./chat";
import { useMailAi } from "./mailAi";
import { useTaskAssistant } from "./taskAssistant";

export interface RewindResult {
  rawText: string;
  editableText: string;
  images: UserMessage["images"];
}

/**
 * Rewind a session on the Rust backend (SQLite `messages` + `native_messages`
 * + seamless live Worker restart) AND update local frontend stores so the UI
 * reflects the rewound transcript immediately.
 */
export async function rewindTranscriptToUserMessage(
  sessionId: string,
  messages: Message[],
  target: UserMessage,
): Promise<RewindResult | null> {
  const trailingUserCount = trailingUserCountFor(messages, target);
  if (trailingUserCount === null) return null;

  await rewindSession(sessionId, trailingUserCount);

  // Trim any resumed-history cache for narrowed tenants (Chat / Mail / Task Assistant)
  // first, recording whether the target lived inside that resumed slice.
  let targetWasInResumedHistory = false;

  const trimResumedMap = (
    map: Record<string, Message[]>,
  ): Record<string, Message[]> | null => {
    const existing = map[sessionId];
    if (!existing) return null;
    const idx = findUserMessageIndex(existing, target);
    if (idx === -1) return null;
    targetWasInResumedHistory = true;
    return { ...map, [sessionId]: existing.slice(0, idx) };
  };

  const nextChatResumed = trimResumedMap(useChat.getState().resumedHistory);
  if (nextChatResumed) {
    useChat.setState({ resumedHistory: nextChatResumed });
  }
  const nextMailResumed = trimResumedMap(useMailAi.getState().resumedHistory);
  if (nextMailResumed) {
    useMailAi.setState({ resumedHistory: nextMailResumed });
  }
  const nextTaskResumed = trimResumedMap(useTaskAssistant.getState().resumedHistory);
  if (nextTaskResumed) {
    useTaskAssistant.setState({ resumedHistory: nextTaskResumed });
  }

  useSessions.setState((s) => {
    const existing = s.messages[sessionId];
    let nextLive = existing;
    if (existing) {
      const idx = findUserMessageIndex(existing, target);
      if (idx !== -1) {
        nextLive = existing.slice(0, idx);
      } else if (targetWasInResumedHistory) {
        nextLive = [];
      }
    }
    const nextStopReasons = { ...s.stopReasons };
    delete nextStopReasons[sessionId];
    return {
      messages: nextLive !== undefined ? { ...s.messages, [sessionId]: nextLive } : s.messages,
      stopReasons: nextStopReasons,
    };
  });

  return {
    rawText: target.text,
    editableText: extractEditableUserText(target.text),
    images: target.images,
  };
}
