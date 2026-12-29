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
    chatEnsureScratchpadSession: vi.fn(),
    chatPromoteScratchpadSession: vi.fn(),
    scratchpadClearSession: vi.fn(),
    loadHistory: vi.fn(),
    sendPrompt: vi.fn(),
    // The Scratchpad config write. Listed for the same reason `cancelSession`
    // is: the `setScratchpadConfigOption` cases would otherwise reach a real
    // `invoke` in jsdom ("Cannot read properties of undefined (reading
    // 'invoke')") and fail for a reason that has nothing to do with the case.
    setSessionConfigOption: vi.fn(),
    // The Stop control's command. Listed so the `stopSession` cases see the call
    // instead of reaching a real `invoke` in jsdom; adding a NAME to an existing
    // factory changes no census (the pin counts FILES that mock the barrel).
    cancelSession: vi.fn(),
    closeSession: vi.fn(),
    setSessionArchived: vi.fn(),
    deleteSession: vi.fn(),
  };
});

import * as tauri from "../lib/tauri";
import { useChat } from "./chat";
import { useInteractive, type CostUpdatePayload } from "./interactive";
// `releaseUnseenTranscripts` is imported rather than simulated: it is ADR 0073's
// eviction, its keep-set is the whole reason this case exists, and a hand-written
// `delete messages[id]` would let the test drift from what production actually
// removes (it also drops `history[id]` and salvages the recency stamp).
import { releaseUnseenTranscripts, useSessions } from "./sessions";
import {
  subscribeAcceptedExecutionDirectoryRetirement,
} from "./executionDirectoryCleanup";

const mockStart = vi.mocked(tauri.chatStartSession);
const mockResume = vi.mocked(tauri.chatResumeSession);
const mockList = vi.mocked(tauri.chatListSessions);
const mockEnsureScratchpad = vi.mocked(tauri.chatEnsureScratchpadSession);
const mockPromoteScratchpad = vi.mocked(tauri.chatPromoteScratchpadSession);
const mockClearScratchpad = vi.mocked(tauri.scratchpadClearSession);
const mockLoadHistory = vi.mocked(tauri.loadHistory);
const mockSendPrompt = vi.mocked(tauri.sendPrompt);
const mockSetConfigOption = vi.mocked(tauri.setSessionConfigOption);
const mockCancel = vi.mocked(tauri.cancelSession);
const mockClose = vi.mocked(tauri.closeSession);
const mockSetArchived = vi.mocked(tauri.setSessionArchived);
const mockDelete = vi.mocked(tauri.deleteSession);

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
  archived = false,
): tauri.ChatSessionRecord {
  return { sessionId, createdAt: 1000, title, archived };
}

/** An empty transcript page, for the cases that only care about the CALLS. */
function emptyPage(_sessionId: string): tauri.HistoryPage {
  return { rows: [], hasMore: false, todos: null };
}

/** One stored `user` row, for the case that needs a transcript that SURVIVES a
 *  release. `hydrateRow` needs `payloadJson` to carry a string `text` or the row
 *  hydrates to nothing, so this builds a row the real reducer will accept rather
 *  than a plausible-looking fake. */
function userRow(
  sessionId: string,
  id: number,
  text: string,
): tauri.MessageRow {
  return {
    id,
    sessionId,
    kind: "user",
    messageKey: null,
    payloadJson: JSON.stringify({ text }),
    createdAt: 1000,
  };
}

/** A promise plus its resolver, so a test can hold a `loadHistory` open and
 *  observe the window while it is open.
 *
 *  A named interface as well as a helper, because a test that queues several
 *  deferreds needs to annotate a `Record` of them, and `Record<string,
 *  deferred<T>>` is a type error ("'deferred' refers to a value, but is being
 *  used as a type here") -- `tsc` catches it, `vitest` does not type-check.
 *
 *  A helper rather than a bare `let release: Fn | null = null` assigned inside the
 *  executor: TypeScript narrows that `let` back to `never` at the call site,
 *  because it cannot see the assignment through the callback, and the call then
 *  fails `tsc` with "Type 'never' has no call signatures" (which `pnpm build`
 *  catches and `vitest` does not -- it does not type-check). The definite
 *  assignment here keeps the property typed as a function. */
interface Deferred<T> {
  promise: Promise<T>;
  resolve: (v: T) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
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

  it("selecting A → B → A does NOT re-attach a second Worker onto A", async () => {
    // THE GUARD THE ACTIVE-ID CHECK CANNOT GIVE. Leaving a chat does not close
    // its Worker, so after selecting B the active id is B and selecting A passes
    // the `activeSessionId === sessionId` check above and calls
    // `chat_resume_session` a SECOND time. The engine's `attach` has no
    // already-attached check — it spawns, `send_start`s and `insert`s over the
    // map entry — so a second Worker lands on A's id and the displaced handle is
    // dropped without `send_close`, whose exit then fires `session-stalled` on
    // the session the person is looking at. So the store tracks ATTACHED ids
    // separately from the SELECTED one, and an already-attached id is only
    // switched to (no resume, no history read — the transcript is already in
    // `useSessions.messages[id]`).
    mockResume
      .mockResolvedValueOnce(makeSessionInfo("chat_a"))
      .mockResolvedValueOnce(makeSessionInfo("chat_b"));
    mockLoadHistory.mockImplementation(async (id: string) => emptyPage(id));

    await useChat.getState().resumeSession("chat_a");
    await useChat.getState().resumeSession("chat_b");
    expect(mockResume).toHaveBeenCalledTimes(2);

    // Back to A: NO third command and NO third history read.
    await useChat.getState().resumeSession("chat_a");

    expect(mockResume).toHaveBeenCalledTimes(2);
    // The two attaches are the ONLY `chat_resume_session` calls in the walk —
    // the third click is a switch, so it issued nothing.
    expect(mockResume.mock.calls).toEqual([["chat_a"], ["chat_b"]]);
    expect(mockLoadHistory).toHaveBeenCalledTimes(2);
    expect(useChat.getState().activeSessionId).toBe("chat_a");
    expect(useChat.getState().loading).toBe(false);
    expect(useChat.getState().error).toBeNull();
  });

  it("a NEVER-ATTACHED chat still resumes normally after the A → B → A walk", async () => {
    // The attached set must not become "resume is disabled once anything has
    // been attached" — walking the rail to a chat that has no Worker is the only
    // way to reach an older transcript.
    mockResume
      .mockResolvedValueOnce(makeSessionInfo("chat_a"))
      .mockResolvedValueOnce(makeSessionInfo("chat_b"))
      .mockResolvedValueOnce(makeSessionInfo("chat_c"));
    mockLoadHistory.mockImplementation(async (id: string) => emptyPage(id));

    await useChat.getState().resumeSession("chat_a");
    await useChat.getState().resumeSession("chat_b");
    await useChat.getState().resumeSession("chat_a");
    await useChat.getState().resumeSession("chat_c");

    expect(mockResume).toHaveBeenCalledTimes(3);
    expect(mockResume).toHaveBeenLastCalledWith("chat_c");
    expect(mockLoadHistory).toHaveBeenCalledTimes(3);
    expect(useChat.getState().activeSessionId).toBe("chat_c");
  });

