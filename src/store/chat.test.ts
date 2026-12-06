import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetStores } from "../test/resetStores";

// The barrel is mocked by PATH, the documented way, and spreads `vi.importActual`
// so an export this file does not name still resolves (the rule
// `src/lib/tauriBarrel.test.ts` exists to enforce). The store imports the
// WRAPPERS, so a mock on the wrapper names is the only way to see the calls: an
// un-mocked `chat_start_session` rejects in jsdom and the store would land its
// sentence in `error` for a reason that has nothing to do with the case.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../lib/tauri")>(
    "../lib/tauri",
  );
  return {
    ...actual,
    chatStartSession: vi.fn(),
    chatResumeSession: vi.fn(),
    chatListSessions: vi.fn(),
    loadHistory: vi.fn(),
    sendPrompt: vi.fn(),
  };
});

import * as tauri from "../lib/tauri";
import { useChat } from "./chat";
import { useSessions } from "./sessions";

const mockStart = vi.mocked(tauri.chatStartSession);
const mockResume = vi.mocked(tauri.chatResumeSession);
const mockList = vi.mocked(tauri.chatListSessions);
const mockLoadHistory = vi.mocked(tauri.loadHistory);
const mockSendPrompt = vi.mocked(tauri.sendPrompt);

function makeSessionInfo(sessionId: string): tauri.SessionInfo {
  return {
    sessionId,
    // The Chat tenant owns its cwd — the wire carries it, the frontend never
    // passes one (`chat_start_session` takes no argument at all).
    cwd: "/app-data/chat-workspace",
    capabilities: {},
    archived: false,
    title: null,
    costUsd: null,
  };
}

function makeRecord(
  sessionId: string,
  title: string | null = null,
): tauri.ChatSessionRecord {
  return { sessionId, createdAt: 1000, title };
}

/** An empty transcript page, for the cases that only care about the CALLS. */
function emptyPage(_sessionId: string): tauri.HistoryPage {
  return { rows: [], hasMore: false, todos: null };
}

