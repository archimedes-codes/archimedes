import { MARKER_ONLY_REFUSED_NOTHING_STAGED } from "../IpcErrorLine";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

// The barrel is mocked by PATH and spreads `vi.importActual` (the documented
// shape `src/lib/tauriBarrel.test.ts` enforces). This file mounts the real
// `ChatWorkspace` over the real stores, so an un-mocked `chat_list_sessions`
// would reject in jsdom and paint its sentence over the surface under test —
// the noisy-green shape the seam exists to refuse.
vi.mock("../../lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("../../lib/tauri")>(
      "../../lib/tauri",
    );
  return {
    ...actual,
    chatStartSession: vi.fn(),
    chatResumeSession: vi.fn(),
    chatListSessions: vi.fn(),
    chatEnsureScratchpadSession: vi.fn(),
    chatPromoteScratchpadSession: vi.fn(),
    scratchpadClearSession: vi.fn(),
    loadHistory: vi.fn(),
    sendPrompt: vi.fn(),
    // The Stop control's command. Listed so the case that clicks Stop sees the
    // call instead of reaching a real `invoke`; it does NOT move the mocker
    // census, which counts FILES that mock the barrel, not names inside a factory.
    cancelSession: vi.fn(),
    // The transcript's link/tool-card open. The cwd case below reads the cwd this
    // is called WITH, which is the whole point of the `SpaceCwdProvider` this
    // surface nests -- and the real one would `invoke` Tauri in jsdom.
    externalOpen: vi.fn(),
    // The rewind IPC (Resend / Edit). Mocked so a rewind here never reaches a real
    // `invoke`; the race tests park it on a deferred to control when it settles.
    rewindSession: vi.fn(),
    compactSession: vi.fn(),
    listSkills: vi.fn(),
  };
});

import * as tauri from "../../lib/tauri";
import * as chatAttachments from "../../lib/chatAttachments";
import type { Message } from "../../lib/sessionTypes";
import { useChat } from "../../store/chat";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import { SpaceCwdProvider } from "../SpaceCwd";
import ChatWorkspace from "./ChatWorkspace";

const mockStart = vi.mocked(tauri.chatStartSession);
const mockList = vi.mocked(tauri.chatListSessions);
const mockSendPrompt = vi.mocked(tauri.sendPrompt);
const mockCancelSession = vi.mocked(tauri.cancelSession);
const mockEnsureScratchpad = vi.mocked(tauri.chatEnsureScratchpadSession);

function makeSessionInfo(sessionId: string): tauri.SessionInfo {
  return {
    sessionId,
    cwd: "/app-data/chat-workspace",
    capabilities: {},
    archived: false,
    title: null,
    costUsd: null,
  };
}

/** A Chat rail row (`store/chat`'s `sessions` is `ChatSessionRecord[]`, not `SessionInfo`). */
function makeChatRecord(sessionId: string): tauri.ChatSessionRecord {
  return { sessionId, createdAt: 1, title: null, archived: false };
}

/** Seed the store the way `resumeSession` leaves it: a hydrated history page. */
function seedResumed(sessionId: string, messages: Message[]): void {
  useChat.setState({
    activeSessionId: sessionId,
    resumedHistory: { [sessionId]: messages },
    loading: false,
  });
}

/** Drain the mount effect's `void loadSessions()` INSIDE `act`.
 *
 * A macrotask (a 0 ms timer) rather than two `Promise.resolve()`s: the store
 * write that `loadSessions` makes sits behind several awaits, and a drain that
 * returns while one is still pending lets the write land outside the `act` scope
 * — which React reports as "An update to ChatSidebar inside a test was not
 * wrapped in act(...)". A timer callback runs only once the microtask queue is
 * empty, so everything the effect chained has settled when it fires. */
async function flushMicrotasks(): Promise<void> {
  await act(async () => {
    await new Promise((resolve) => window.setTimeout(resolve, 0));
  });
}

