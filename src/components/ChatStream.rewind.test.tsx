import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { memo, type ComponentProps } from "react";
import ChatStream from "./ChatStream";
import { compactSession, resumeSession, rewindSession, sendPrompt } from "../lib/tauri";
import { useSessions } from "../store/sessions";
import { useChat } from "../store/chat";
import { useMailAi } from "../store/mailAi";
import { useTaskAssistant } from "../store/taskAssistant";
import { useQueuedPrompts } from "../store/queuedPrompts";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import { clearMentionCatalogsCache } from "../hooks/useMentionCatalogs";
import { resetStores } from "../test/resetStores";
import { seedLiveSession, seedStoredSession, deferred, flush } from "../test/chatStreamFixtures";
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

/**
 * The `MessageBubble` memo probe (perf — the reason the two rewind handlers read
 * through refs): every bubble the transcript mounted, plus the props of the LAST
 * render each bubble received.
 *
 * `React.memo` is what makes the count mean anything: the counter has to sit
 * BEHIND a `memo` wrapper, because `TranscriptUnitRow`'s `unit` prop is a fresh
 * wrapper object per message (re-derived whenever `messages` changes), so an
 * un-memo'd counter would move on every stream chunk whether or not the two
 * handlers were stable.
 *
 * The bubble itself is NOT stubbed out — only its expensive half is. The probe
 * renders the real `MessageBubble` and mocks `AgentMarkdown` (the markdown / shiki
 * parse behind every agent bubble), so the transcript keeps the real
 * `resend-user-message` / `edit-user-message` buttons this file's other thirteen
 * tests drive, and it is the real component's props that decide whether a row
 * repaints. What is pinned below is prop identity; the stub only removes the parse.
 *
 * Keyed by the message's own text (unique per row in these seeds), because a test
 * needs to count ONE named row — the trailing user bubble, in particular. The rows
 * themselves are matched by the message REFERENCES `seedStreamableTranscript`
 * returns, which is the identity the reducer preserves for every non-trailing
 * message across a chunk.
 */
type BubbleProbeProps = {
  onResendUserMessage?: (message: never) => void;
  onEditUserMessage?: (message: never) => void;
};

/** The probe's render log, keyed by the message's text. */
const bubbleProbe = {
  renders: new Map<string, number>(),
  lastProps: new Map<string, BubbleProbeProps>(),
};

/**
 * The probe key for a message. `Message` is a discriminated union and only some
 * arms carry `text`, so the key is read defensively — every seed in this file uses
 * text-bearing rows, and the fallback keeps the union closed rather than casting.
 */
function probeLabel(message: Message): string {
  return "text" in message ? message.text : `probe:${message.kind}`;
}

vi.mock("./MessageBubble", async () => {
  const { createElement } = await import("react");
  const actual = await vi.importActual<typeof import("./MessageBubble")>(
    "./MessageBubble",
  );
  return {
    default: memo(function ProbeMessageBubble(
      props: ComponentProps<typeof actual.default>,
    ) {
      const label = probeLabel(props.message);
      bubbleProbe.renders.set(label, (bubbleProbe.renders.get(label) ?? 0) + 1);
      bubbleProbe.lastProps.set(label, {
        onResendUserMessage: props.onResendUserMessage,
        onEditUserMessage: props.onEditUserMessage,
      });
      return createElement(actual.default, props);
    }),
  };
});

vi.mock("./AgentMarkdown", async () => {
  const { createElement } = await import("react");
  return {
    // `COPY_GLYPH_WALL` is a class string `MessageBubble` imports from this module,
    // so a stub that drops it would break the real bubble's render.
    COPY_GLYPH_WALL:
      "border-0 bg-transparent px-0 h-auto text-[length:inherit] transition-none hover:bg-transparent",
    AgentMarkdown: ({ text }: { text: string }) =>
      createElement("div", { "data-testid": "agent-markdown-probe" }, text),
  };
});

