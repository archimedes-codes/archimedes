import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import ChatStream from "./ChatStream";
import { compactSession, rewindSession, sendPrompt } from "../lib/tauri";
import { useSessions } from "../store/sessions";
import { useChat } from "../store/chat";
import { useMailAi } from "../store/mailAi";
import { useTaskAssistant } from "../store/taskAssistant";
import { useQueuedPrompts } from "../store/queuedPrompts";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import { clearMentionCatalogsCache } from "../hooks/useMentionCatalogs";
import { resetStores } from "../test/resetStores";
import { seedLiveSession, deferred, flush } from "../test/chatStreamFixtures";
import { taskBlock } from "../lib/taskPrompt";
import type { Message } from "../lib/sessionTypes";
import type { TaskRow } from "../lib/tauri";

/**
 * `ChatStream` — the Resend / Edit rewind paths (Greptile review of PR #255).
 *
 * These are COMPONENT tests on purpose: the rewind bugs live in the wiring
 * between `handleResendUserMessage` / `handleEditUserMessage`, the dispatch hook
 * and the attachment hook, and only the mounted component shows that wiring.
 * Kept out of `ChatStream.test.tsx`, which is BASELINED at its exact code-line
 * count (the size ratchet refuses growth), so the sibling file is the honest route.
 *
 * The IPC boundary is the barrel (`lib/tauri`). Both `rewindSession` and
 * `sendPrompt` are driven through `vi.mock` so the test controls the timing of
 * the rewind and the send, which is what the race tests need.
 */

beforeAll(() => {
  URL.createObjectURL = vi.fn((file: File) => `blob:mock-${file.name}`);
  URL.revokeObjectURL = vi.fn();
  HTMLElement.prototype.scrollIntoView = vi.fn();
  HTMLElement.prototype.hasPointerCapture = vi.fn(() => false);
  HTMLElement.prototype.setPointerCapture = vi.fn();
  HTMLElement.prototype.releasePointerCapture = vi.fn();
});

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    rewindSession: vi.fn().mockResolvedValue(undefined),
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    startSession: vi.fn().mockResolvedValue({
      sessionId: "s2",
      cwd: "/home/u/proj",
      capabilities: {},
      archived: false,
    }),
    closeSession: vi.fn().mockResolvedValue(undefined),
    resumeSession: vi.fn().mockResolvedValue({
      sessionId: "s1",
      cwd: "/home/u/proj",
      capabilities: { loadSession: true, promptCapabilities: { image: true } },
      archived: false,
    }),
    cancelSession: vi.fn().mockResolvedValue(undefined),
    compactSession: vi.fn().mockResolvedValue(true),
    loadHistory: vi.fn().mockResolvedValue({ rows: [], hasMore: false, todos: null }),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listMcpServersEffective: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi.fn().mockResolvedValue({ entries: [], truncated: false }),
    listCompletionEntries: vi.fn().mockResolvedValue({ entries: [], truncated: false }),
    readClipboardImage: vi.fn().mockResolvedValue(null),
    readFileBytes: vi.fn().mockResolvedValue(null),
  };
});

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

beforeEach(() => {
  vi.clearAllMocks();
  clearSkillCatalogCache();
  clearMentionCatalogsCache();
  resetStores();
});

/** The `images` field of a user message, derived from the real `Message` union so it
 * cannot drift from the wire shape. */
type UserImages = Extract<Message, { kind: "user" }>["images"];

const u = (text: string, at: number, images?: UserImages): Message =>
  images === undefined
    ? { kind: "user", text, at }
    : { kind: "user", text, at, images };
const a = (id: string, text: string, at: number): Message => ({
  kind: "agent-text",
  messageId: id,
  text,
  at,
});

/** A card whose block travels with a launch message. */
const card = {
  id: "t-42",
  title: "Ship the rewind fix",
  body: "Walk the transcript.",
  stageSlug: "implement",
} as unknown as TaskRow;