  it("a STARTED chat is attached: New chat then re-selecting it does not re-attach", async () => {
    // `startSession` starts a Worker exactly like `resumeSession` does, so the
    // id it mints is attached too. "New chat" clears `activeSessionId` and must
    // NOT forget it — going back to that chat would otherwise be the one path
    // that double-attaches a Worker onto a session nobody closed.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_started"));
    mockList.mockResolvedValueOnce([makeRecord("chat_started")]);

    await useChat.getState().startSession();
    expect(useChat.getState().attachedSessionIds).toContain("chat_started");

    // "New chat" (what `ChatSidebar`'s button writes).
    useChat.setState({ activeSessionId: null });

    await useChat.getState().resumeSession("chat_started");

    expect(mockResume).not.toHaveBeenCalled();
    expect(mockLoadHistory).not.toHaveBeenCalled();
    expect(useChat.getState().activeSessionId).toBe("chat_started");
  });

  it("a STALLED chat is re-resumed: the attached registry must not block recovery", async () => {
    // THE COST OF THE GUARD, and the reason it cannot be a plain set-membership
    // test. Before the registry existed, a chat whose Worker CRASHED was
    // recovered by clicking it again — that second `chat_resume_session` was the
    // accidental respawn. Making the registry append-only without this escape
    // would turn every Chat Worker crash into a permanently dead chat: the
    // transcript stays readable, but nothing can ever run on that id again, and
    // the Chat surface mounts no `SessionStalledBanner` and has no Resume button
    // to offer the person instead.
    //
    // So "attached" means "attached AND STILL ALIVE", and liveness is read from
    // `useSessions.stalled` — the map `App`'s `session-stalled` listener fills by
    // id (ADR 0025). A Chat id is in none of the three SESSION lists by design,
    // but `stalled` is keyed by id alone, so it answers for tenant sessions too.
    mockResume
      .mockResolvedValueOnce(makeSessionInfo("chat_a"))
      .mockResolvedValueOnce(makeSessionInfo("chat_b"))
      .mockResolvedValueOnce(makeSessionInfo("chat_a"));
    mockLoadHistory.mockImplementation(async (id: string) => emptyPage(id));

    await useChat.getState().resumeSession("chat_a");
    await useChat.getState().resumeSession("chat_b");
    // A's Worker dies while the person is looking at B.
    useSessions.getState().markStalled("chat_a", 1_700_000_000_000, null);

    await useChat.getState().resumeSession("chat_a");

    // THE RESPAWN HAPPENS: a third command, for A.
    expect(mockResume).toHaveBeenCalledTimes(3);
    expect(mockResume.mock.calls[2]).toEqual(["chat_a"]);
    expect(useChat.getState().activeSessionId).toBe("chat_a");
    expect(useChat.getState().error).toBeNull();
    // AND the stall is cleared by the resume that fixed it, exactly the way
    // `sessions.ts`'s own `resumeSession` clears it — otherwise the flag would
    // stay set, every later click would re-resume, and this escape hatch would
    // re-open the double-attach hole it exists to avoid.
    expect(useSessions.getState().stalled["chat_a"]).toBeUndefined();

    // And the recovered chat is attached again, so the NEXT click is a switch.
    await useChat.getState().resumeSession("chat_b");
    await useChat.getState().resumeSession("chat_a");
    expect(mockResume).toHaveBeenCalledTimes(3);
  });

  it("re-reads a missing live transcript on switch WITHOUT a second attach (defensive fallback)", async () => {
    // Live Chat sessions are pinned against `releaseUnseenTranscripts` (tested in
    // `transcriptPins.test.ts`), so normal Space navigation never drops
    // `useSessions.messages[id]`. This case pins the defensive fallback in
    // `resumeSession`: if an attached chat's live slice is ever absent with no
    // cached `resumedHistory` page and a settled `stopReason`, switching back
    // re-reads from SQLite WITHOUT re-attaching a second Worker.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_started"));
    mockList.mockResolvedValueOnce([makeRecord("chat_started")]);
    mockLoadHistory.mockResolvedValueOnce({
      rows: [userRow("chat_started", 1, "the first prompt")],
      hasMore: false,
      todos: null,
    });

    await useChat.getState().startSession();
    expect(useChat.getState().attachedSessionIds).toContain("chat_started");

    // Record a settled turn, then simulate a missing live slice.
    useSessions.setState((st) => ({
      messages: {
        ...st.messages,
        chat_started: [{ kind: "user", text: "the first prompt", at: 1000 }],
      },
    }));
    useSessions.getState().turnCompleted("chat_started", "end_turn");
    expect(useChat.getState().resumedHistory["chat_started"]).toBeUndefined();

    // First prove real eviction does NOT wipe a live Chat session.
    releaseUnseenTranscripts("some_coding_session");
    expect(useSessions.getState().messages["chat_started"]).toHaveLength(1);

    // Now clear the live slice directly to exercise the defensive re-read path.
    useSessions.setState((st) => {
      const { chat_started: _dropped, ...rest } = st.messages;
      return { messages: rest };
    });

    // "New chat", then click the row again.
    useChat.setState({ activeSessionId: null });
    await useChat.getState().resumeSession("chat_started");

    // THE TRANSCRIPT COMES BACK, and it comes back WITHOUT a Worker: `loadHistory`
    // is the only command, `chatResumeSession` is never called, so nothing can
    // `attach` a second Worker onto a live session.
    expect(mockResume).not.toHaveBeenCalled();
    expect(mockLoadHistory).toHaveBeenCalledTimes(1);
    expect(mockLoadHistory).toHaveBeenCalledWith("chat_started");
    const page = useChat.getState().resumedHistory["chat_started"];
    expect(page).toBeDefined();
    expect(page?.some((m) => m.kind === "user")).toBe(true);
    expect(useChat.getState().activeSessionId).toBe("chat_started");
    expect(useChat.getState().error).toBeNull();
  });

  it("does NOT re-read a transcript that is still there (no round trip per click)", async () => {
    // The other half of the boundary, and the reason the condition is "is the
    // DURABLE PAGE missing" rather than "is the live arm missing". A chat nobody
    // has prompted yet has no live arm as an ordinary thing, so re-reading on a
    // missing live arm alone would put a `load_history` round trip on every click
    // of an idle rail row.
    mockResume
      .mockResolvedValueOnce(makeSessionInfo("chat_a"))
      .mockResolvedValueOnce(makeSessionInfo("chat_b"));
    mockLoadHistory.mockImplementation(async (id: string) => emptyPage(id));

    await useChat.getState().resumeSession("chat_a");
    await useChat.getState().resumeSession("chat_b");
    // A's live arm is absent (nothing was ever sent) but its resumed PAGE is here.
    expect(useChat.getState().resumedHistory["chat_a"]).toBeDefined();

    await useChat.getState().resumeSession("chat_a");

    // Two resumes, two history reads -- the switch added NEITHER.
    expect(mockResume).toHaveBeenCalledTimes(2);
    expect(mockLoadHistory).toHaveBeenCalledTimes(2);
    expect(useChat.getState().activeSessionId).toBe("chat_a");
  });