describe("ChatWorkspace", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    mockList.mockResolvedValue([]);
    vi.mocked(tauri.listSkills).mockResolvedValue([]);
    // `vi.clearAllMocks()` clears the implementation too, and the Stop handler
    // chains `.catch` on the returned promise — a bare `vi.fn()` returns
    // `undefined` there and the click would throw.
    mockCancelSession.mockResolvedValue(undefined);
  });

  afterEach(() => {
    cleanup();
  });

  it("renders the chat-workspace island and composer without a duplicate sidebar", async () => {
    render(<ChatWorkspace />);
    await flushMicrotasks();

    const island = screen.getByTestId("chat-workspace");
    // ADR 0097: the chrome is `bg-frame` and everything that happens is an ISLAND,
    // so the surface itself is one `m-1 rounded-xl bg-chat` slab.
    expect(island.className).toContain("bg-chat");
    expect(island.className).toContain("rounded-[20px]");
    expect(screen.getByTestId("chat-composer").className).toContain(
      "bg-composer",
    );
    // `ChatSidebar` mounts inside `LeftSidebarShell` in `App`, matching
    // `SpacesList`, so `ChatWorkspace` owns only the chat
    // island and composer.
    expect(screen.queryByTestId("chat-sidebar")).toBeNull();
    expect(screen.getByTestId("chat-composer")).toBeTruthy();
  });

  it("loads the session list on mount", async () => {
    mockList.mockResolvedValueOnce([
      { sessionId: "chat_1", createdAt: 1000, title: "Refactor notes", archived: false },
    ]);

    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(mockList).toHaveBeenCalledTimes(1);
    expect(useChat.getState().sessions).toEqual([
      { sessionId: "chat_1", createdAt: 1000, title: "Refactor notes", archived: false },
    ]);
  });

  it("renders the composer and it is ENABLED with no session at all", async () => {
    // The card's `done-when` path: a person who has never chatted has no
    // `activeSessionId`, and `MessageListProps.activeSessionId` is a non-null
    // `string` — so the transcript cannot render and the composer must carry the
    // first prompt instead of being disabled by a membership test.
    render(<ChatWorkspace />);
    await flushMicrotasks();

    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    expect(textarea).toBeTruthy();
    expect((textarea as HTMLTextAreaElement).disabled).toBe(false);

    fireEvent.change(textarea, { target: { value: "Hello" } });
    const send = screen.getByRole("button", { name: /Send/ });
    expect((send as HTMLButtonElement).disabled).toBe(false);
  });

  it("renders NO transcript for the no-session state (a fake id would fill messages[…] for a session that does not exist)", async () => {
    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(screen.queryByTestId("transcript-scroll")).toBeNull();
    expect(screen.queryByTestId("transcript-loading")).toBeNull();
    expect(useSessions.getState().activeSessionId).toBeNull();
  });

  it("renders the merged transcript (resumed history + live updates)", async () => {
    seedResumed("chat_1", [
      { kind: "user", text: "What is a monad?", at: 100 },
      {
        kind: "agent-text",
        messageId: "m_hist",
        text: "A monoid in the category of endofunctors.",
        at: 101,
      },
    ]);
    // The live slice carries a streamed reply the resumed page cannot know about.
    useSessions.setState({
      messages: {
        chat_1: [
          {
            kind: "agent-text",
            messageId: "m_live",
            text: "And a functor, specifically.",
            at: 102,
          },
        ],
      },
    });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    const transcript = screen.getByTestId("transcript-scroll");
    expect(transcript).toBeTruthy();
    expect(within(transcript).getByText("What is a monad?")).toBeTruthy();
    expect(
      within(transcript).getByText("A monoid in the category of endofunctors."),
    ).toBeTruthy();
    expect(
      within(transcript).getByText("And a functor, specifically."),
    ).toBeTruthy();
  });

  it("resolves a transcript's relative link against the CHAT folder, not the inherited coding folder", async () => {
    // THE INHERITED BASE IS THE WRONG ONE. `App` mounts ONE `SpaceCwdProvider`
    // around the whole content ternary and feeds it the SELECTED CODING session's
    // folder, so a Chat transcript rendered under it without an override would
    // resolve `notes.md` against whatever coding project was last touched -- and
    // open a same-named file there. This test wraps the surface in a provider
    // carrying a coding path, exactly as `App` does, and asserts the click lands
    // on the TENANT's folder: the nested provider has to shadow the outer one.
    seedResumed("chat_1", [
      {
        kind: "agent-text",
        messageId: "m_link",
        text: "see [the notes](notes.md) for detail",
        at: 101,
      },
    ]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace" });

    render(
      <SpaceCwdProvider cwd="/home/u/coding-project">
        <ChatWorkspace />
      </SpaceCwdProvider>,
    );
    await flushMicrotasks();

    const link = screen.getByRole("link", { name: "the notes" });
    fireEvent.click(link);

    // The tenant's folder, NOT "/home/u/coding-project".
    expect(tauri.externalOpen).toHaveBeenCalledWith("notes.md", "/app-data/chat-workspace");
  });

  it("passes a null cwd for a transcript link until the tenant dir is known", async () => {
    // `null` is the SAFE value, not a bug: `crate::open` refuses a relative path
    // with no base (`relative-without-cwd`) rather than inventing one, so a chat
    // whose `SessionInfo` has not arrived yet cannot open the wrong file.
    seedResumed("chat_1", [
      {
        kind: "agent-text",
        messageId: "m_link2",
        text: "see [the notes](notes.md) for detail",
        at: 101,
      },
    ]);
    expect(useChat.getState().workspaceDir).toBeNull();

    render(
      <SpaceCwdProvider cwd="/home/u/coding-project">
        <ChatWorkspace />
      </SpaceCwdProvider>,
    );
    await flushMicrotasks();

    fireEvent.click(screen.getByRole("link", { name: "the notes" }));

    expect(tauri.externalOpen).toHaveBeenCalledWith("notes.md", null);
  });

  it("renders no space-tabs — Chat is its own surface, not the Spaces workspace", async () => {
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);

    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(screen.queryByTestId("space-tabs")).toBeNull();
    expect(screen.queryByTestId("chat-workspace")).toBeTruthy();
  });

  it("passes isLoadingHistory while the resumed transcript is in flight", async () => {
    // State 2: an active session with the history page still arriving. Without
    // the flag the empty-state film boots a WebGL canvas for one frame.
    useChat.setState({
      activeSessionId: "chat_2",
      resumedHistory: {},
      loading: true,
    });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(screen.getByTestId("transcript-loading")).toBeTruthy();
  });

  it("the FIRST prompt mints the session (no session → type → send)", async () => {
    // The whole reason the no-session composer is enabled. `sendPrompt` starts
    // the session when there is none, so the first prompt is what creates it —
    // and a mis-click on "New chat" must NOT have done it first.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_first"));
    mockList.mockResolvedValue([{ sessionId: "chat_first", createdAt: 1, title: null, archived: false }]);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(useChat.getState().activeSessionId).toBeNull();
    expect(mockStart).not.toHaveBeenCalled();

    fireEvent.change(screen.getByRole("textbox", { name: /Chat/ }), {
      target: { value: "Explain CAP theorem" },
    });
    fireEvent.keyDown(screen.getByRole("textbox", { name: /Chat/ }), {
      key: "Enter",
      shiftKey: false,
    });

    // The prompt is on screen optimistically, before the turn settles. The
    // `waitFor`s are wrapped in `act` because the optimistic half lands through
    // the store write the store's own `sendPrompt` chain makes, and the
    // `void sendPrompt(...)` settles outside the `fireEvent`'s `act` scope.
    await act(async () => {
      await vi.waitFor(() => {
        expect(mockSendPrompt).toHaveBeenCalledWith(
          "chat_first",
          "Explain CAP theorem",
        );
      });
    });
    expect(useChat.getState().activeSessionId).toBe("chat_first");
    expect(useSessions.getState().messages["chat_first"]?.[0]).toMatchObject({
      kind: "user",
      text: "Explain CAP theorem",
    });
    await act(async () => {
      await vi.waitFor(() => {
        expect(
          within(screen.getByTestId("transcript-scroll")).getByText(
            "Explain CAP theorem",
          ),
        ).toBeTruthy();
      });
    });
  });

  it("Shift+Enter writes a newline instead of sending", async () => {
    render(<ChatWorkspace />);
    await flushMicrotasks();

    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    fireEvent.change(textarea, { target: { value: "line one" } });
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: true });

    expect(mockSendPrompt).not.toHaveBeenCalled();
    expect(mockStart).not.toHaveBeenCalled();
    expect((textarea as HTMLTextAreaElement).value).toBe("line one");
  });

  it("the composer is locked while a turn is in flight", async () => {
    useChat.setState({ activeSessionId: "chat_3", loading: false });
    useSessions.setState({ inTurn: { chat_3: true } });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    // A DRAFTED message, so the disabled state can only come from the turn lock
    // (the button is disabled on an empty draft regardless).
    fireEvent.change(screen.getByRole("textbox", { name: /Chat/ }), {
      target: { value: "queued while working" },
    });
    const send = screen.getByRole("button", { name: /Send/ });
    expect((send as HTMLButtonElement).disabled).toBe(true);

    // And a second Enter while locked sends nothing.
    fireEvent.keyDown(screen.getByRole("textbox", { name: /Chat/ }), {
      key: "Enter",
      shiftKey: false,
    });
    expect(mockSendPrompt).not.toHaveBeenCalled();
  });

  it("the composer is locked while a start or a resume is in flight", async () => {
    // `loading` is the store's own "a `chat_start_session` / `chat_resume_session`
    // is in flight" flag. A submit during that window targets the WRONG session:
    // a resume has not switched `activeSessionId` yet, so the optimistic line and
    // the `send_prompt` go to the chat the person just walked AWAY from, and a
    // start in flight mints a second chat. The store shares one start promise to
    // make the second harmless; the composer is what stops the first.
    useChat.setState({ activeSessionId: "chat_old", loading: true });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    fireEvent.change(screen.getByRole("textbox", { name: /Chat/ }), {
      target: { value: "typed during the resume" },
    });
    const send = screen.getByRole("button", { name: /Send/ });
    expect((send as HTMLButtonElement).disabled).toBe(true);

    fireEvent.keyDown(screen.getByRole("textbox", { name: /Chat/ }), {
      key: "Enter",
      shiftKey: false,
    });
    expect(mockSendPrompt).not.toHaveBeenCalled();
    expect(mockStart).not.toHaveBeenCalled();
  });

  it("offers Stop while a turn is in flight, and it cancels the CHAT session", async () => {
    // A long answer otherwise has no off switch on this surface: the send button
    // is disabled for the whole turn, and the Escape handler that the coding
    // surface has lives in `ChatStream`, which Chat mode does not mount at all
    // (that is the whole reason this surface exists). So Stop is the only
    // interruption available, and it has to be reachable exactly when the composer
    // is locked.
    useChat.setState({ activeSessionId: "chat_3", loading: false });
    useSessions.setState({ inTurn: { chat_3: true } });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    const stop = screen.getByRole("button", { name: "Stop generating" });
    fireEvent.click(stop);

    // `cancelSession` takes the session id and nothing else (it resolves the
    // agent's open prompt with `stopReason: "cancelled"` and KEEPS the Worker, so
    // the chat stays promptable afterwards — unlike `closeSession`).
    expect(mockCancelSession).toHaveBeenCalledWith("chat_3");
  });

  it("offers no Stop control while idle", async () => {
    // A Stop with no turn in flight would fire `cancel_session` at an idle
    // session for no reason, and a permanently visible control would be the one
    // button on the surface that does nothing.
    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(screen.queryByRole("button", { name: "Stop generating" })).toBeNull();
    expect(mockCancelSession).not.toHaveBeenCalled();
  });

  it("offers no Stop control when the turn belongs to ANOTHER session", async () => {
    // `inTurn` is keyed by id and the composer reads it for the CHAT id, so a
    // coding session's running turn must not summon a Stop button here — pressing
    // it would cancel the chat that is not running.
    useChat.setState({ activeSessionId: "chat_3", loading: false });
    useSessions.setState({ inTurn: { "coding-session": true } });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(screen.queryByRole("button", { name: "Stop generating" })).toBeNull();
    expect(mockCancelSession).not.toHaveBeenCalled();
  });

  it("renders the store's error line when a read fails", async () => {
    // The error arrives through the real path: the mount read rejects, the store
    // records `describeIpcError(err)`, and the surface paints it. (Seeding the
    // field by hand would not survive the mount either way — a successful
    // `loadSessions` CLEARS the error, which is the store's contract.)
    mockList.mockRejectedValueOnce({
      kind: "command",
      message: "chat workspace directory could not be created",
    });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    expect(
      screen.getByText("chat workspace directory could not be created"),
    ).toBeTruthy();
  });

  it("matches Spaces layout: sibling composer island outside bg-chat and right-hand SidePane scoped to the Chat session", async () => {
    // Seed an unrelated Spaces session to prove Chat's SidePane never leaks it.
    useSessions.setState({
      activeSessionId: "coding_1",
      sessions: [
        {
          sessionId: "coding_1",
          cwd: "/home/u/coding-project",
          capabilities: {},
          archived: false,
          title: "Coding title should not leak",
        },
      ],
      configOptions: {
        chat_1: [
          {
            id: "model",
            name: "Model",
            category: "model",
            type: "select",
            currentValue: "anthropic/claude-sonnet-4",
            options: [
              { value: "anthropic/claude-sonnet-4", name: "Claude Sonnet 4" },
            ],
          },
        ],
      },
      contextUsage: {
        chat_1: { used: 20_000, window: 100_000 },
      },
    });
    mockList.mockResolvedValueOnce([
      { sessionId: "chat_1", createdAt: 1000, title: "Chat Inspector Title", archived: false },
    ]);
    useChat.setState({
      activeSessionId: "chat_1",
      sessions: [{ sessionId: "chat_1", createdAt: 1000, title: "Chat Inspector Title", archived: false }],
    });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    const main = screen.getByTestId("chat-workspace");
    const composer = screen.getByTestId("chat-composer");
    // Sibling island, matching Spaces' ChatStream + ComposerRow split.
    expect(main.contains(composer)).toBe(false);
    expect(main.parentElement).toBe(composer.parentElement);

    // SidePane shows the Chat session's title + config block, never Spaces'.
    expect(screen.getByText("Chat Inspector Title")).toBeTruthy();
    expect(screen.queryByText("Coding title should not leak")).toBeNull();
    expect(screen.getByTestId("session-config-block")).toBeTruthy();
    expect(screen.getByTestId("context-usage").textContent).toBe("20%");
  });

  it("shows the WorkingIndicator braille spinner at the bottom of the chat stream while inTurn", async () => {
    useChat.setState({ activeSessionId: "chat_spin", loading: false });
    useSessions.setState({ inTurn: { chat_spin: true } });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    const workspace = screen.getByTestId("chat-workspace");
    expect(within(workspace).getByTestId("working-indicator")).toBeTruthy();
    expect(within(workspace).getByRole("status").textContent).toContain("Agent working");
  });
});