/** Seed `s1` with a settled transcript: one user turn, one agent reply. */
function seedTranscript(userText: string): { user: Message; list: Message[] } {
  const user = u(userText, 1);
  const list: Message[] = [user, a("a1", "reply", 2)];
  seedLiveSession();
  useSessions.setState({ messages: { s1: list } });
  return { user, list };
}

const sendPromptMock = vi.mocked(sendPrompt);
const rewindSessionMock = vi.mocked(rewindSession);

function clickResend() {
  fireEvent.click(screen.getByTestId("resend-user-message"));
}

describe("ChatStream — Resend (Greptile #255 P1: resend leaves the chat locked)", () => {
  it("settles the turn on a successful resend so the composer unlocks", async () => {
    seedTranscript("hello there");
    render(<ChatStream />);

    clickResend();
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(useSessions.getState().inTurn["s1"]).toBe(false));
    expect(useSessions.getState().stopReasons["s1"]).toBe("end_turn");
  });

  it("settles the turn when the resent prompt fails, so the composer is not stranded", async () => {
    seedTranscript("hello there");
    sendPromptMock.mockRejectedValueOnce(new Error("worker is gone"));
    render(<ChatStream />);

    clickResend();
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(useSessions.getState().inTurn["s1"]).toBe(false));
    expect(useSessions.getState().stopReasons["s1"]).toBe("end_turn");
  });
});

describe("ChatStream — Resend keeps the <task> launch block (Greptile #255 P1)", () => {
  it("sends the task block verbatim, so the task ID, title and body reach the model", async () => {
    const block = taskBlock(card, []);
    const userText = `Let's work on Implement.\n\n${block}`;
    seedTranscript(userText);
    useSessions.setState({
      messages: { s1: [u(userText, 1), a("a1", "reply", 2)] },
    });
    render(<ChatStream />);

    clickResend();
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    const sent = sendPromptMock.mock.calls[0]![1] as string;
    expect(sent.endsWith(block)).toBe(true);
    expect(sent).toContain('<task id="t-42"');
    expect(sent).toContain("Walk the transcript.");
  });

  it("rewinds the transcript before resending, so the original turn is not duplicated", async () => {
    seedTranscript("hello there");
    render(<ChatStream />);

    clickResend();
    await waitFor(() => expect(rewindSessionMock).toHaveBeenCalledWith("s1", 1));
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
  });
});

describe("ChatStream — sending overlaps the rewind (Greptile #255 P1)", () => {
  it("does not dispatch a second send for the session while the rewind is in flight", async () => {
    seedTranscript("hello there");
    const gate = deferred<void>();
    rewindSessionMock.mockReturnValueOnce(gate.promise);
    render(<ChatStream />);

    clickResend();
    // Rewind is now parked on `gate`. The composer must refuse a normal send.
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "queued follow-up" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await flush();
    expect(sendPromptMock).not.toHaveBeenCalled();

    await act(async () => {
      gate.resolve();
      await flush();
    });
  });

  it("disables the composer send button while the rewind is in flight", async () => {
    seedTranscript("hello there");
    const gate = deferred<void>();
    rewindSessionMock.mockReturnValueOnce(gate.promise);
    render(<ChatStream />);

    fireEvent.change(screen.getByRole("textbox"), { target: { value: "draft" } });
    clickResend();
    await flush();
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);

    await act(async () => {
      gate.resolve();
      await flush();
    });
  });
});

// Keep the other stores' rewind-target state from leaking between tests.
describe("rewind guard bookkeeping", () => {
  it("resets the chat stores between tests", () => {
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useMailAi.getState().activeMailSessionId).toBeNull();
    expect(useTaskAssistant.getState().activeSessionBySpace).toEqual({});
  });
});