  it("captures the tenant's workspace dir from BOTH entry points", async () => {
    // `App` mounts ONE `SpaceCwdProvider` around the whole content ternary, fed
    // from the selected CODING session, and the transcript components reused here
    // read that context to resolve a relative path. So Chat has to carry its own
    // base, and it reads it from the tenant's own `SessionInfo.cwd` -- the
    // frontend never passes a cwd to these commands, so this is the only place the
    // real spelling is available.
    expect(useChat.getState().workspaceDir).toBeNull();

    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_a"));
    mockList.mockResolvedValueOnce([]);
    await useChat.getState().startSession();
    expect(useChat.getState().workspaceDir).toBe("/app-data/chat-workspace");

    // The resume arm too: either can be the first call this mount makes, and a
    // rail-first session would otherwise leave the base null for the whole visit.
    resetStores();
    mockResume.mockResolvedValueOnce(makeSessionInfo("chat_b"));
    mockLoadHistory.mockImplementation(async (id: string) => emptyPage(id));
    await useChat.getState().resumeSession("chat_b");
    expect(useChat.getState().workspaceDir).toBe("/app-data/chat-workspace");
  });

  it("selects the chat BEFORE the eviction re-read, so no send targets the old chat", async () => {
    // THE FIRST OF THE TWO HAZARDS IN THE ROUND TRIP. The selection must land
    // BEFORE the `load_history` await, so a prompt fired mid-read -- a slow disk,
    // a busy Worker -- goes to the chat the person clicked and not to the one they
    // just left. `loading` is the composer's lock across the same window.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_w"));
    mockList.mockResolvedValueOnce([]);
    await useChat.getState().startSession();
    useSessions.setState((st) => ({
      messages: { ...st.messages, chat_w: [{ kind: "user", text: "hi", at: 1 }] },
    }));
    useSessions.getState().turnCompleted("chat_w", "end_turn");
    useSessions.setState((st) => {
      const { chat_w: _dropped, ...rest } = st.messages;
      return { messages: rest };
    });
    useChat.setState({ activeSessionId: null });

    // A `loadHistory` we control the timing of, so the window is observable.
    const page = deferred<tauri.HistoryPage>();
    mockLoadHistory.mockImplementationOnce(() => page.promise);

    const inFlight = useChat.getState().resumeSession("chat_w");
    // Mid-flight: the selection has ALREADY moved, and the composer is locked.
    expect(useChat.getState().activeSessionId).toBe("chat_w");
    expect(useChat.getState().loading).toBe(true);

    page.resolve({ rows: [], hasMore: false, todos: null });
    await inFlight;

    // And the lock is released on the SUCCESS arm -- the arm a `catch`-only reset
    // would have missed, leaving the composer locked on a chat that is now usable.
    expect(useChat.getState().loading).toBe(false);
    expect(useChat.getState().activeSessionId).toBe("chat_w");
  });

  it("an older re-read cannot undo a newer rail click", async () => {
    // THE SECOND HAZARD, and the one that points the OTHER way. Chat A needs the
    // eviction re-read; while that round trip is open the person clicks chat B,
    // which is a plain switch and lands at once. If A's response then writes
    // `activeSessionId` unconditionally, A reappears under a person who selected B,
    // and their next prompt goes to the wrong conversation.
    //
    // Selecting before the read is what closes it -- and note the shape of the
    // remaining late write: it is `resumedHistory[sessionId]`, keyed by the id it
    // fetched, so the late page is still CORRECT DATA for its own key and the two
    // reads commute. That is why the assertion below is "B is still selected" and
    // NOT "A's page was thrown away".
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_a"));
    mockList.mockResolvedValueOnce([]);
    await useChat.getState().startSession();
    useSessions.setState((st) => ({
      messages: { ...st.messages, chat_a: [{ kind: "user", text: "a", at: 1 }] },
    }));
    useSessions.getState().turnCompleted("chat_a", "end_turn");

    // Chat B comes from the rail, so it keeps a DURABLE page in `resumedHistory`
    // and therefore never needs the re-read: its switch is synchronous.
    mockResume.mockResolvedValueOnce(makeSessionInfo("chat_b"));
    mockLoadHistory.mockImplementationOnce((id: string) =>
      Promise.resolve({
        rows: [userRow(id, 1, "the older page")],
        hasMore: false,
        todos: null,
      }),
    );
    await useChat.getState().resumeSession("chat_b");
    expect(useChat.getState().resumedHistory.chat_b).toBeDefined();

    // Simulate missing live arms to test the defensive re-read race; B's durable
    // page survives and A needs the re-read.
    useSessions.setState({ messages: {} });
    useChat.setState({ activeSessionId: null });

    // A's read is held open; B's click happens inside that window.
    const pageA = deferred<tauri.HistoryPage>();
    let loadCalls = 0;
    mockLoadHistory.mockImplementation((id: string) => {
      loadCalls += 1;
      return id === "chat_a"
        ? pageA.promise
        : Promise.resolve(emptyPage(id));
    });

    const readingA = useChat.getState().resumeSession("chat_a");
    expect(useChat.getState().activeSessionId).toBe("chat_a");

    const switchingB = useChat.getState().resumeSession("chat_b");
    await switchingB;
    // B is on screen while A's read is still in flight.
    expect(useChat.getState().activeSessionId).toBe("chat_b");

    pageA.resolve({
      rows: [userRow("chat_a", 9, "the late page")],
      hasMore: false,
      todos: null,
    });
    await readingA;

    // THE PIN: the late response must not steal the selection back.
    expect(useChat.getState().activeSessionId).toBe("chat_b");
    // And its page is still cached, because it is keyed by its own id.
    expect(useChat.getState().resumedHistory.chat_a).toBeDefined();
    // Only A needed a read; B's durable page meant no round trip for it.
    expect(loadCalls).toBe(1);
  });

  it("two cold rail clicks: the LAST click wins, not the last to resolve", async () => {
    // THE SAME DEFECT AS THE EVICTION RE-READ, ON THE PATH EVERY OLDER CHAT TAKES.
    // A cold rail click re-attaches: `chat_resume_session` spawns a Worker and
    // THEN `load_history` runs, and `activeSessionId` is written only after both.
    // Two clicks therefore race, and the winner is whichever Worker spawns FASTER
    // -- so clicking A and then B can land on A.
    //
    // A is the slow one here, which is the case that loses: B is what the person
    // asked for last, and A is the stale request.
    mockList.mockResolvedValueOnce([]);
    const slowA = deferred<tauri.SessionInfo>();
    const fastB = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation((id: string) =>
      id === "chat_a" ? slowA.promise : fastB.promise,
    );
    const pages: Record<string, Deferred<tauri.HistoryPage>> = {
      chat_a: deferred<tauri.HistoryPage>(),
      chat_b: deferred<tauri.HistoryPage>(),
    };
    mockLoadHistory.mockImplementation((id: string) => pages[id].promise);

    const readingA = useChat.getState().resumeSession("chat_a");
    const readingB = useChat.getState().resumeSession("chat_b");

    // B finishes FIRST (its Worker spawned fast), A second.
    fastB.resolve(makeSessionInfo("chat_b"));
    pages.chat_b.resolve({ rows: [], hasMore: false, todos: null });
    await readingB;
    expect(useChat.getState().activeSessionId).toBe("chat_b");

    slowA.resolve(makeSessionInfo("chat_a"));
    pages.chat_a.resolve({ rows: [], hasMore: false, todos: null });
    await readingA;

    // THE PIN: the older request must not steal the selection back.
    expect(useChat.getState().activeSessionId).toBe("chat_b");
    // But BOTH chats are genuinely attached -- two Workers really do exist now --
    // and both pages are real data for their own keys, so neither is thrown away.
    expect(useChat.getState().attachedSessionIds).toEqual(
      expect.arrayContaining(["chat_a", "chat_b"]),
    );
    expect(useChat.getState().resumedHistory.chat_a).toBeDefined();
    expect(useChat.getState().resumedHistory.chat_b).toBeDefined();
  });