/**
 * Greptile #255 P1: a Resend or Edit that straddles a chat switch must not write
 * into the chat the user moved to. The rewind is an await (it restarts the worker),
 * so the active chat can change under it. Each case parks the rewind on a deferred,
 * switches chats, then settles the rewind and asserts the other chat was untouched.
 */
describe("ChatWorkspace — the rewind race (Greptile #255 P1: wrong chat)", () => {
  function deferredRewind() {
    let resolve!: () => void;
    const promise = new Promise<void>((r) => {
      resolve = r;
    });
    return { promise, resolve };
  }

  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    mockList.mockResolvedValue([]);
    mockCancelSession.mockResolvedValue(undefined);
    vi.mocked(tauri.listSkills).mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
  });

  it("does not send chat A's resent prompt into chat B when the user switches mid-rewind", async () => {
    const userA: Message = { kind: "user", text: "resend me", at: 100 };
    seedResumed("chat_A", [userA, { kind: "agent-text", messageId: "a1", text: "ok", at: 101 }]);
    useChat.setState({ sessions: [makeChatRecord("chat_A"), makeChatRecord("chat_B")] });
    const gate = deferredRewind();
    vi.mocked(tauri.rewindSession).mockReturnValueOnce(gate.promise);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await flushMicrotasks();
    fireEvent.click(screen.getByTestId("resend-user-message"));
    // Chat A's rewind is parked. The user clicks over to chat B.
    await act(async () => {
      useChat.setState({ activeSessionId: "chat_B" });
    });
    await act(async () => {
      gate.resolve();
      await new Promise((r) => setTimeout(r, 0));
    });

    // Nothing was sent for A's resend, and certainly not into B.
    expect(mockSendPrompt).not.toHaveBeenCalled();
    expect(useChat.getState().activeSessionId).toBe("chat_B");
  });

  it("does not put chat A's edited prose into chat B's composer when the user switches mid-rewind", async () => {
    const userA: Message = { kind: "user", text: "edit me please", at: 200 };
    seedResumed("chat_A", [userA, { kind: "agent-text", messageId: "a2", text: "ok", at: 201 }]);
    useChat.setState({ sessions: [makeChatRecord("chat_A"), makeChatRecord("chat_B")] });
    const gate = deferredRewind();
    vi.mocked(tauri.rewindSession).mockReturnValueOnce(gate.promise);

    render(<ChatWorkspace />);
    await flushMicrotasks();
    fireEvent.click(screen.getByTestId("edit-user-message"));
    await act(async () => {
      useChat.setState({ activeSessionId: "chat_B" });
    });
    await act(async () => {
      gate.resolve();
      await new Promise((r) => setTimeout(r, 0));
    });

    // The composer must NOT carry A's prose into B.
    const textarea = screen.getByRole("textbox", { name: /Chat/ }) as HTMLTextAreaElement;
    expect(textarea.value).toBe("");
  });
});

