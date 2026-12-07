import type { Message } from "../sessionTypes";
import type { RenderUnit } from "../toolGroups";

/**
 * Non-enumerable SQLite row identity attached by `rowToMessages` so every
 * DB-hydrated message has a globally unique, prepend-invariant React key —
 * even when `row.messageKey` is null (which hydrates as `messageId: "default"`).
 * Stored in a WeakMap so `Message` object shapes stay byte-identical.
 */
const messageRowTags = new WeakMap<Message, string>();

export function tagMessageRowId(msg: Message, rowId: number, subIndex = 0): Message {
  messageRowTags.set(msg, subIndex === 0 ? `${rowId}` : `${rowId}.${subIndex}`);
  return msg;
}

/**
 * Stable identity key for a single message.
 */
export function messageKey(m: Message): string {
  let base: string;
  switch (m.kind) {
    case "tool-call":
      base = `tool:${m.id}`;
      break;
    case "agent-text":
      base = `text:${m.messageId}`;
      break;
    case "agent-thought":
      base = `thought:${m.messageId}`;
      break;
    case "diff":
      base = `diff:${m.path}:${m.at}`;
      break;
    case "user":
      base = `user:${m.at}`;
      break;
  }
  const rowTag = messageRowTags.get(m);
  return rowTag !== undefined ? `${base}@r${rowTag}` : base;
}

/**
 * Checks whether a RenderUnit contains the exact Message object reference.
 *
 * The group members are widened to `Message[]` before searching: a `RenderUnit`
 * group holds a union of element types (`ToolCallMessage` for `changes-group`,
 * `WorkStepMessage` for `tool-group`), and `Array<T>.includes` on such a union
 * resolves its parameter to the narrowest member — which then rejects the other
 * one's elements. Widening keeps this correct for any future group member.
 */
export function unitContainsMessage(unit: RenderUnit, target: Message): boolean {
  if (unit.kind === "single") {
    return unit.message === target;
  }
  const messages: Message[] = unit.messages;
  return messages.includes(target);
}

/**
 * Derive array of unique keys for each RenderUnit.
 * Disambiguates duplicate base keys by suffixing `#1`, `#2`, etc.
 */
export function unitKeys(units: RenderUnit[]): string[] {
  const seenCount = new Map<string, number>();
  return units.map((unit) => {
    const firstMsg =
      unit.kind === "single" ? unit.message : unit.messages[0];
    const baseKey = firstMsg ? messageKey(firstMsg) : "";
    const count = seenCount.get(baseKey) ?? 0;
    seenCount.set(baseKey, count + 1);
    return count === 0 ? baseKey : `${baseKey}#${count}`;
  });
}

/**
 * Checks whether a RenderUnit contains a message matching the specified message key.
 */
export function unitContainsKey(unit: RenderUnit, key: string): boolean {
  if (unit.kind === "single") {
    return messageKey(unit.message) === key;
  }
  return unit.messages.some((m) => messageKey(m) === key);
}

/**
 * Calculates how many RenderUnits have been prepended above the previously first message.
 */
export function prependedUnitCount(
  prevFirstMessageKey: string | undefined,
  units: RenderUnit[],
): number {
  if (!prevFirstMessageKey || units.length === 0) return 0;
  const idx = units.findIndex((unit) => unitContainsKey(unit, prevFirstMessageKey));
  return idx >= 0 ? idx : 0;
}