describe("ChatStream — Edit re-attaches the <task> block on send (Greptile #255 P1)", () => {
  it("a failed later Edit does not leave an earlier Edit's task block armed for the next send", async () => {
    // Two user turns. The first carries a task block; the second is plain.
    const block = taskBlock(card, []);
    const withTask = `Let's work on Implement.\n\n${block}`;
    seedLiveSession();
    useSessions.setState({
      messages: { s1: [u("earlier turn", 0), a("a0", "ok", 1), u(withTask, 2), a("a1", "reply", 3), u("plain follow-up", 4), a("a2", "ok", 5)] },
    });
    render(<ChatStream />);
    await flush();

    // First Edit targets the task-bearing turn (index 1 of the two-plus user rows).
    // Its rewind keeps "earlier turn", so the second user row survives afterwards.
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await flush();
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("Let's work on Implement.");

    // Re-render from the rewound store: the earlier turn is the only user row now,
    // so a second Edit must target a turn that still exists. Restore the plain turn
    // directly, then Edit it with a FAILING rewind.
    useSessions.setState({
      messages: { s1: [u("earlier turn", 0), a("a0", "ok", 1), u("plain follow-up", 4), a("a2", "ok", 5)] },
    });
    await flush();
    rewindSessionMock.mockRejectedValueOnce(new Error("rewind refused"));
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await waitFor(() => expect(screen.getByText("rewind refused")).toBeTruthy());

    fireEvent.change(screen.getByRole("textbox"), { target: { value: "new prompt" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    const sent = sendPromptMock.mock.calls[0]![1] as string;
    expect(sent).toBe("new prompt");
    expect(sent).not.toContain("<task");
  });
});

describe("ChatStream — an Edited prompt carries its <task> block to the wire (Greptile #255 P1)", () => {
  it("Edit then send re-attaches the verbatim task block, so the task ID reaches the model", async () => {
    const block = taskBlock(card, []);
    seedLiveSession();
    useSessions.setState({
      messages: {
        s1: [
          u("earlier turn", 0),
          a("a0", "ok", 1),
          u(`Let's work on Implement.\n\n${block}`, 2),
          a("a1", "reply", 3),
        ],
      },
    });
    render(<ChatStream />);
    await flush();

    // Edit the task-bearing turn (index 1: the earlier turn is kept by the rewind).
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await flush();
    // The composer shows only the visible prose, never the block.
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("Let's work on Implement.");

    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "Let's work on Implement, but tighter." },
    });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    const sent = sendPromptMock.mock.calls[0]![1] as string;
    expect(sent.startsWith("Let's work on Implement, but tighter.")).toBe(true);
    expect(sent.endsWith(block)).toBe(true);
    expect(sent).toContain('<task id="t-42"');
  });
});

describe("ChatStream — the Edit block is spent exactly once, at commit (Greptile #255 P1)", () => {
  it("a send that fails AFTER commit has already spent the block, so a retry does not re-attach it twice", async () => {
    const block = taskBlock(card, []);
    seedLiveSession();
    useSessions.setState({
      messages: {
        s1: [u("earlier turn", 0), a("a0", "ok", 1), u(`Let's work on Implement.\n\n${block}`, 2), a("a1", "reply", 3)],
      },
    });
    render(<ChatStream />);
    await flush();
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await flush();

    // The first send commits (the user row is written) and then the agent call fails.
    sendPromptMock.mockRejectedValueOnce(new Error("agent crashed"));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "edited" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByText("agent crashed")).toBeTruthy());

    // A retry must not re-attach the block: its user row already exists, so it was spent.
    sendPromptMock.mockResolvedValueOnce("end_turn");
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "retry" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(2));
    const retried = sendPromptMock.mock.calls[1]![1] as string;
    expect(retried).toBe("retry");
    expect(retried).not.toContain("<task");
  });
});

