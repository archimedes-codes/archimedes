import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  extractEditableUserText,
  sliceMessagesBeforeUser,
  trailingUserCountFor,
  type UserMessage,
} from "./transcriptRewind";
import { rewindTranscriptToUserMessage } from "../store/transcriptRewind";
import type { Message } from "./sessionTypes";
import { expandSkillMentions } from "./skills";
import { rewindSession } from "./tauri";
import { useSessions } from "../store/sessions";
import { useChat } from "../store/chat";
import { resetStores } from "../test/resetStores";

vi.mock("./tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("./tauri");
  return {
    ...actual,
    rewindSession: vi.fn().mockResolvedValue(undefined),
  };
});

const u = (text: string, at: number): UserMessage => ({ kind: "user", text, at });
const a = (id: string, text: string, at: number): Message => ({
  kind: "agent-text",
  messageId: id,
  text,
  at,
});

describe("transcriptRewind", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  it("computes trailingUserCount from the end regardless of interleaved assistant rows", () => {
    const u1 = u("first", 1);
    const u2 = u("second", 3);
    const u3 = u("third", 5);
    const list: Message[] = [u1, a("a1", "r1", 2), u2, a("a2", "r2", 4), u3, a("a3", "r3", 6)];

    expect(trailingUserCountFor(list, u3)).toBe(1);
    expect(trailingUserCountFor(list, u2)).toBe(2);
    expect(trailingUserCountFor(list, u1)).toBe(3);
    expect(trailingUserCountFor(list, u("missing", 99))).toBeNull();
  });

  it("extracts clean user-authored text without expanded mention XML blocks", () => {
    const expanded = expandSkillMentions("fix $debug", [
      {
        name: "debug",
        description: "Debug",
        path: "/s/.agents/skills/debug/SKILL.md",
        dir: "/s/.agents/skills/debug",
        scope: "space",
        body: "Step 1",
        disableModelInvocation: false,
        shadowed: [],
      },
    ]);
    expect(extractEditableUserText(expanded)).toBe("fix $debug");
    expect(extractEditableUserText("plain prompt")).toBe("plain prompt");
  });

  it("slices messages strictly before the target user message", () => {
    const u1 = u("first", 1);
    const u2 = u("second", 3);
    const list: Message[] = [u1, a("a1", "r1", 2), u2, a("a2", "r2", 4)];
    expect(sliceMessagesBeforeUser(list, u2)).toEqual([u1, a("a1", "r1", 2)]);
    expect(sliceMessagesBeforeUser(list, u1)).toEqual([]);
  });

  it("invokes rewindSession IPC and trims useSessions messages + stopReasons", async () => {
    const u1 = u("first", 1);
    const u2 = u("second", 3);
    const list: Message[] = [u1, a("a1", "r1", 2), u2, a("a2", "r2", 4)];
    useSessions.setState({
      messages: { s1: list },
      stopReasons: { s1: "max_tokens" },
    });

    const result = await rewindTranscriptToUserMessage("s1", list, u2);
    expect(rewindSession).toHaveBeenCalledWith("s1", 1);
    expect(result).toEqual({
      rawText: "second",
      editableText: "second",
      images: undefined,
    });
    expect(useSessions.getState().messages["s1"]).toEqual([u1, a("a1", "r1", 2)]);
    expect(useSessions.getState().stopReasons["s1"]).toBeUndefined();
  });

  it("trims both resumedHistory and subsequent live messages when rewinding into resumed history", async () => {
    const u1 = u("first", 1);
    const u2 = u("second", 3);
    const u3 = u("third", 5);
    const resumed: Message[] = [u1, a("a1", "r1", 2), u2, a("a2", "r2", 4)];
    const live: Message[] = [u3, a("a3", "r3", 6)];
    const merged: Message[] = [...resumed, ...live];

    useChat.setState({ resumedHistory: { c1: resumed } });
    useSessions.setState({ messages: { c1: live } });

    await rewindTranscriptToUserMessage("c1", merged, u2);
    expect(rewindSession).toHaveBeenCalledWith("c1", 2);
    expect(useChat.getState().resumedHistory["c1"]).toEqual([u1, a("a1", "r1", 2)]);
    expect(useSessions.getState().messages["c1"]).toEqual([]);
  });
});
