import { describe, expect, it } from "vitest";
import type { Message } from "../lib/sessionTypes";
import { mergeTranscript } from "./transcriptMerge";

/**
 * THE tenant-wide transcript merge's own tests (ADR 0138).
 *
 * Moved here verbatim from `store/mailAi.test.ts` when the email surface was
 * stripped: the helper is a pure `Message[]` fold with ZERO surface semantics, so
 * its cases travel with it. The three surviving tenants (`chat.ts`,
 * `scratchpad.ts`, `taskAssistant.ts`) re-export it under their own names and
 * their components import the alias — those aliases are one-line assignments and
 * are covered by each tenant's own tests, so the BEHAVIOUR is pinned here once.
 */
describe("mergeTranscript", () => {
  it("deduplicates replayed history rows while preserving new live turns", () => {
    const merged = mergeTranscript(
      [
        { kind: "user", text: "Hi", at: 100 },
        { kind: "agent-text", messageId: "a1", text: "Hello!", at: 101 },
        {
          kind: "tool-call",
          id: "tc1",
          title: "search",
          status: "completed",
          at: 102,
        },
      ],
      [
        { kind: "user", text: "Hi", at: 100 },
        { kind: "agent-text", messageId: "a1", text: "Hello!", at: 101 },
        {
          kind: "tool-call",
          id: "tc1",
          title: "search",
          status: "completed",
          at: 102,
        },
        { kind: "user", text: "Hi", at: 500 },
        { kind: "agent-text", messageId: "a2", text: "Second reply", at: 501 },
      ],
    );

    expect(merged).toHaveLength(5);
    expect(merged[0]).toMatchObject({ kind: "user", text: "Hi", at: 100 });
    expect(merged[3]).toMatchObject({ kind: "user", text: "Hi", at: 500 });
    expect(merged[4]).toMatchObject({
      kind: "agent-text",
      messageId: "a2",
      text: "Second reply",
    });
  });

  it("returns a COPY of the populated side when the other is empty", () => {
    const history: Message[] = [
      { kind: "agent-text", messageId: "a1", text: "Hello!", at: 101 },
    ];
    const live: Message[] = [
      { kind: "agent-text", messageId: "a2", text: "New", at: 500 },
    ];

    const fromHistory = mergeTranscript(history, []);
    expect(fromHistory).toEqual(history);
    // A slice, not the array itself: the caller writes the result into a store
    // and must never be able to mutate the caller's own list through it.
    expect(fromHistory).not.toBe(history);

    const fromLive = mergeTranscript([], live);
    expect(fromLive).toEqual(live);
    expect(fromLive).not.toBe(live);
  });

  it("lets a live row REPLACE its in-flight history row rather than append it", () => {
    // The streaming half of the dedupe: a tool call that was `pending` in the
    // hydrated page and is now `completed` must land ON the same index, or the
    // spinner never stops turning.
    const merged = mergeTranscript(
      [
        {
          kind: "tool-call",
          id: "tc1",
          title: "edit",
          status: "pending",
          at: 102,
        },
      ],
      [
        {
          kind: "tool-call",
          id: "tc1",
          title: "edit",
          status: "completed",
          at: 103,
        },
      ],
    );

    expect(merged).toHaveLength(1);
    expect(merged[0]).toMatchObject({
      kind: "tool-call",
      id: "tc1",
      status: "completed",
    });
  });

  it("drops a replayed row whose `at` is not newer than the history's max", () => {
    // The `at` monotonicity guard: a resumed page can hand back a row the live
    // stream already carried, and an older copy must not reorder the transcript.
    const merged = mergeTranscript(
      [{ kind: "user", text: "Hi", at: 900 }],
      [
        { kind: "user", text: "Hi", at: 100 },
        { kind: "user", text: "Later", at: 901 },
      ],
    );

    expect(merged).toHaveLength(2);
    expect(merged[1]).toMatchObject({ kind: "user", text: "Later", at: 901 });
  });
});