  it("stays loading until EVERY overlapping resume settles", async () => {
    // `loading` is one boolean for the whole tenant, so the first caller to
    // settle must not unlock the composer while a second resume is still
    // spawning. An early unlock lets a prompt through into a chat whose Worker
    // is not up yet -- and when the selection has also not landed, that prompt
    // mints a brand-new chat instead of resuming the one that was clicked.
    mockList.mockResolvedValueOnce([]);
    const slowA = deferred<tauri.SessionInfo>();
    const fastB = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation((id: string) =>
      id === "chat_a" ? slowA.promise : fastB.promise,
    );
    const pages: Record<string, Deferred<tauri.HistoryPage>> = {
      chat_a: deferred<tauri.HistoryPage>(),
      chat_b: deferred<tauri.HistoryPage>(),
    };
    mockLoadHistory.mockImplementation((id: string) => pages[id].promise);

    const readingA = useChat.getState().resumeSession("chat_a");
    const readingB = useChat.getState().resumeSession("chat_b");

    fastB.resolve(makeSessionInfo("chat_b"));
    pages.chat_b.resolve({ rows: [], hasMore: false, todos: null });
    await readingB;
    // A is still spawning, so the composer stays locked.
    expect(useChat.getState().loading).toBe(true);

    slowA.resolve(makeSessionInfo("chat_a"));
    pages.chat_a.resolve({ rows: [], hasMore: false, todos: null });
    await readingA;
    expect(useChat.getState().loading).toBe(false);
  });

  it("rolls the selection back when the resume fails", async () => {
    // THE COST OF CLAIMING THE SELECTION UP FRONT. The id now moves BEFORE
    // `chat_resume_session` runs, so a rejected resume would otherwise leave the
    // transcript pane showing a chat whose Worker never started -- and a prompt
    // typed into it would go to a dead id. Roll it back to whatever was selected
    // before the click.
    useChat.setState({ activeSessionId: "chat_home" });
    mockResume.mockRejectedValueOnce({ kind: "command", message: "spawn failed" });

    await useChat.getState().resumeSession("chat_gone");

    expect(useChat.getState().activeSessionId).toBe("chat_home");
    expect(useChat.getState().error).toContain("spawn failed");
    // The composer must not stay locked on the failed attempt either.
    expect(useChat.getState().loading).toBe(false);
  });

  it("does NOT roll back over a newer click when an older resume fails", async () => {
    // THE TOKEN'S ONLY JOB. A's resume fails after B has been clicked and has
    // settled. Rolling A's failure back to `previousSessionId` would put the
    // selection back to before A -- silently undoing the B the person chose. So
    // the rollback is conditional on still owning the newest token.
    mockList.mockResolvedValueOnce([]);
    const slowA = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation((id: string) =>
      id === "chat_a"
        ? slowA.promise.then(() => {
            throw { kind: "command", message: "A exploded late" };
          })
        : Promise.resolve(makeSessionInfo(id)),
    );
    mockLoadHistory.mockImplementation((id: string) =>
      Promise.resolve(emptyPage(id)),
    );

    const failingA = useChat.getState().resumeSession("chat_a");
    expect(useChat.getState().activeSessionId).toBe("chat_a");

    // B is clicked while A is in flight, and B is healthy.
    await useChat.getState().resumeSession("chat_b");
    expect(useChat.getState().activeSessionId).toBe("chat_b");

    slowA.resolve(makeSessionInfo("chat_a"));
    await failingA;

    // A failed, but its rollback must not undo B.
    expect(useChat.getState().activeSessionId).toBe("chat_b");
    expect(useChat.getState().error).toContain("A exploded late");
    expect(useChat.getState().loading).toBe(false);
  });