describe("ChatStream — the Edit block survives a send that never commits (Greptile #255 P1)", () => {
  it("a send that bails before commit leaves the block armed for the next submit", async () => {
    const block = taskBlock(card, []);
    seedLiveSession();
    useSessions.setState({
      messages: {
        s1: [u("earlier turn", 0), a("a0", "ok", 1), u(`Let's work on Implement.\n\n${block}`, 2), a("a1", "reply", 3)],
      },
    });
    render(<ChatStream />);
    await flush();
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await flush();

    // A composer command (`/compact`) is consumed BEFORE commit and sends nothing. It
    // must not spend the block: the user has not sent the edited prompt yet. Submitted
    // through the Send button, because Enter on a `/` token is swallowed by the picker.
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "/compact" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(compactSession).toHaveBeenCalledWith("s1", null));
    expect(sendPromptMock).not.toHaveBeenCalled();

    // The real edited prompt is then sent, and it still carries the block.
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "the real prompt" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    const sent = sendPromptMock.mock.calls[0]![1] as string;
    expect(sent.endsWith(block)).toBe(true);
  });
});

describe("ChatStream — an Edited prompt queued while the composer is locked keeps its <task> block (Greptile #255 summary)", () => {
  it("a queued Edit carries the verbatim task block into the queue entry, and so onto the wire on Flush", async () => {
    const block = taskBlock(card, []);
    seedLiveSession();
    useSessions.setState({
      messages: {
        s1: [
          u("earlier turn", 0),
          a("a0", "ok", 1),
          u(`Let's work on Implement.\n\n${block}`, 2),
          a("a1", "reply", 3),
        ],
      },
    });
    render(<ChatStream />);
    await flush();

    // Edit while the composer is still unlocked: the block is held back from the composer.
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await flush();

    // A turn starts before the user submits (e.g. an agent-initiated turn), so the edited
    // prompt is QUEUED rather than sent. The block must travel with the queued prompt.
    act(() => {
      useSessions.getState().beginTurn("s1");
    });
    fireEvent.change(screen.getByRole("textbox"), {
      target: { value: "Let's work on Implement, but tighter." },
    });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    expect(sendPromptMock).not.toHaveBeenCalled();

    const queued = useQueuedPrompts.getState().bySession["s1"] ?? [];
    expect(queued).toHaveLength(1);
    expect(queued[0]!.text.startsWith("Let's work on Implement, but tighter.")).toBe(true);
    expect(queued[0]!.text.endsWith(block)).toBe(true);

    // The turn ends: the Flush sends the queued prompt, and the block reaches the wire verbatim.
    act(() => {
      useSessions.getState().turnCompleted("s1", "end_turn");
    });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    const sent = sendPromptMock.mock.calls[0]![1] as string;
    expect(sent.endsWith(block)).toBe(true);
    expect(sent).toContain('<task id="t-42"');
  });

  it("a queued Edit SPENDS the block at enqueue, so a later plain prompt is not given it a second time", async () => {
    const block = taskBlock(card, []);
    seedLiveSession();
    useSessions.setState({
      messages: {
        s1: [
          u("earlier turn", 0),
          a("a0", "ok", 1),
          u(`Let's work on Implement.\n\n${block}`, 2),
          a("a1", "reply", 3),
        ],
      },
    });
    render(<ChatStream />);
    await flush();
    fireEvent.click(screen.getAllByTestId("edit-user-message")[1]!);
    await flush();

    act(() => {
      useSessions.getState().beginTurn("s1");
    });
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "edited" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });

    // Let the queued prompt flush, then wait for the composer to unlock again.
    act(() => {
      useSessions.getState().turnCompleted("s1", "end_turn");
    });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(useSessions.getState().inTurn["s1"]).toBeFalsy());

    // A brand-new plain prompt must NOT pick up the block: it was spent at enqueue.
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "plain follow-up" } });
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    await waitFor(() => expect(sendPromptMock).toHaveBeenCalledTimes(2));
    const followUp = sendPromptMock.mock.calls[1]![1] as string;
    expect(followUp).toBe("plain follow-up");
    expect(followUp).not.toContain("<task");
  });
});
