import type { Message } from "./sessionTypes";
import { splitMentionBlocks } from "./skills";
import { splitTaskBlock } from "./taskPrompt";

export type UserMessage = Extract<Message, { kind: "user" }>;

export function findUserMessageIndex(
  messages: Message[],
  target: UserMessage,
): number {
  const byRef = messages.indexOf(target);
  if (byRef !== -1) return byRef;
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.kind === "user" && m.at === target.at && m.text === target.text) {
      return i;
    }
  }
  return -1;
}

/**
 * Count how many trailing user messages must be dropped to rewind strictly
 * BEFORE `target` (`1` = latest user message, `2` = second-to-last, etc.).
 *
 * Counting from the END stays exact even when older history pages have not
 * been paginated into memory yet.
 */
export function trailingUserCountFor(
  messages: Message[],
  target: UserMessage,
): number | null {
  const idx = findUserMessageIndex(messages, target);
  if (idx === -1) return null;
  let count = 0;
  for (let i = idx; i < messages.length; i++) {
    if (messages[i].kind === "user") count += 1;
  }
  return count > 0 ? count : null;
}

/**
 * Return the clean user-authored text for putting back in the composer on Edit,
 * stripping any expanded `<skill>` / `<agent>` / `<mcp>` / `<task>` blocks so
 * the user edits what they actually typed (falls back to `rawText` when the
 * message carried only a `<task>` block and no extra prose).
 */
export function extractEditableUserText(rawText: string): string {
  const { text: withoutTask } = splitTaskBlock(rawText);
  const { text } = splitMentionBlocks(withoutTask);
  return text !== "" ? text : rawText;
}

/**
 * Slice `messages` to everything strictly BEFORE `target`.
 */
export function sliceMessagesBeforeUser(
  messages: Message[],
  target: UserMessage,
): Message[] {
  const idx = findUserMessageIndex(messages, target);
  return idx === -1 ? messages : messages.slice(0, idx);
}
