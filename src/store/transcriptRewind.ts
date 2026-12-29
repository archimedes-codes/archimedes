import type { Message } from "../lib/sessionTypes";
import { splitAttachedFiles, type ParsedAttachedFile } from "../lib/fileAttachments";
import { splitTaskBlock } from "../lib/taskPrompt";
import { rewindSession } from "../lib/tauri";
import {
  buildResendText,
  extractEditableUserText,
  extractTrailingTaskBlock,
  findUserMessageIndex,
  trailingUserCountFor,
  type UserMessage,
} from "../lib/transcriptRewind";
import { useSessions } from "./sessions";
import { useChat } from "./chat";
import { useTaskAssistant } from "./taskAssistant";

export interface RewindResult {
  rawText: string;
  /** What the composer gets on Edit: the user's prose, without the expanded
   *  mention blocks and without the `<task>` block (that is re-attached on send). */
  editableText: string;
  /** What Resend sends: the prose with its mention blocks stripped (re-expanded by
   *  `sendText`) plus the `<task>` block verbatim. */
  resendText: string;
  /** The verbatim `<task>` block, or `null` when the message carried none. */
  taskBlockRaw: string | null;
  images: UserMessage["images"];
  /** Attached non-image files parsed from `<attached_file>` blocks (for Edit restore). */
  attachedFiles?: ParsedAttachedFile[];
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

  // Trim any resumed-history cache for narrowed tenants (Chat / Task Assistant)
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

  const { text: withoutTask } = splitTaskBlock(target.text);
  const { files: parsedFiles } = splitAttachedFiles(withoutTask);
  return {
    rawText: target.text,
    editableText: extractEditableUserText(target.text),
    resendText: buildResendText(target.text),
    taskBlockRaw: extractTrailingTaskBlock(target.text),
    images: target.images,
    ...(parsedFiles.length > 0 ? { attachedFiles: parsedFiles } : {}),
  };
}