  it("a failed resume never rolls the selection back onto a DEAD chat", async () => {
    // THE ROLLBACK'S TARGET. `previousSessionId` is read from `activeSessionId`,
    // and a click WRITES that field before its own resume resolves — so when A is
    // clicked and then B is clicked, B's rollback target is A: the id a PREVIOUS
    // click claimed, whose resume may itself be about to fail. Here both fail.
    // Restoring A would leave the composer pointed at a chat with no Worker, and
    // worse, the `activeSessionId === sessionId` early return in `resumeSession`
    // would then make A impossible to re-open — the person is stuck on a dead chat.
    //
    // So the rollback needs a usable target, and `null` is the usable answer: the
    // surface renders its no-session state, the composer mints a fresh chat on the
    // first prompt, and A — no longer selected — can be clicked again.
    mockList.mockResolvedValue([]);
    const slowA = deferred<tauri.SessionInfo>();
    const slowB = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation((id: string) =>
      id === "chat_a"
        ? slowA.promise.then(() => {
            throw { kind: "command", message: "A would not spawn" };
          })
        : slowB.promise.then(() => {
            throw { kind: "command", message: "B would not spawn" };
          }),
    );
    mockLoadHistory.mockImplementation((id: string) =>
      Promise.resolve(emptyPage(id)),
    );

    const failingA = useChat.getState().resumeSession("chat_a");
    const failingB = useChat.getState().resumeSession("chat_b");
    // B claimed the selection, and B's rollback target is therefore A.
    expect(useChat.getState().activeSessionId).toBe("chat_b");

    // A fails first. Its own rollback is suppressed by the token (B is newer), so
    // the selection is still B — but A is now KNOWN DEAD.
    slowA.resolve(makeSessionInfo("chat_a"));
    await failingA;
    expect(useChat.getState().activeSessionId).toBe("chat_b");

    // Then B fails, and its rollback target — A — is that dead chat.
    slowB.resolve(makeSessionInfo("chat_b"));
    await failingB;

    // THE PIN: not `chat_a`. A has no Worker, so it is not a selection.
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().error).toContain("B would not spawn");
    expect(useChat.getState().loading).toBe(false);

    // AND A is still reachable. With the rollback aimed at A, this second click
    // hits the `activeSessionId === sessionId` early return and issues no resume
    // at all — the dead chat cannot even be reopened to try again.
    mockResume.mockImplementation((id: string) =>
      Promise.resolve(makeSessionInfo(id)),
    );
    await useChat.getState().resumeSession("chat_a");
    expect(mockResume).toHaveBeenLastCalledWith("chat_a");
    expect(useChat.getState().activeSessionId).toBe("chat_a");
  });

  it("a failed resume does not resurrect the chat New chat dismissed", async () => {
    // THE ROLLBACK'S AUTHORITY. `New chat` clears `activeSessionId`, and that is
    // a NEWER selection event than the resume still in flight — but clearing the
    // field by hand leaves the resume's token newest, so the failed resume still
    // believes it owns the selection and restores the chat the person just
    // dismissed. The next message then goes to the old conversation instead of
    // starting a new one. `clearActiveSession` is the verb that says "this
    // selection supersedes anything in flight", and it says it by bumping the
    // token.
    mockList.mockResolvedValue([]);
    const spawn = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation(() =>
      spawn.promise.then(() => {
        throw { kind: "command", message: "worker would not spawn" };
      }),
    );
    mockLoadHistory.mockImplementation((id: string) =>
      Promise.resolve(emptyPage(id)),
    );

    // The person was on a chat, then clicked a cold rail row.
    useChat.setState({ activeSessionId: "chat_home" });
    const failing = useChat.getState().resumeSession("chat_cold");
    expect(useChat.getState().activeSessionId).toBe("chat_cold");

    // `New chat` while that resume is in flight.
    useChat.getState().clearActiveSession();
    expect(useChat.getState().activeSessionId).toBeNull();

    spawn.resolve(makeSessionInfo("chat_cold"));
    await failing;

    // THE PIN: the dismissed chat stays dismissed — the surface stays on its
    // no-session state, which is what the person asked for.
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().error).toContain("worker would not spawn");
    expect(useChat.getState().loading).toBe(false);
  });

  it("a chat whose resume failed becomes a valid rollback target again once it resumes", async () => {
    // THE RELEASE ARM of `failedResumeIds`. A failed attempt blacklists an id as a
    // rollback target, and a LATER resume that spawns its Worker has to lift that
    // blacklist — otherwise the set only ever grows (it is closure state
    // `resetStores()` cannot clear, so a one-way set would leak across a whole test
    // file) and a chat that is demonstrably alive again is refused as a target
    // forever, silently degrading every rollback to `null`.
    mockList.mockResolvedValue([]);
    mockLoadHistory.mockImplementation((id: string) =>
      Promise.resolve(emptyPage(id)),
    );

    // First attempt at A fails: A is now known-dead.
    mockResume.mockRejectedValueOnce({ kind: "command", message: "A down" });
    await useChat.getState().resumeSession("chat_a");
    expect(useChat.getState().activeSessionId).toBeNull();

    // A retry of A succeeds: A has a Worker again, so it is usable.
    mockResume.mockResolvedValueOnce(makeSessionInfo("chat_a"));
    await useChat.getState().resumeSession("chat_a");
    expect(useChat.getState().activeSessionId).toBe("chat_a");

    // Now a cold click on B, whose resume fails. B's rollback target is A — and A
    // is ALIVE this time, so the rollback must land on it rather than on `null`.
    mockResume.mockRejectedValueOnce({ kind: "command", message: "B down" });
    await useChat.getState().resumeSession("chat_b");

    expect(useChat.getState().activeSessionId).toBe("chat_a");
    expect(useChat.getState().loading).toBe(false);
  });

  it("clearActiveSession clears the selection WITHOUT forgetting the attached registry", async () => {
    // The verb's own contract, stated where the verb lives. It clears the
    // SELECTION and takes the in-flight rollbacks' authority (the token bump); it
    // does NOT touch `attachedSessionIds`, because leaving a chat does not close
    // its Worker and a later click back into it must still be refused (the
    // double-attach the registry exists to prevent).
    useChat.setState({
      activeSessionId: "chat_live",
      attachedSessionIds: ["chat_live"],
    });

    useChat.getState().clearActiveSession();

    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().attachedSessionIds).toEqual(["chat_live"]);
  });

  it("a failed resume does not undo the fresh chat startSession selected", async () => {
    // THE SAME AUTHORITY HOLE, ON THE OTHER WRITER OF `activeSessionId`.
    // `startSession` selects a brand-new chat, and a selection made AFTER a resume
    // was clicked is the newer fact — so it must invalidate that resume's rollback
    // exactly the way a rail click does (`resumeSession` bumps the token on entry;
    // `clearActiveSession` bumps it too). Without the bump in `startSession`, a
    // resume that fails afterwards writes `previousSessionId` over the fresh chat
    // and the person is off the chat they are typing into.
    mockList.mockResolvedValue([]);
    const spawn = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation(() =>
      spawn.promise.then(() => {
        throw { kind: "command", message: "no Worker for the old chat" };
      }),
    );
    mockLoadHistory.mockImplementation((id: string) =>
      Promise.resolve(emptyPage(id)),
    );
    mockStart.mockResolvedValue(makeSessionInfo("chat_fresh"));

    const failing = useChat.getState().resumeSession("chat_cold");
    expect(useChat.getState().activeSessionId).toBe("chat_cold");

    await useChat.getState().startSession();
    expect(useChat.getState().activeSessionId).toBe("chat_fresh");

    spawn.resolve(makeSessionInfo("chat_cold"));
    await failing;

    // THE PIN: the fresh chat survives the older resume's failure.
    expect(useChat.getState().activeSessionId).toBe("chat_fresh");
  });

  it("a double-click on a cold rail row spawns ONE Worker", async () => {
    // THE GUARD THAT THE UP-FRONT CLAIM ADDS. Both anti-double-attach guards read
    // state that the cold path writes only at the END: `activeSessionId` and
    // `attachedSessionIds`. So while a slow `chat_resume_session` was in flight, a
    // second click saw NEITHER and re-entered the cold path -- a second `attach`
    // on a live id, the exact defect the registry exists to close, reachable by
    // double-clicking a rail row. Claiming the selection first makes the second
    // click hit the `activeSessionId === sessionId` early return.
    mockList.mockResolvedValueOnce([]);
    const spawn = deferred<tauri.SessionInfo>();
    mockResume.mockImplementation(() => spawn.promise);
    mockLoadHistory.mockImplementation((id: string) =>
      Promise.resolve(emptyPage(id)),
    );

    const first = useChat.getState().resumeSession("chat_cold");
    const second = useChat.getState().resumeSession("chat_cold");
    await second;
    spawn.resolve(makeSessionInfo("chat_cold"));
    await first;

    expect(mockResume).toHaveBeenCalledTimes(1);
    expect(useChat.getState().attachedSessionIds).toEqual(["chat_cold"]);
  });

  it("two prompts fired before the start resolves share ONE new chat", async () => {
    // THE OVERLAP THAT SPLIT A TRANSCRIPT. `sendPrompt` starts a session when
    // `activeSessionId` is still null, and the FIRST start is still in flight
    // while the second send runs — so a naive read of the field mints a SECOND
    // Chat and the two messages land in two different sessions (one half of the
    // conversation on each). The composer's `loading` lock is the front door;
    // this is the store's own guarantee underneath it, because a store action is
    // callable from anywhere.
    const starts: Array<(info: tauri.SessionInfo) => void> = [];
    mockStart.mockImplementation(
      () =>
        new Promise<tauri.SessionInfo>((resolve) => {
          starts.push(resolve);
        }),
    );
    mockList.mockResolvedValue([]);
    mockSendPrompt.mockResolvedValue("end_turn");

    const first = useChat.getState().sendPrompt("first");
    const second = useChat.getState().sendPrompt("second");

    // Exactly ONE start was ever attempted, and it is still in flight.
    expect(starts).toHaveLength(1);
    starts[0]!(makeSessionInfo("chat_shared"));
    await Promise.all([first, second]);

    expect(mockStart).toHaveBeenCalledTimes(1);
    expect(useChat.getState().activeSessionId).toBe("chat_shared");
    expect(mockSendPrompt).toHaveBeenCalledTimes(2);
    expect(mockSendPrompt).toHaveBeenNthCalledWith(1, "chat_shared", "first");
    expect(mockSendPrompt).toHaveBeenNthCalledWith(2, "chat_shared", "second");
    // Both lines in ONE transcript — no second session, no split half.
    expect(useSessions.getState().messages["chat_shared"]).toHaveLength(2);
  });

  it("a failed shared start is not cached: the next prompt tries again", async () => {
    // The in-flight promise is SHARED, so a rejected one must be dropped when it
    // settles — a permanently cached failure would leave the composer firing a
    // dead promise forever and the person could never start a chat again without
    // remounting the app.
    mockStart.mockRejectedValueOnce({ kind: "command", message: "no models configured" });
    await useChat.getState().sendPrompt("try one");
    expect(useChat.getState().activeSessionId).toBeNull();

    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_second_try"));
    mockList.mockResolvedValueOnce([]);
    mockSendPrompt.mockResolvedValueOnce("end_turn");
    await useChat.getState().sendPrompt("try two");

    expect(mockStart).toHaveBeenCalledTimes(2);
    expect(mockSendPrompt).toHaveBeenCalledWith("chat_second_try", "try two");
  });

  it("re-reads the session list when the turn settles, so the rail shows the title", async () => {
    // `startSession` refreshes the list BEFORE any prompt exists, so the row it
    // paints has no title yet — and `session-titled` afterwards updates only
    // `useSessions`' three lists, which deliberately exclude Chat ids (ADR 0135
    // D5). The rail would therefore read "Untitled" until the surface remounted.
    // The cheap honest fix is a re-read at the settle: the title is generated off
    // the FIRST prompt, so by the time the turn settles it exists in the database
    // `chat_list_sessions` LEFT JOINs.
    mockStart.mockResolvedValueOnce(makeSessionInfo("chat_titled"));
    // NOT `mockResolvedValueOnce`: the start's refresh AND the settle's refresh
    // both read the list, and the pin below is exactly that second read.
    mockList.mockResolvedValue([makeRecord("chat_titled", "Explain CAP theorem")]);
    mockSendPrompt.mockResolvedValueOnce("end_turn");

    await useChat.getState().sendPrompt("Explain CAP theorem");
    await vi.waitFor(() => {
      expect(useSessions.getState().inTurn["chat_titled"]).toBe(false);
    });

    // Once from `startSession`, once more now the turn settled.
    expect(mockList).toHaveBeenCalledTimes(2);
    expect(useChat.getState().sessions[0]?.title).toBe("Explain CAP theorem");
  });

  it("does NOT re-read the list after a FAILED settle (a refresh would clear the error line)", async () => {
    // `loadSessions` clears `error` on success — that is its contract. Running it
    // after a failed send would therefore erase the sentence the person needs to
    // read, so the settle refresh rides the SUCCESS arm only.
    useChat.setState({ activeSessionId: "chat_live" });
    mockSendPrompt.mockRejectedValueOnce({
      kind: "command",
      message: "session is closed",
    });

    await useChat.getState().sendPrompt("still there?");
    await vi.waitFor(() => {
      expect(useSessions.getState().inTurn["chat_live"]).toBe(false);
    });

    expect(mockList).not.toHaveBeenCalled();
    expect(useChat.getState().error).toContain("session is closed");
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

  it("cancelTurn cancels the ACTIVE chat's in-flight turn", async () => {
    // The Chat surface has no Escape handler — `ChatStream`, which owns that key,
    // is not mounted in Chat mode — so the composer's Stop button is the ONLY way
    // to interrupt a long answer. It goes through the store so the id it cancels
    // is the store's own `activeSessionId` and not a value a component happens to
    // have rendered.
    useChat.setState({ activeSessionId: "chat_live" });

    await useChat.getState().cancelTurn();

    // One argument, the session id: `cancel_session` resolves the agent's open
    // prompt with `stopReason: "cancelled"` and KEEPS the Worker, so the chat
    // stays promptable — which is why this is `cancelSession` and not
    // `closeSession`.
    expect(mockCancel).toHaveBeenCalledTimes(1);
    expect(mockCancel).toHaveBeenCalledWith("chat_live");
    expect(useChat.getState().error).toBeNull();
  });

  it("cancelTurn with no active chat issues no IPC", async () => {
    // The no-session frame renders no Stop button, so this is the defensive half:
    // `cancel_session` with no id would be a command against nothing.
    await useChat.getState().cancelTurn();

    expect(mockCancel).not.toHaveBeenCalled();
    expect(useChat.getState().error).toBeNull();
  });

  it("a failed cancelTurn lands in error and does not throw", async () => {
    // The click is `void`-ed by the button's handler, so a rejection here would be
    // an unhandled rejection rather than anything the person could read.
    useChat.setState({ activeSessionId: "chat_live" });
    mockCancel.mockRejectedValueOnce({
      kind: "command",
      message: "no turn in flight",
    });

    await expect(useChat.getState().cancelTurn()).resolves.toBeUndefined();
    expect(useChat.getState().error).toContain("no turn in flight");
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
      attachedSessionIds: ["chat_dirty"],
      sessions: [makeRecord("chat_dirty", "Dirty")],
      resumedHistory: { chat_dirty: [{ kind: "user", text: "x", at: 1 }] },
      loading: true,
      error: "dirty",
    });

    resetStores();

    expect(useChat.getState()).toEqual(useChat.getInitialState());
    expect(useChat.getState().activeSessionId).toBeNull();
    // The attached registry is a data field like any other, so `resetStores()`
    // has to blank it too — a `[]` left over from another file would make a
    // later file's `resumeSession` skip its resume and read as a broken test.
    expect(useChat.getState().attachedSessionIds).toEqual([]);
    expect(useChat.getState().sessions).toEqual([]);
    expect(useChat.getState().resumedHistory).toEqual({});
    expect(useChat.getState().loading).toBe(false);
    expect(useChat.getState().error).toBeNull();
  });

  it("hydrates configOptions, contextUsage, costUsd, and todos on start and resume without leaking into Spaces lists", async () => {
    const modelOption: tauri.SessionConfigOption = {
      id: "model",
      name: "Model",
      category: "model",
      type: "select",
      currentValue: "anthropic/claude-sonnet-4",
      options: [{ value: "anthropic/claude-sonnet-4", name: "Claude Sonnet 4" }],
    };
    mockStart.mockResolvedValueOnce({
      ...makeSessionInfo("chat_meta"),
      configOptions: [modelOption],
      contextUsage: { used: 1000, window: 10000 },
      costUsd: 0.02,
    });
    mockList.mockResolvedValueOnce([]);

    await useChat.getState().startSession();

    expect(useSessions.getState().configOptions["chat_meta"]).toEqual([modelOption]);
    expect(useSessions.getState().contextUsage["chat_meta"]).toEqual({
      used: 1000,
      window: 10000,
    });
    expect(
      (useInteractive.getState().cost["chat_meta"] as CostUpdatePayload | undefined)
        ?.costUsd,
    ).toBe(0.02);
    // Tenant isolation intact: Chat id is never added to Spaces lists.
    expect(useSessions.getState().sessions).toEqual([]);

    mockResume.mockResolvedValueOnce({
      ...makeSessionInfo("chat_resumed"),
      configOptions: [modelOption],
      contextUsage: { used: 2500, window: 10000 },
      costUsd: 0.05,
    });
    mockLoadHistory.mockResolvedValueOnce({
      rows: [],
      hasMore: false,
      todos: [{ id: "t1", content: "Check weather", status: "in_progress" }],
    });

    await useChat.getState().resumeSession("chat_resumed");

    expect(useSessions.getState().configOptions["chat_resumed"]).toEqual([
      modelOption,
    ]);
    expect(useSessions.getState().contextUsage["chat_resumed"]).toEqual({
      used: 2500,
      window: 10000,
    });
    expect(
      (
        useInteractive.getState().cost["chat_resumed"] as
          | CostUpdatePayload
          | undefined
      )?.costUsd,
    ).toBe(0.05);
    expect(useInteractive.getState().todos["chat_resumed"]).toEqual([
      { id: "t1", content: "Check weather", status: "in_progress" },
    ]);
  });

  it("archiveSession flags the record, clears active selection, and closes an attached worker", async () => {
    mockSetArchived.mockResolvedValueOnce(true);
    mockClose.mockResolvedValueOnce(undefined);
    useChat.setState({
      activeSessionId: "chat_1",
      attachedSessionIds: ["chat_1"],
      sessions: [makeRecord("chat_1", "First"), makeRecord("chat_2", "Second")],
    });

    await useChat.getState().archiveSession("chat_1");

    expect(mockSetArchived).toHaveBeenCalledWith("chat_1", true);
    expect(mockClose).toHaveBeenCalledWith("chat_1");
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().attachedSessionIds).toEqual([]);
    expect(
      useChat.getState().sessions.find((s) => s.sessionId === "chat_1")?.archived,
    ).toBe(true);
  });

  it("archiveSession on the LAST non-archived chat opens New Session (scratchpadOpen)", async () => {
    mockSetArchived.mockResolvedValueOnce(true);
    mockClose.mockResolvedValueOnce(undefined);
    useChat.setState({
      activeSessionId: "chat_only",
      scratchpadOpen: false,
      attachedSessionIds: ["chat_only"],
      sessions: [
        makeRecord("chat_only", "Only Chat"),
        makeRecord("chat_old", "Old Archived", true),
      ],
    });

    await useChat.getState().archiveSession("chat_only");

    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().scratchpadOpen).toBe(true);
  });

  it("unarchiveSession restores an archived chat back to active list", async () => {
    mockSetArchived.mockResolvedValueOnce(true);
    useChat.setState({
      sessions: [makeRecord("chat_1", "Archived chat", true)],
    });

    await useChat.getState().unarchiveSession("chat_1");

    expect(mockSetArchived).toHaveBeenCalledWith("chat_1", false);
    expect(useChat.getState().sessions[0].archived).toBe(false);
  });

  it("deleteSession removes the chat from sessions, history, and active selection", async () => {
    mockClose.mockResolvedValueOnce(undefined);
    mockDelete.mockResolvedValueOnce(undefined);
    const retired = vi.fn();
    const unsubscribe = subscribeAcceptedExecutionDirectoryRetirement(retired);
    useChat.setState({
      activeSessionId: "chat_1",
      attachedSessionIds: ["chat_1"],
      sessions: [makeRecord("chat_1", "Doomed", true), makeRecord("chat_2", "Kept")],
      resumedHistory: { chat_1: [], chat_2: [] },
    });

    await useChat.getState().deleteSession("chat_1");

    expect(mockClose).toHaveBeenCalledWith("chat_1");
    expect(mockDelete).toHaveBeenCalledWith("chat_1");
    expect(retired).toHaveBeenCalledWith(["chat_1"]);
    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().attachedSessionIds).toEqual([]);
    expect(useChat.getState().sessions.map((s) => s.sessionId)).toEqual(["chat_2"]);
    expect("chat_1" in useChat.getState().resumedHistory).toBe(false);
    unsubscribe();
  });

  it("stopSession cancels when in turn and closes the worker when idle", async () => {
    mockCancel.mockResolvedValueOnce(undefined);
    mockClose.mockResolvedValueOnce(undefined);
    useChat.setState({
      activeSessionId: "chat_1",
      attachedSessionIds: ["chat_1"],
      sessions: [makeRecord("chat_1", "Busy")],
    });
    useSessions.setState({ inTurn: { chat_1: true } });

    await useChat.getState().stopSession("chat_1");
    expect(mockCancel).toHaveBeenCalledWith("chat_1");
    expect(mockClose).not.toHaveBeenCalled();

    useSessions.setState({ inTurn: {} });
    await useChat.getState().stopSession("chat_1");
    expect(mockClose).toHaveBeenCalledWith("chat_1");
    expect(useChat.getState().attachedSessionIds).toEqual([]);
    expect(useChat.getState().activeSessionId).toBeNull();
  });

  it("deletes a Chat Scratchpad whose cold ensure is still pending and invalidates its late history", async () => {
    const info = makeSessionInfo("chat_scratch_cold");
    const start = deferred<tauri.SessionInfo>();
    const page = deferred<tauri.HistoryPage>();
    mockEnsureScratchpad.mockReturnValueOnce(start.promise);
    mockLoadHistory.mockReturnValueOnce(page.promise);
    mockClearScratchpad.mockResolvedValue(undefined);

    const ensuring = useChat.getState().ensureScratchpadSession();
    const clearing = useChat.getState().clearScratchpad();
    start.resolve(info);
    await vi.waitFor(() => {
      expect(mockLoadHistory).toHaveBeenCalledWith("chat_scratch_cold");
    });
    page.resolve({
      rows: [userRow("chat_scratch_cold", 1, "late history")],
      hasMore: false,
      todos: null,
    });
    await Promise.all([ensuring, clearing]);

    expect(mockClearScratchpad).toHaveBeenCalledWith("chat_scratch_cold");
    expect(useChat.getState().scratchpadSession).toBeNull();
    expect(useChat.getState().resumedHistory["chat_scratch_cold"]).toBeUndefined();
    expect(useChat.getState().scratchpadClearing).toBe(false);
  });

  it("ensureScratchpadSession, promoteScratchpad, and clearScratchpad manage Chat Scratchpad lifecycle", async () => {
    mockEnsureScratchpad.mockResolvedValueOnce(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));

    const ensured = await useChat.getState().ensureScratchpadSession();
    expect(ensured?.sessionId).toBe("chat_scratch_1");
    expect(useChat.getState().scratchpadSession?.sessionId).toBe("chat_scratch_1");

    // Promote turns it into the active listed Chat and closes Scratchpad view.
    useChat.setState({ scratchpadOpen: true });
    mockPromoteScratchpad.mockResolvedValueOnce(undefined);
    mockList.mockResolvedValueOnce([makeRecord("chat_scratch_1", "Saved thought")]);

    const promotedId = await useChat.getState().promoteScratchpad();
    expect(promotedId).toBe("chat_scratch_1");
    expect(mockPromoteScratchpad).toHaveBeenCalledWith("chat_scratch_1");
    expect(useChat.getState().scratchpadOpen).toBe(false);
    expect(useChat.getState().scratchpadSession).toBeNull();
    expect(useChat.getState().activeSessionId).toBe("chat_scratch_1");
    expect(useChat.getState().attachedSessionIds).toContain("chat_scratch_1");
    expect(useChat.getState().sessions.map((s) => s.sessionId)).toEqual([
      "chat_scratch_1",
    ]);

    // Clear wipes a fresh Scratchpad session.
    mockEnsureScratchpad.mockResolvedValueOnce(makeSessionInfo("chat_scratch_2"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_2"));
    await useChat.getState().ensureScratchpadSession();
    mockClearScratchpad.mockResolvedValueOnce(undefined);

    await useChat.getState().clearScratchpad();
    expect(mockClearScratchpad).toHaveBeenCalledWith("chat_scratch_2");
    expect(useChat.getState().scratchpadSession).toBeNull();
  });

  it("a CRASHED Scratchpad Worker does not let the cached session block recovery — ensure re-attaches the SAME saved session (Greptile #271)", async () => {
    // THE CONSERVATIVE CALL. `ensureScratchpadSession` used to treat a cached
    // `scratchpadSession` as proof the Worker was alive: after a crash nothing
    // clears that field, so reopening the Scratchpad (which only calls ensure
    // when the field is EMPTY) could never recover, and a direct send (Resend)
    // kept targeting the dead Worker. The fix reads liveness the way the Chat
    // rail reads it — `useSessions.stalled`, the map `App`'s `session-stalled`
    // listener fills BY ID — and a stalled id falls through to a re-attach,
    // which is `chat_ensure_scratchpad_session`: Rust re-attaches the SAME
    // stored session id (its `scratchpad_sessions` marker survives a crash).
    // NOTE the scope of that claim: re-attaching the SAME saved session is
    // achievable for the CRASH case (the marker and the transcript row both
    // survive). The CLOSE case is deliberately NOT re-attached here — a close
    // is a deliberate act, and reviving a closed session on every reopen would
    // be the less conservative half of the same field.
    mockEnsureScratchpad.mockResolvedValue(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));
    const ensured = await useChat.getState().ensureScratchpadSession();
    expect(ensured?.sessionId).toBe("chat_scratch_1");
    expect(mockEnsureScratchpad).toHaveBeenCalledTimes(1);

    // The Worker crashes: the `session-stalled` event lands on the id.
    useSessions.getState().markStalled("chat_scratch_1", 1000, null);

    // A second ensure (reopen, or a direct send) must NOT return the cached
    // session as proof of life — it re-attaches through the backend instead.
    mockEnsureScratchpad.mockResolvedValueOnce(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));
    const reattached = await useChat.getState().ensureScratchpadSession();
    expect(mockEnsureScratchpad).toHaveBeenCalledTimes(2);
    expect(reattached?.sessionId).toBe("chat_scratch_1");
    // And the successful re-attach clears the stall flag, exactly like the
    // Chat rail's resume does — otherwise every later click re-attaches.
    expect(useSessions.getState().stalled["chat_scratch_1"]).toBeUndefined();
  });

  it("a CACHED-BUT-STALLLED Scratchpad session re-attaches on a direct send, not the Resend into the dead Worker (Greptile #271)", async () => {
    // THE RESIDUAL HALF OF THE SAME GAP. `ensureScratchpadSession` learned to
    // read liveness from `useSessions.stalled`, but the two DIRECT callers
    // (`sendScratchpadPrompt`, `setScratchpadConfigOption`) still consulted the
    // cache only when it was EMPTY — `if (!info)`. So the case the round-1 fix
    // existed for survives one layer up: a crash lands `session-stalled` on the
    // cached id, the cache is non-null, and the direct send short-circuits past
    // the re-attach and pushes the prompt into the dead Worker. Liveness is
    // therefore consulted the SAME way here as it is in ensure — a stalled id
    // falls through to `chat_ensure_scratchpad_session`, which re-attaches the
    // SAME stored session.
    mockEnsureScratchpad.mockResolvedValue(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));
    const ensured = await useChat.getState().ensureScratchpadSession();
    expect(ensured?.sessionId).toBe("chat_scratch_1");
    expect(mockEnsureScratchpad).toHaveBeenCalledTimes(1);

    // The Worker crashes: the `session-stalled` event lands on the CACHED id.
    // Nothing clears `scratchpadSession` on a crash — that is the whole premise.
    useSessions.getState().markStalled("chat_scratch_1", 1000, null);
    expect(useChat.getState().scratchpadSession?.sessionId).toBe(
      "chat_scratch_1",
    );

    // THE SEND. It must re-attach rather than trust the cache.
    mockEnsureScratchpad.mockResolvedValueOnce(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));
    mockSendPrompt.mockResolvedValue("end_turn");
    await useChat.getState().sendScratchpadPrompt("hello again");

    expect(mockEnsureScratchpad).toHaveBeenCalledTimes(2);
    // The prompt is sent to the session that came back from the re-attach, and
    // the stall flag is cleared by that re-attach.
    expect(mockSendPrompt).toHaveBeenCalledWith("chat_scratch_1", "hello again");
    expect(useSessions.getState().stalled["chat_scratch_1"]).toBeUndefined();
  });

  it("a CACHED-BUT-STALLLED Scratchpad session re-attaches before a config option is applied (Greptile #271)", async () => {
    // The same gap on the second direct caller: `setScratchpadConfigOption`
    // also gated on `if (!info)` alone, so a config write against a crashed
    // Worker targeted the dead Worker too.
    mockEnsureScratchpad.mockResolvedValue(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));
    await useChat.getState().ensureScratchpadSession();
    expect(mockEnsureScratchpad).toHaveBeenCalledTimes(1);

    useSessions.getState().markStalled("chat_scratch_1", 1000, null);

    mockEnsureScratchpad.mockResolvedValueOnce(makeSessionInfo("chat_scratch_1"));
    mockLoadHistory.mockResolvedValueOnce(emptyPage("chat_scratch_1"));
    mockSetConfigOption.mockResolvedValue([]);
    await useChat.getState().setScratchpadConfigOption("mode", "default");

    expect(mockEnsureScratchpad).toHaveBeenCalledTimes(2);
    // The write lands on the session that came back from the re-attach.
    expect(mockSetConfigOption).toHaveBeenCalledWith(
      "chat_scratch_1",
      "mode",
      "default",
    );
    expect(useSessions.getState().stalled["chat_scratch_1"]).toBeUndefined();
  });
});