describe("useChat", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  it("starts empty: no active session, no records, no error", () => {
    const state = useChat.getState();
    expect(state.activeSessionId).toBeNull();
    expect(state.sessions).toEqual([]);
    expect(state.resumedHistory).toEqual({});
    expect(state.loading).toBe(false);
    expect(state.error).toBeNull();
  });

  it("loadSessions fills the list from chat_list_sessions", async () => {
    mockList.mockResolvedValueOnce([
      makeRecord("chat_1", "Refactor notes"),
      makeRecord("chat_2"),
    ]);

    await useChat.getState().loadSessions();

    expect(mockList).toHaveBeenCalledTimes(1);
    expect(useChat.getState().sessions.map((s) => s.sessionId)).toEqual([
      "chat_1",
      "chat_2",
    ]);
  });

  it("startSession stores the id and refreshes the list", async () => {
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_new"));
    mockList.mockResolvedValueOnce([makeRecord("chat_new", "First chat")]);

    const id = await useChat.getState().startSession();

    // No argument — a Chat session belongs to no Space.
    expect(mockStart).toHaveBeenCalledTimes(1);
    expect(mockStart.mock.calls[0]!).toHaveLength(0);
    expect(id).toBe("chat_new");
    expect(useChat.getState().activeSessionId).toBe("chat_new");
    expect(mockList).toHaveBeenCalledTimes(1);
    expect(useChat.getState().sessions).toHaveLength(1);
  });

  it("startSession still returns the id when the list refresh fails", async () => {
    // The list is decoration; the session EXISTS the moment the command resolves,
    // so a failed re-read must not throw the fresh id away.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_new"));
    mockList.mockRejectedValueOnce({ kind: "command", message: "list exploded" });

    const id = await useChat.getState().startSession();

    expect(id).toBe("chat_new");
    expect(useChat.getState().activeSessionId).toBe("chat_new");
    expect(useChat.getState().sessions).toEqual([]);
  });

  it("resumeSession hydrates resumedHistory from loadHistory", async () => {
    mockResume.mockResolvedValueOnce(makeSessionInfo("chat_old"));
    mockLoadHistory.mockResolvedValueOnce({
      rows: [
        {
          id: 1,
          sessionId: "chat_old",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "What is a monad?" }),
          createdAt: 1000,
        },
        {
          id: 2,
          sessionId: "chat_old",
          // `hydrateRow` switches on `"agent-text"` (not `"agent"`), and reads the
          // message id from `messageKey`, not the payload.
          kind: "agent-text",
          messageKey: "m1",
          payloadJson: JSON.stringify({
            text: "A monoid in the category of endofunctors.",
          }),
          createdAt: 1001,
        },
      ],
      hasMore: false,
      todos: null,
    });

    await useChat.getState().resumeSession("chat_old");

    expect(mockResume).toHaveBeenCalledWith("chat_old");
    expect(mockLoadHistory).toHaveBeenCalledWith("chat_old");
    expect(useChat.getState().activeSessionId).toBe("chat_old");
    expect(useChat.getState().resumedHistory["chat_old"]).toHaveLength(2);
    expect(useChat.getState().loading).toBe(false);
  });

  it("resumeSession on the ALREADY-ACTIVE session is a no-op", async () => {
    // A Chat session lives in NONE of `useSessions`' three lists (that is the
    // isolation ADR 0135 D5 exists for), so the generic "is this id already
    // open?" guard the coding surface has does not answer for Chat. Without this
    // guard, re-clicking the rail's active row runs `chat_resume_session` again,
    // and the engine's `attach` has no already-attached check: it spawns a SECOND
    // Worker onto the same id and drops the first handle without `send_close`, so
    // that child's exit fires `session-stalled` on the very session the person is
    // looking at. The rail has no `active ===` guard of its own (its
    // `aria-pressed` is cosmetic), so the store is the only place that can refuse.
    mockResume.mockResolvedValueOnce(makeSessionInfo("chat_live"));
    mockLoadHistory.mockResolvedValue(emptyPage("chat_live"));
    await useChat.getState().resumeSession("chat_live");
    expect(mockResume).toHaveBeenCalledTimes(1);

    // Same id again: no second command, no second history read.
    await useChat.getState().resumeSession("chat_live");
    expect(mockResume).toHaveBeenCalledTimes(1);
    expect(mockLoadHistory).toHaveBeenCalledTimes(1);
    expect(useChat.getState().activeSessionId).toBe("chat_live");
    expect(useChat.getState().error).toBeNull();
  });

  it("resumeSession on a DIFFERENT id while one is active still resumes", async () => {
    // The guard must not become "resume is disabled once anything is active" —
    // walking the rail is the only way to reach an older Chat transcript.
    mockResume
      .mockResolvedValueOnce(makeSessionInfo("chat_a"))
      .mockResolvedValueOnce(makeSessionInfo("chat_b"));
    mockLoadHistory.mockImplementation(async (id: string) => emptyPage(id));
    await useChat.getState().resumeSession("chat_a");
    await useChat.getState().resumeSession("chat_b");
    expect(mockResume).toHaveBeenCalledTimes(2);
    expect(mockResume).toHaveBeenLastCalledWith("chat_b");
    expect(useChat.getState().activeSessionId).toBe("chat_b");
  });

  it("sendPrompt is optimistic and does not await send_prompt", async () => {
    // Rust's `send_prompt` resolves only when the TURN settles, so awaiting it
    // here would freeze the composer for the whole turn and the user's own line
    // would appear late (or never, on a long turn). The store therefore fires the
    // command and settles it into `turnCompleted` on its own.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_s"));
    mockList.mockResolvedValueOnce([makeRecord("chat_s")]);
    let resolveTurn!: (reason: tauri.StopReason) => void;
    mockSendPrompt.mockReturnValueOnce(
      new Promise<tauri.StopReason>((resolve) => {
        resolveTurn = resolve;
      }),
    );

    await useChat.getState().sendPrompt("  Explain CAP theorem  ");

    // The command was fired…
    expect(mockSendPrompt).toHaveBeenCalledWith("chat_s", "Explain CAP theorem");
    // …while it is STILL in flight, and yet the optimistic half already landed.
    expect(useSessions.getState().messages["chat_s"]).toHaveLength(1);
    expect(useSessions.getState().messages["chat_s"]?.[0]).toMatchObject({
      kind: "user",
      text: "Explain CAP theorem",
    });
    expect(useSessions.getState().inTurn["chat_s"]).toBe(true);

    resolveTurn("end_turn");
    await vi.waitFor(() => {
      expect(useSessions.getState().inTurn["chat_s"]).toBe(false);
    });
    expect(useSessions.getState().stopReasons["chat_s"]).toBe("end_turn");
  });

  it("sendPrompt starts a session when there is none", async () => {
    // The card's `done-when` path at store level: the FIRST prompt is what mints
    // the session, so a person who has never chatted can just type.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_first"));
    mockList.mockResolvedValueOnce([makeRecord("chat_first")]);
    mockSendPrompt.mockResolvedValueOnce("end_turn");

    expect(useChat.getState().activeSessionId).toBeNull();
    await useChat.getState().sendPrompt("Hello");

    expect(mockStart).toHaveBeenCalledTimes(1);
    expect(useChat.getState().activeSessionId).toBe("chat_first");
    expect(mockSendPrompt).toHaveBeenCalledWith("chat_first", "Hello");
  });

  it("sendPrompt with no session does NOT send when the start fails", async () => {
    mockStart.mockRejectedValueOnce({
      kind: "command",
      message: "no models configured",
    });

    await useChat.getState().sendPrompt("Hello");

    expect(mockSendPrompt).not.toHaveBeenCalled();
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().error).toContain("no models configured");
  });

  it("sendPrompt ignores a blank draft without touching IPC", async () => {
    await useChat.getState().sendPrompt("   ");
    expect(mockStart).not.toHaveBeenCalled();
    expect(mockSendPrompt).not.toHaveBeenCalled();
  });

  it("an ipc failure lands in error not a throw", async () => {
    mockStart.mockRejectedValueOnce({
      kind: "command",
      message: "chat workspace directory could not be created",
    });

    // The awaited call RESOLVES (to `null`) — a rejected store action would
    // surface as an unhandled rejection in every caller that does `void …`.
    await expect(useChat.getState().startSession()).resolves.toBeNull();
    expect(useChat.getState().error).toContain(
      "chat workspace directory could not be created",
    );

    mockList.mockRejectedValueOnce({ kind: "command", message: "list exploded" });
    await expect(useChat.getState().loadSessions()).resolves.toBeUndefined();
    expect(useChat.getState().error).toContain("list exploded");

    mockResume.mockRejectedValueOnce({ kind: "command", message: "resume exploded" });
    await expect(useChat.getState().resumeSession("chat_x")).resolves.toBeUndefined();
    expect(useChat.getState().error).toContain("resume exploded");
  });

  it("a rejected sendPrompt settles the turn and records the error", async () => {
    useChat.setState({ activeSessionId: "chat_live" });
    mockSendPrompt.mockRejectedValueOnce({
      kind: "command",
      message: "session is closed",
    });

    await useChat.getState().sendPrompt("still there?");

    // The turn bookkeeping must not stay wedged on a failed send — a stuck
    // `inTurn` would lock the composer forever.
    await vi.waitFor(() => {
      expect(useSessions.getState().inTurn["chat_live"]).toBe(false);
    });
    expect(useSessions.getState().stopReasons["chat_live"]).toBe("end_turn");
    expect(useChat.getState().error).toContain("session is closed");
  });

  it("clearError blanks the error line", async () => {
    mockStart.mockRejectedValueOnce({ kind: "command", message: "boom" });
    await useChat.getState().startSession();
    expect(useChat.getState().error).toContain("boom");
    useChat.getState().clearError();
    expect(useChat.getState().error).toBeNull();
  });

  it("is restored by resetStores()", () => {
    // A store absent from `ALL_STORES` leaks its state between test files, which
    // is how a component test starts passing because an earlier file left an
    // `activeSessionId` standing.
    useChat.setState({
      activeSessionId: "chat_dirty",
      sessions: [makeRecord("chat_dirty", "Dirty")],
      resumedHistory: { chat_dirty: [{ kind: "user", text: "x", at: 1 }] },
      loading: true,
      error: "dirty",
    });

    resetStores();

    expect(useChat.getState()).toEqual(useChat.getInitialState());
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().sessions).toEqual([]);
    expect(useChat.getState().resumedHistory).toEqual({});
    expect(useChat.getState().loading).toBe(false);
    expect(useChat.getState().error).toBeNull();
  });
});
