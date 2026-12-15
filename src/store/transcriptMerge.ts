import type { Message } from "../lib/sessionTypes";
import { mergeDedupeKey } from "../lib/transcript/identity";

/**
 * THE tenant-wide transcript merge (ADR 0138) — a pure `Message[]` fold with ZERO
 * surface semantics, so every tenant gets it unchanged.
 *
 * EVERY tenant re-exports this under its own name and its COMPONENT imports the
 * alias — `chat.ts` → `mergeChatTranscript`,
 * `taskAssistant.ts` → `mergeTaskAssistantTranscript`,
 * `scratchpad.ts` → `mergeScratchpadTranscript` — and no component calls the
 * underlying spelling itself. The helper is kind-agnostic over `Message` (keyed
 * on `tool-call` by `id`, on `agent-text`/`agent-thought` by `messageId`, with a
 * dedupe-key fallback and an `at` monotonicity guard), so a resumed transcript
 * fits it regardless of which session tenant hydrated it.
 */
export function mergeTranscript(
  history: readonly Message[],
  live: readonly Message[],
): Message[] {
  if (history.length === 0) return live.slice();
  if (live.length === 0) return history.slice();

  const merged: Message[] = history.slice();
  const toolCallIndex = new Map<string, number>();
  const agentMsgIndex = new Map<string, number>();
  const maxHistoryAtByKey = new Map<string, number>();

  for (let i = 0; i < merged.length; i++) {
    const msg = merged[i]!;
    if (msg.kind === "tool-call") {
      toolCallIndex.set(msg.id, i);
    } else if (
      (msg.kind === "agent-text" || msg.kind === "agent-thought") &&
      msg.messageId !== "default"
    ) {
      agentMsgIndex.set(`${msg.kind}|${msg.messageId}`, i);
    }
    const key = mergeDedupeKey(msg);
    const prevAt = maxHistoryAtByKey.get(key);
    if (prevAt === undefined || msg.at > prevAt) {
      maxHistoryAtByKey.set(key, msg.at);
    }
  }

  for (const msg of live) {
    if (msg.kind === "tool-call") {
      const existing = toolCallIndex.get(msg.id);
      if (existing !== undefined) {
        merged[existing] = msg;
        continue;
      }
      toolCallIndex.set(msg.id, merged.length);
      merged.push(msg);
      continue;
    }

    if (
      (msg.kind === "agent-text" || msg.kind === "agent-thought") &&
      msg.messageId !== "default"
    ) {
      const idKey = `${msg.kind}|${msg.messageId}`;
      const existing = agentMsgIndex.get(idKey);
      if (existing !== undefined) {
        merged[existing] = msg;
        continue;
      }
      agentMsgIndex.set(idKey, merged.length);
      merged.push(msg);
      continue;
    }

    const key = mergeDedupeKey(msg);
    const maxAt = maxHistoryAtByKey.get(key);
    if (maxAt !== undefined && msg.at <= maxAt) {
      continue;
    }
    merged.push(msg);
  }

  return merged;
}