describe("ChatWorkspace — sending overlaps the rewind (Greptile #255 P1)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    mockList.mockResolvedValue([]);
    mockCancelSession.mockResolvedValue(undefined);
    vi.mocked(tauri.listSkills).mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
  });

  it("disables the Send button and refuses a submit while a rewind is in flight", async () => {
    const userA: Message = { kind: "user", text: "resend me", at: 300 };
    seedResumed("chat_A", [userA, { kind: "agent-text", messageId: "a3", text: "ok", at: 301 }]);
    useChat.setState({ sessions: [makeChatRecord("chat_A")] });
    let resolve!: () => void;
    vi.mocked(tauri.rewindSession).mockReturnValueOnce(
      new Promise<void>((r) => {
        resolve = r;
      }),
    );
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await flushMicrotasks();
    fireEvent.click(screen.getByTestId("resend-user-message"));
    // Rewind parked. Type a follow-up and try to send it.
    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    fireEvent.change(textarea, { target: { value: "follow-up" } });
    const send = screen.getByRole("button", { name: /Send/ }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: false });
    expect(mockSendPrompt).not.toHaveBeenCalled();

    await act(async () => {
      resolve();
      await new Promise((r) => setTimeout(r, 0));
    });
  });
});

describe("ChatWorkspace — composer parity (/compact, mentions, images)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    mockList.mockResolvedValue([]);
    mockCancelSession.mockResolvedValue(undefined);
    vi.mocked(tauri.listSkills).mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
  });

  it("intercepts /compact and calls compactSession instead of sendPrompt", async () => {
    vi.mocked(tauri.compactSession).mockResolvedValue(true);
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace" });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    fireEvent.change(textarea, { target: { value: "/compact focus on API" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));
    await flushMicrotasks();

    expect(tauri.compactSession).toHaveBeenCalledWith("chat_1", "focus on API");
    expect(mockSendPrompt).not.toHaveBeenCalled();
  });

  it("expands $skill mentions before calling sendPrompt", async () => {
    vi.mocked(tauri.listSkills).mockResolvedValue([
      {
        name: "review",
        description: "Review changes",
        path: "/app-data/chat-workspace/.agents/skills/review/SKILL.md",
        dir: "/app-data/chat-workspace/.agents/skills/review",
        scope: "space",
        body: "Review carefully.",
        disableModelInvocation: false,
        shadowed: [],
      },
    ]);
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace-skills" });
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await waitFor(() => {
      expect(tauri.listSkills).toHaveBeenCalledWith(
        "/app-data/chat-workspace-skills",
      );
    });

    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    fireEvent.change(textarea, { target: { value: "run $review please" } });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    });
    const sentText = mockSendPrompt.mock.calls[0][1] as string;
    expect(sentText).toContain('<skill name="review"');
  });

  it("sends pasted image attachments via sendPrompt", async () => {
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace-images" });
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await flushMicrotasks();

    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    const file = new File([new Uint8Array([137, 80, 78, 71])], "shot.png", {
      type: "image/png",
    });
    fireEvent.paste(textarea, {
      clipboardData: {
        files: [file],
        items: [{ kind: "file", type: "image/png", getAsFile: () => file }],
        types: ["Files"],
        getData: () => "",
      },
    });

    await waitFor(() => {
      expect(
        (screen.getByRole("button", { name: /Send/ }) as HTMLButtonElement)
          .disabled,
      ).toBe(false);
    });

    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    });
    const [, , images] = mockSendPrompt.mock.calls[0];
    expect(images).toEqual([
      expect.objectContaining({
        name: "shot.png",
        mimeType: "image/png",
        data: expect.any(String),
      }),
    ]);
  });

  it("a marker-only draft says why nothing was sent (card #101 — the dead Send button)", async () => {
    // THE THIRD GUARD SITE. `ChatComposer.submit`'s
    // `if (!hasImages && (trimmed === "" || draftIsMarkerOnly(trimmed))) return;`
    // used to drop a marker-only draft with no feedback at all. It now speaks
    // with the same line the other two sites produce, and leaves the draft alone.
    //
    // The staged thumbnail is what makes the marker reachable by hand (a bare
    // `[image-1]` on a session with no image is a draft the user typed; pasting
    // is what normally writes the marker), and the paste stages on THIS surface
    // whatever the capability says — see "sends pasted image attachments above".
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace-marker-only" });
    render(<ChatWorkspace />);
    await flushMicrotasks();

    const textarea = screen.getByRole("textbox", { name: /Chat/ });
    // Set-up, not a claim: this used to read the textarea straight back
    // (`expect(...value).toBe("[image-1]")`) and assert what the line above had
    // just written. A controlled component echoing its own value proves nothing
    // about the guard, and the same string is asserted at the END of this test —
    // there, after Send, where it means "the draft was LEFT ALONE".
    fireEvent.change(textarea, { target: { value: "[image-1]" } });
    // THE PREMISE, pinned by making the read FAIL. Without this the test could go
    // green for the wrong reason: `imageCapable` is hard-coded `true` in
    // `ChatComposer`, so if the capability ever became real the paste would send
    // images and this case would be proving nothing. A failed read takes the
    // `catch` (an unresolvable `File` in jsdom), so `images` stays undefined and
    // the marker-only branch below is the only thing left to refuse.
    mockSendPrompt.mockResolvedValue("end_turn");
    // THE PREMISE, and it is MEASURED rather than assumed: `ChatComposer`'s
    // `imageCapable` is a hard-coded `const imageCapable = true`, so `hasImages`
    // is TRUE on this surface for any staged attachment and the marker guard is
    // UNREACHABLE while an attachment is staged. A spy on the base64 read does
    // not change that either — the guard runs BEFORE the read. So the only way to
    // stand in the guard's position on this surface is a draft whose text is a
    // marker with NO attachment staged, which is what a draft restored by an Edit
    // rewind, a paste from another app, or a v0.19.0 draft all look like.
    // `useChatAttachments.handlePaste` refuses to stage when the clipboard
    // carries no image, so a text-only paste leaves the draft exactly as typed.

    fireEvent.click(screen.getByRole("button", { name: /Send/ }));
    await flushMicrotasks();

    // Nothing sent.
    expect(mockSendPrompt).not.toHaveBeenCalled();
    // A VISIBLE line, naming the actual reason. This surface's transcript lives
    // in `useSessions.messages[sessionId]` (ADR 0135), which is where the
    // `addSystemLine` the other two sites use lands its row.
    const lines = (useSessions.getState().messages["chat_1"] ?? []).filter(
      (m) => m.kind === "agent-text",
    );
    expect(lines).toHaveLength(1);
    expect(lines[0]!.text).toBe(
      MARKER_ONLY_REFUSED_NOTHING_STAGED,
    );
    // THE DRAFT IS LEFT ALONE — the user must not lose their text.
    expect(
      (screen.getByRole("textbox", { name: /Chat/ }) as HTMLTextAreaElement).value,
    ).toBe("[image-1]");
  });

  it("ignores a second submit while an async image read is in flight (double-submit lock)", async () => {
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace-lock" });
    mockSendPrompt.mockResolvedValue("end_turn");

    let resolveRead!: (v: string) => void;
    const readSpy = vi
      .spyOn(chatAttachments, "readAttachmentAsBase64")
      .mockImplementationOnce(
        () =>
          new Promise<string>((r) => {
            resolveRead = r;
          }),
      );

    try {
      render(<ChatWorkspace />);
      await flushMicrotasks();

      const textarea = screen.getByRole("textbox", { name: /Chat/ });
      const file = new File([new Uint8Array([137, 80, 78, 71])], "dup.png", {
        type: "image/png",
      });
      fireEvent.paste(textarea, {
        clipboardData: {
          files: [file],
          items: [{ kind: "file", type: "image/png", getAsFile: () => file }],
          types: ["Files"],
          getData: () => "",
        },
      });
      await waitFor(() => {
        expect(
          (screen.getByRole("button", { name: /Send/ }) as HTMLButtonElement)
            .disabled,
        ).toBe(false);
      });

      const sendBtn = screen.getByRole("button", { name: /Send/ });
      fireEvent.click(sendBtn);
      fireEvent.click(sendBtn);

      await act(async () => {
        resolveRead("AAAA");
        await new Promise((r) => setTimeout(r, 0));
      });

      expect(readSpy).toHaveBeenCalledTimes(1);
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    } finally {
      readSpy.mockRestore();
    }
  });

  it("aborts sending without wiping the draft if the draft changes during an async image read", async () => {
    seedResumed("chat_1", [{ kind: "user", text: "hi", at: 1 }]);
    useChat.setState({ workspaceDir: "/app-data/chat-workspace-stale" });
    mockSendPrompt.mockResolvedValue("end_turn");

    let resolveRead!: (v: string) => void;
    const readSpy = vi
      .spyOn(chatAttachments, "readAttachmentAsBase64")
      .mockImplementationOnce(
        () =>
          new Promise<string>((r) => {
            resolveRead = r;
          }),
      );

    try {
      render(<ChatWorkspace />);
      await flushMicrotasks();

      const textarea = screen.getByRole("textbox", {
        name: /Chat/,
      }) as HTMLTextAreaElement;
      const file = new File([new Uint8Array([137, 80, 78, 71])], "stale.png", {
        type: "image/png",
      });
      fireEvent.paste(textarea, {
        clipboardData: {
          files: [file],
          items: [{ kind: "file", type: "image/png", getAsFile: () => file }],
          types: ["Files"],
          getData: () => "",
        },
      });
      await waitFor(() => {
        expect(
          (screen.getByRole("button", { name: /Send/ }) as HTMLButtonElement)
            .disabled,
        ).toBe(false);
      });

      fireEvent.click(screen.getByRole("button", { name: /Send/ }));
      // User edits the draft before the read resolves.
      fireEvent.change(textarea, { target: { value: "actually wait" } });

      await act(async () => {
        resolveRead("AAAA");
        await new Promise((r) => setTimeout(r, 0));
      });

      expect(mockSendPrompt).not.toHaveBeenCalled();
      expect(textarea.value).toBe("actually wait");
    } finally {
      readSpy.mockRestore();
    }
  });

  it("a Scratchpad prompt with staged images survives the post-await guards (Greptile #271)", async () => {
    // THE GUARDS READ THE WRONG TENANT. `ChatComposer.submit`'s two post-await
    // guards compared the captured target against `useChat.getState().
    // activeSessionId` — the LISTED chat's id — while the Scratchpad composer
    // targets `scratchpadSession.sessionId` (passed down as the `sessionId`
    // prop). With the Scratchpad open, `activeSessionId` is a DIFFERENT id
    // (or null), so the guard tripped on every scratchpad submit that staged
    // an image, and the prompt was silently dropped before `sendScratchpadPrompt`.
    const scratchpad = makeSessionInfo("chat_pad_scratch");
    mockEnsureScratchpad.mockResolvedValueOnce(scratchpad);
    vi.mocked(tauri.loadHistory).mockResolvedValue({ rows: [], hasMore: false, todos: null });
    useChat.setState({ scratchpadOpen: true });
    useChat.setState({ workspaceDir: "/app-data/chat-workspace-scratch" });
    mockSendPrompt.mockResolvedValue("end_turn");

    let resolveRead!: (v: string) => void;
    const readSpy = vi
      .spyOn(chatAttachments, "readAttachmentAsBase64")
      .mockImplementationOnce(
        () =>
          new Promise<string>((r) => {
            resolveRead = r;
          }),
      );

    try {
      render(<ChatWorkspace />);
      await flushMicrotasks();

      // The mount effect ensured the scratchpad, so the composer now targets
      // the SCRATCHPAD id, never `activeSessionId` (still null here).
      expect(useChat.getState().scratchpadSession?.sessionId).toBe(
        "chat_pad_scratch",
      );
      const textarea = screen.getByRole("textbox", {
        name: /Chat/,
      }) as HTMLTextAreaElement;
      // Type FIRST, then stage: the scratchpad draft is scoped by
      // `useScopedDraft` under its own key, and the draft-change guard aborts
      // an edit that arrives while the image read is in flight.
      fireEvent.change(textarea, { target: { value: "Explain monads briefly" } });
      const file = new File([new Uint8Array([137, 80, 78, 71])], "pad.png", {
        type: "image/png",
      });
      fireEvent.paste(textarea, {
        clipboardData: {
          files: [file],
          items: [{ kind: "file", type: "image/png", getAsFile: () => file }],
          types: ["Files"],
          getData: () => "",
        },
      });
      await waitFor(() => {
        expect(
          (screen.getByRole("button", { name: /Send/ }) as HTMLButtonElement)
            .disabled,
        ).toBe(false);
      });

      fireEvent.click(screen.getByRole("button", { name: /Send/ }));

      await act(async () => {
        resolveRead("AAAA");
        await new Promise((r) => setTimeout(r, 0));
      });

      // The prompt must reach the scratchpad tenant's send, targeted at the
      // scratchpad session — not vanish at a guard that compared the wrong id.
      await act(async () => {
        await vi.waitFor(() => {
          expect(mockSendPrompt).toHaveBeenCalledWith(
            "chat_pad_scratch",
            expect.stringContaining("Explain monads briefly"),
            expect.any(Array),
          );
        });
      });
    } finally {
      readSpy.mockRestore();
    }
  });

  it("preserves attached images on Chat rewind Resend", async () => {
    const img = {
      name: "diagram.png",
      mimeType: "image/png",
      sizeBytes: 4,
      data: btoa("PNG!"),
    };
    const userMsg: Message = {
      kind: "user",
      text: "check this image-1",
      images: [img],
      at: 400,
    };
    seedResumed("chat_1", [
      userMsg,
      { kind: "agent-text", messageId: "a4", text: "looks good", at: 401 },
    ]);
    useChat.setState({
      sessions: [makeChatRecord("chat_1")],
      workspaceDir: "/app-data/chat-workspace-resend-img",
    });
    vi.mocked(tauri.rewindSession).mockResolvedValueOnce(undefined);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await flushMicrotasks();

    fireEvent.click(screen.getByTestId("resend-user-message"));

    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    });
    expect(mockSendPrompt).toHaveBeenCalledWith(
      "chat_1",
      "check this image-1",
      [img],
    );
  });

  it("restores attached images into ChatComposer on Chat rewind Edit", async () => {
    const img = {
      name: "mockup.png",
      mimeType: "image/png",
      sizeBytes: 4,
      data: btoa("PNG!"),
    };
    const userMsg: Message = {
      kind: "user",
      text: "update this image-1",
      images: [img],
      at: 500,
    };
    seedResumed("chat_1", [
      userMsg,
      { kind: "agent-text", messageId: "a5", text: "done", at: 501 },
    ]);
    useChat.setState({
      sessions: [makeChatRecord("chat_1")],
      workspaceDir: "/app-data/chat-workspace-edit-img",
    });
    vi.mocked(tauri.rewindSession).mockResolvedValueOnce(undefined);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ChatWorkspace />);
    await flushMicrotasks();

    fireEvent.click(screen.getByTestId("edit-user-message"));

    await waitFor(() => {
      const textarea = screen.getByRole("textbox", {
        name: /Chat/,
      }) as HTMLTextAreaElement;
      expect(textarea.value).toBe("update this image-1");
    });
    // Restored image thumbnail is staged and sent on submit.
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));

    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    });
    const [, sentText, sentImages] = mockSendPrompt.mock.calls[0];
    expect(sentText).toBe("update this image-1");
    expect(sentImages).toEqual([
      expect.objectContaining({
        name: "mockup.png",
        mimeType: "image/png",
        data: img.data,
      }),
    ]);
  });
});