/** Forget every bubble the probe has seen (the transcript is re-seeded per test). */
function resetBubbleProbe(): void {
  bubbleProbe.renders.clear();
  bubbleProbe.lastProps.clear();
}

beforeEach(() => {
  vi.clearAllMocks();
  clearSkillCatalogCache();
  clearMentionCatalogsCache();
  resetStores();
  resetBubbleProbe();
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

/**
 * ONE streamed chunk: a NEW array whose non-trailing messages are the SAME
 * references, with only the trailing message replaced — the shape
 * `lib/transcript/reducer.ts:265-271` returns for a text/thought chunk.
 */
function appendChunk(existing: Message[], trailing: Message): Message[] {
  return [...existing.slice(0, -1), trailing];
}

/**
 * The transcript the probe drives: TWO settled turns, so there are non-trailing
 * bubbles of BOTH kinds to watch and one trailing USER bubble.
 *
 * The trailing row is a USER row on purpose. Four of the memo'd component's six
 * props (`message`, `isStreaming`'s derived false, `sessionId`,
 * `userActionsDisabled`) are frozen for every non-trailing row across a chunk, so
 * the two rewind handlers are the ONLY props that can move — and they are only
 * RENDERED by a user row (an agent row receives the same two `undefined`s whether
 * or not the handlers churn). A probe on an agent row could therefore never fail
 * for the reason this task fixes.
 */
function seedStreamableTranscript(): Message[] {
  const list: Message[] = [
    u("first turn", 1),
    a("a1", "first reply", 2),
    u("second turn", 3),
    a("a2", "second reply", 4),
    u("third turn", 5),
  ];
  seedLiveSession();
  useSessions.setState({ messages: { s1: list } });
  return list;
}

/** How many renders the probe has seen for the bubble carrying this message. */
function rendersOf(message: Message): number {
  return bubbleProbe.renders.get(probeLabel(message)) ?? 0;
}

/**
 * The rewind handlers are props of a MEMO'D bubble, so their identity is a
 * render-cost invariant rather than a style preference.
 *
 * The invariant: when the store hands `ChatStream` a NEW message array whose
 * non-trailing messages are the SAME references (exactly what
 * `lib/transcript/reducer.ts:265-271` returns on every streamed text/thought
 * chunk), every non-trailing `MessageBubble` must keep BOTH its render count AND
 * its two handler identities. `handleEditUserMessage` /
 * `handleResendUserMessage` HOLD that invariant today, by carrying EMPTY dep
 * arrays: every value they read — `messages` included — arrives through a ref
 * re-synced during render, so both stay one identity for the life of the
 * session. The description of them as minted afresh per chunk, with the memo
 * missing on every bubble — a full re-render of the whole column per streamed
 * word — is therefore the REGRESSION "the rewind handlers are stable across a
 * streamed chunk" below guards against, not what this code does; that test is
 * what keeps the dep arrays empty.
 *
 * Deliberately NOT a `TranscriptUnitRow` probe: that row takes NINE props and two
 * of them (`unit`, a fresh wrapper object per message, and `askRequests`, a bare
 * `.filter()` in the unmemoised `useChatSessionDerivations`) churn independently
 * of these two handlers, so a row's memo cannot go green here and is out of scope
 * by decision — only the bubble's six props are pinned, and only these two of them
 * are in this task's remit.
 */
describe("ChatStream — resend refuses a STORED session that cannot be resumed", () => {
  // The `if (!live) { if (!resumable) … }` arm in `handleResendUserMessage`,
  // and the only producer of its message in the codebase. Task 2 moved
  // `isLive` / `canResume` from closure captures into the render-phase
  // `rewindGuardsRef` bag, so this arm is where the conversion is observable
  // from the outside.
  it("errors instead of resuming a non-resumable stored session, and sends nothing", async () => {
    seedStoredSession(); // capabilities {} — no `loadSession`: not resumable
    useSessions.setState({ messages: { s1: [u("hello there", 1), a("a1", "reply", 2)] } });
    render(<ChatStream />);

    clickResend();
    await flush();

    // The refusal. The rewind DID run first — the guard is read at entry, so the
    // transcript is trimmed before the handler learns there is nothing to resume
    // into; pinning that keeps this from passing on an early `return` instead.
    expect(rewindSessionMock).toHaveBeenCalledWith("s1", 1);
    expect(screen.getByRole("alert").textContent).toBe("This session cannot be resumed.");

    // NO prompt, and no resume attempt either: the arm returns before
    // `resumeSession`, so a regression that falls through would both resume a
    // session the harness cannot restart AND send into it.
    expect(sendPromptMock).not.toHaveBeenCalled();
    expect(resumeSession).not.toHaveBeenCalled();

    // Deliberately NO assertion here about the composer's state, even though this
    // `return` does run the handler's `finally` (`setRewinding(false)`) too. The
    // Send button is `disabled` for a non-resumable stored session WHETHER OR NOT
    // that release ran, so it cannot tell a released composer from a leaked
    // `rewinding` lock — and an assertion whose comment claims to observe the
    // `finally` would be describing a mechanism it does not watch. Measured: with
    // `setRewinding(false)` deleted from `handleResendUserMessage`'s `finally`,
    // Send is STILL `disabled === true` and a Send assertion here still passes,
    // while the button that would notice is Skills — its `disabled` is
    // `!composerEnabled`, and `composerEnabled` is `isLive || canResume`, the two
    // terms that are `false` for this seed — which flips to `true`. Skills is NOT
    // asserted either: pinning it would assert that a non-resumable stored
    // session's composer is usable, which is a claim about `composerEnabled`
    // (`lib/chatSessionDerivations.ts`) and not about this arm. The `finally`'s
    // release IS pinned where it is observable and where a second Resend still gets
    // through: "settles the turn on a successful resend so the composer unlocks"
    // (live session, `rewinding` cleared, turn settled).
  });
});

describe("ChatStream — the rewind handlers are stable across a streamed chunk", () => {
  it("keeps the two handlers referentially identical, so the bubble memo can hit", async () => {
    const list = seedStreamableTranscript();
    render(<ChatStream />);
    await flush();

    // Every row has already rendered at mount (twice: the mount, then the
    // transcript's own scroll-anchoring settle pass — which happens WITH or WITHOUT
    // this fix, so the mount count is baselined rather than asserted as 1). The row
    // below is ON SCREEN, so a flat count cannot mean "nothing rendered at all".
    const mountedRenders = rendersOf(list[2]!);
    expect(mountedRenders).toBeGreaterThan(0);
    expect(screen.getByText("second turn")).toBeTruthy();
    const mountedProps = { ...bubbleProbe.lastProps.get("second turn")! };
    const mountedEdit = mountedProps.onEditUserMessage;
    const mountedResend = mountedProps.onResendUserMessage;
    expect(mountedEdit).toBeTypeOf("function");
    expect(mountedResend).toBeTypeOf("function");

    // FIVE chunks, each a NEW array whose non-trailing messages are the SAME
    // references — the reducer's shape, and what makes a flat count meaningful. A
    // fresh array of fresh objects would prove nothing. Every chunk's text is
    // distinct, so the trailing row is a new probe key each time and the log grows
    // only for rows that actually render.
    const collectedProps: BubbleProbeProps[] = [];
    for (let i = 0; i < 5; i++) {
      act(() => {
        useSessions.setState({
          messages: { s1: appendChunk(list, a(`chunk-${i}`, "more", 6)) },
        });
      });
      // The props the transcript handed that row on THIS render — a fresh handler
      // would land here the moment a dep array starts churning again.
      collectedProps.push({ ...bubbleProbe.lastProps.get("second turn")! });
    }
    await flush();

    // The tree DID render across those five chunks — the trailing bubble is a new
    // message object, so its memo misses by construction. What follows is therefore
    // about WHICH rows rendered, not about a frozen tree.
    const chunked = useSessions.getState().messages["s1"]!;
    expect(rendersOf(chunked[chunked.length - 1]!)).toBeGreaterThan(0);

    // THE INVARIANT: not one NON-TRAILING bubble re-rendered. Every row but the
    // trailing keeps its `message`, `isStreaming`, `sessionId` and
    // `userActionsDisabled` references frozen across a chunk, so the two handlers
    // are the only props that can move — and the trailing USER row is the one that
    // observes them. While `messages` sits in either dep array both handlers are
    // re-minted per chunk and all four of these counts move.
    //
    // READ THIS BEFORE "SIMPLIFYING" IT: a dep array does NOT make the callback
    // identity observable through the render count alone. `Virtuoso` re-renders its
    // item list as a unit whenever `MessageList` (memo'd) re-renders, and
    // `MessageList` re-renders on every chunk regardless (`messages.length` is one of
    // its props), so the memo'd row re-ENTERS and hands `MessageBubble` whatever
    // props the fresh row closure computed — a fresh handler included. The counts are
    // therefore the SHAPE of the win (which rows repaint); the identity is asserted
    // directly below, where it is an observation rather than an inference.
    expect(rendersOf(list[0]!)).toBe(mountedRenders);
    expect(rendersOf(list[1]!)).toBe(mountedRenders);
    expect(rendersOf(list[2]!)).toBe(mountedRenders);
    expect(rendersOf(list[3]!)).toBe(mountedRenders);

    // HANDLER IDENTITY, asserted DIRECTLY and per chunk: the handlers the
    // transcript hands down are the same closures it mounted with, in every one of
    // the six renders the chunks produced. This is the DIRECT pin on "a dep array
    // re-churns" — while `messages` (or any other churned value) sits in either dep
    // array both handlers are re-minted per chunk and these two `toBe`s fail.
    //
    // It is NOT an independent second opinion on the counts above; the two layers
    // share one precondition. A refrozen probe only ever re-records its props when
    // the row it watches actually RENDERS, so with a flat count these six
    // assertions would re-compare the mount's own props object six times over and
    // pass no matter what the handlers were. That precondition is what the four
    // `rendersOf(...)` counts above establish, and it is why they come FIRST: under
    // a churned dep array they are the ones that fail (the row repaints and the
    // count moves), so in practice they are the first failure and this loop is
    // reached only once the counts have already said the tree was live. Both layers
    // are worth keeping — the counts show WHICH rows repaint, the loop pins the
    // identity itself — but the loop's force rests on them.
    //
    // The handlers are read through the mount's non-trailing row (`list[2]`,
    // "second turn"), whose probe key is stable across the chunks — the row that
    // never re-rendered, so its recorded props are the handlers of the render that
    // last reached it.
    for (const props of [mountedProps, ...collectedProps]) {
      expect(props.onEditUserMessage).toBe(mountedEdit);
      expect(props.onResendUserMessage).toBe(mountedResend);
    }
  });

  it("still re-renders the trailing bubble, so a chunk reaches the screen", async () => {
    const list = seedStreamableTranscript();
    render(<ChatStream />);
    await flush();
    const mountedTrailing = rendersOf(list[4]!);
    expect(screen.getByText("third turn")).toBeTruthy();

    act(() => {
      useSessions.setState({ messages: { s1: appendChunk(list, a("chunk", "partial", 6)) } });
    });
    await flush();

    // The row that was trailing at mount is now non-trailing, and its count did not
    // move: a chunk does not re-render the settled part of the transcript.
    expect(rendersOf(list[4]!)).toBe(mountedTrailing);
    // The NEW trailing message is a different object, so its own memo misses and it
    // renders. Without this, the flat counts above could be the whole transcript
    // having stopped rendering at all.
    const chunked = useSessions.getState().messages["s1"]!;
    expect(rendersOf(chunked[chunked.length - 1]!)).toBe(1);
    expect(screen.getByText("partial")).toBeTruthy();
  });
});
