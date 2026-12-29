import type { Message } from "./sessionTypes";
import {
  attachRawFileBlocks,
  extractTrailingAttachedFilesBlock,
  splitAttachedFiles,
} from "./fileAttachments";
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
  const { text: withoutFiles, files } = splitAttachedFiles(withoutTask);
  const { text } = splitMentionBlocks(withoutFiles);
  if (text !== "") return text;
  return files.length > 0 ? "" : rawText;
}

/**
 * The trailing `<task …>…</task>` launch block, VERBATIM, or `null` when the
 * message carries none. Verbatim matters: Resend re-sends this exact text, so
 * the task ID, title, body and artifact keys reach the model unchanged.
 *
 * `splitTaskBlock` owns the recognition rule (one opening tag, nothing after the
 * closer, no-loss on anything else). The block is then the raw suffix that
 * `splitTaskBlock` strips off, which is exact because it removes only the
 * whitespace that sits between the prose and the block.
 */
export function extractTrailingTaskBlock(rawText: string): string | null {
  const { text: prose, task } = splitTaskBlock(rawText);
  if (task === null) return null;
  return rawText.slice(prose.length).trimStart();
}

/**
 * The text Resend hands back to `sendText`: the message with ONLY its expanded
 * mention blocks removed from the prose, and its `<task>` block preserved
 * verbatim as the suffix.
 *
 * Mentions are stripped (not left in) because `sendText` expands them again on
 * the way out, so leaving the expanded `<skill>` text in place would send the
 * skill body twice. The `<task>` block is NOT re-expanded: `sendText` splits it
 * off before expansion (a Task title is free text, and `expandMentions` would
 * otherwise expand a `$token` inside it). The block is re-attached afterwards.
 */
export function buildResendText(rawText: string): string {
  const taskBlockRaw = extractTrailingTaskBlock(rawText);
  const { text: withoutTask } = splitTaskBlock(rawText);
  const filesBlockRaw = extractTrailingAttachedFilesBlock(withoutTask);
  const { text: withoutFiles } = splitAttachedFiles(withoutTask);
  const { text: prose } = splitMentionBlocks(withoutFiles);
  const editable =
    prose === "" && taskBlockRaw === null && filesBlockRaw === null
      ? rawText
      : prose;
  return attachTaskBlock(
    attachRawFileBlocks(editable, filesBlockRaw),
    taskBlockRaw,
  );
}

/**
 * Join non-empty prose and a verbatim `<task>` block with a blank line, or return
 * whichever of the two is non-empty. Whitespace-only prose counts as empty so a
 * stray space never leaves a leading blank line in front of the block.
 */
export function attachTaskBlock(prose: string, taskBlockRaw: string | null): string {
  if (taskBlockRaw === null || taskBlockRaw === "") return prose;
  if (prose.trim() === "") return taskBlockRaw;
  return `${prose}\n\n${taskBlockRaw}`;
}