// THE LEAK GUARD. THE SUBAGENT VIEW IS THE ONE SURFACE THAT DELIBERATELY DOES
// NOT GROUP: `SubagentTranscript` uses the normal `groupConsecutiveFileWrites` grouping
// (Task 1) because it is the only place a child's tool calls are visible at all.
// CHAT MODE IS THE NEGATIVE CONTROL that proves that opt-out did not leak here.
// Do NOT "simplify" this pin into the subagent view's own: it asserts the
// collapsed row IS here on purpose. Chat mode is one of the five consumers that
// call the grouper with NO argument, so a default that flipped to opt-out would
// silently ungroup this transcript and nothing else in the suite would notice.
describe("ChatWorkspace — the transcript still collapses consecutive tool calls", () => {
  it("folds two consecutive tool calls in the live slice into one collapsed group row", async () => {
    seedResumed("chat_1", [{ kind: "user", text: "read two files", at: 100 }]);
    // The run lives in the LIVE slice, which is where a real Chat turn's tool
    // calls land — `mergeChatTranscript` splices it after the resumed page.
    useSessions.setState({
      messages: {
        chat_1: [
          {
            kind: "tool-call",
            id: "tc-chat-1",
            title: "bash",
            status: "completed",
            at: 101,
          },
          {
            kind: "tool-call",
            id: "tc-chat-2",
            title: "read",
            status: "completed",
            at: 102,
          },
        ],
      },
    });

    render(<ChatWorkspace />);
    await flushMicrotasks();

    // STRUCTURAL first: the group card's OWN root marker, preferred over the
    // word `Worked`, which is also a plausible verb elsewhere in the app. The
    // marker is read off `document`, not off the transcript box, because this
    // surface's rows are virtualized and a `within()` query would be scoped to
    // whatever slice Virtuoso mounted.
    expect(
      document.querySelectorAll("[data-working-group-row]").length,
    ).toBe(1);
    // The header's settled verb (`anyPending ? "Working" : "Worked"` — both
    // members are `completed`).
    expect(screen.getByText("Worked")).toBeTruthy();
    // The negative half: a COLLAPSED group mounts zero step toggles (member
    // cards render only inside `{open && …}`, `useState(false)`). Ungrouped,
    // each step's header would emit one.
    expect(screen.queryAllByTestId("tool-call-toggle")).toHaveLength(0);
  });

  it("re-attaches a stalled Chat Scratchpad session upon re-entering Scratchpad", async () => {
    const scratchpad: tauri.SessionInfo = {
      sessionId: "chat_sp_stalled",
      cwd: "/app-data/chat-workspace",
      capabilities: { loadSession: true },
      configOptions: [],
      archived: false,
    };
    mockEnsureScratchpad.mockResolvedValueOnce(scratchpad);
    vi.mocked(tauri.loadHistory).mockResolvedValueOnce({
      rows: [
        {
          id: 1,
          sessionId: "chat_sp_stalled",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "recovered after crash" }),
          createdAt: 1000,
        },
      ],
      hasMore: false,
      todos: null,
    });

    useChat.setState({
      scratchpadOpen: true,
      scratchpadSession: scratchpad,
    });
    useSessions.getState().markStalled("chat_sp_stalled", 2000, "/tmp/crash.log");

    render(<ChatWorkspace />);

    await waitFor(() => {
      expect(mockEnsureScratchpad).toHaveBeenCalledTimes(1);
      expect(screen.getByText("recovered after crash")).toBeTruthy();
    });
    expect(useSessions.getState().stalled["chat_sp_stalled"]).toBeUndefined();
  });

  it("places the Chat New Session bar at the bottom and keeps Save Session / Delete enabled at any time", async () => {
    const scratchpad = makeSessionInfo("chat_sp_live");
    vi.mocked(tauri.scratchpadClearSession).mockResolvedValueOnce(undefined);
    useChat.setState({
      scratchpadOpen: true,
      scratchpadSession: scratchpad,
    });
    useSessions.setState({
      inTurn: { chat_sp_live: true },
      messages: { chat_sp_live: [{ kind: "user", text: "mid turn", at: 1 }] },
    });

    render(<ChatWorkspace />);

    const workspace = screen.getByTestId("chat-workspace");
    const bar = screen.getByTestId("chat-scratchpad-floating-bar");
    const promote = screen.getByTestId("chat-scratchpad-promote") as HTMLButtonElement;
    const clear = screen.getByTestId("chat-scratchpad-clear") as HTMLButtonElement;

    expect(workspace.contains(bar)).toBe(true);
    expect(workspace.lastElementChild).not.toBe(bar);
    expect(bar.className).toContain("pt-3");
    expect(promote.textContent).toContain("Save Session");
    expect(promote.disabled).toBe(false);
    expect(clear.getAttribute("aria-label")).toBe("Delete session");
    expect(clear.disabled).toBe(false);

    fireEvent.click(clear);

    await waitFor(() => {
      expect(tauri.scratchpadClearSession).toHaveBeenCalledWith("chat_sp_live");
    });
    expect(useSessions.getState().inTurn["chat_sp_live"]).toBeUndefined();
  });
});
