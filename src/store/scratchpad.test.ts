import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";
import { resetStores } from "../test/resetStores";
import {
  loadHistory,
  listSessions,
  scratchpadClearSession,
  scratchpadPromoteSession,
} from "../lib/tauri";
import { useScratchpad } from "./scratchpad";
import { useSessions } from "./sessions";
import {
  advanceTargetGeneration,
  resetTargetGenerationForTests,
} from "./targetGeneration";
import type { HistoryPage, MessageRow, SessionInfo } from "../lib/tauri";

const mockEnsure = vi.fn();
const mockSendPrompt = vi.fn();

// The barrel is mocked by PATH and spreads `vi.importActual`, the rule
// `src/lib/tauriBarrel.test.ts` enforces — so an export this file does not NAME
// still resolves, and the three scratchpad verbs below are the only reason the
// store's calls are visible here at all. `scratchpadEnsureSession` is the renamed
// verb (ADR 0138's wire rename): naming the OLD `scratchpadStartSession` would
// leave the store calling the SPREAD real wrapper, which reaches `invoke` and
// rejects on jsdom's missing `window.__TAURI_INTERNALS__` — and `pnpm build`
// would stay green, because an extra key on a mocked `Record` is no type error.
vi.mock("../lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("../lib/tauri")>("../lib/tauri");
  return {
    ...actual,
    scratchpadEnsureSession: (...args: unknown[]) => mockEnsure(...args),
    scratchpadClearSession: vi.fn(),
    scratchpadPromoteSession: vi.fn(),
    listSessions: vi.fn(),
    sendPrompt: (...args: unknown[]) => mockSendPrompt(...args),
    // EMPIRICALLY REQUIRED, not defensive — measured, not reasoned: deleting this
    // line reddens 4 of the 8 cases below (the four that re-read history). The
    // re-attach cases all stub it per-case, so what is load-bearing is the SPY
    // itself (a bare `vi.fn()` resolves `undefined`, which `page.rows.flatMap`
    // cannot read); the resolved default is NOT required and is deliberately
    // omitted so a case that forgets its own stub fails loudly instead of quietly
    // reading an empty transcript. `SidePane.test.tsx` mocks it for the same
    // reason — the wrapper reaches a real `invoke` otherwise.
    loadHistory: vi.fn(),
  };
});

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Let the detached title refresh run without waiting for its IPC read. */
function flushAsyncWork(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function makeSession(sessionId: string, cwd: string): SessionInfo {
  return {
    sessionId,
    cwd,
    capabilities: { loadSession: true },
    configOptions: [],
    archived: false,
  };
}

/** One stored `user` row, for the cases that need a persisted transcript.
 *
 *  `hydrateRow` needs `payloadJson` to carry a string `text` or the row
 *  hydrates to nothing, so this builds a row the REAL reducer accepts rather
 *  than a plausible-looking fake (`chat.test.ts`'s `userRow` is the shape). */
function userRow(sessionId: string, id: number, text: string): MessageRow {
  return {
    id,
    sessionId,
    kind: "user",
    messageKey: null,
    payloadJson: JSON.stringify({ text }),
    createdAt: 1000,
  };
}

function historyPage(...rows: MessageRow[]): HistoryPage {
  return { rows, hasMore: false, todos: null };
}

/** An EMPTY page, the default for a read a case does not care about.
 *
 *  NOT defensive. A bare `vi.fn()` resolves `undefined`, and the entry effect now
 *  reads history on a cold start too, so a case that drives `ensureSession` (or
 *  mounts a surface) without stubbing this read would trip
 *  `page.rows.flatMap` on a promise nothing in the test awaited. That failure is
 *  invisible where it happens — it lands in `error` inside a `.catch` — and
 *  surfaces later as an unrelated assertion about a transcript that was never
 *  read. Resolving to an empty page keeps "this case does not stub the read" a
 *  deliberate, harmless default instead of a landmine. */
const EMPTY_PAGE: HistoryPage = { rows: [], hasMore: false, todos: null };

describe("useScratchpad", () => {
  beforeEach(() => {
    resetStores();
    resetTargetGenerationForTests();
    mockEnsure.mockReset();
    mockSendPrompt.mockReset();
    vi.mocked(scratchpadClearSession).mockClear();
    vi.mocked(scratchpadPromoteSession).mockClear();
    vi.mocked(listSessions).mockReset();
    vi.mocked(listSessions).mockResolvedValue([]);
    vi.mocked(loadHistory).mockReset();
    vi.mocked(loadHistory).mockResolvedValue(EMPTY_PAGE);
  });

  afterEach(() => {
    resetStores();
    resetTargetGenerationForTests();
  });

  it("tracks startingBySpace independently across overlapping starts for two Spaces", async () => {
    const startA = deferred<SessionInfo>();
    const startB = deferred<SessionInfo>();
    mockEnsure.mockImplementation((spacePath: string) =>
      spacePath === "/space-a" ? startA.promise : startB.promise,
    );

    const pA = useScratchpad.getState().ensureSession("/space-a");
    const pB = useScratchpad.getState().ensureSession("/space-b");

    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBe(true);
    expect(useScratchpad.getState().startingBySpace["/space-b"]).toBe(true);

    // Space B resolves first — Space A must remain starting.
    const infoB = makeSession("sp-b", "/space-b");
    startB.resolve(infoB);
    expect(await pB).toEqual(infoB);

    expect(useScratchpad.getState().startingBySpace["/space-b"]).toBeUndefined();
    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBe(true);
    expect(useScratchpad.getState().sessionsBySpace["/space-b"]).toEqual(infoB);
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();

    // Now Space A resolves.
    const infoA = makeSession("sp-a", "/space-a");
    startA.resolve(infoA);
    expect(await pA).toEqual(infoA);

    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBeUndefined();
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toEqual(infoA);
  });

  it("deduplicates concurrent ensureSession calls for the same Space", async () => {
    const startA = deferred<SessionInfo>();
    mockEnsure.mockReturnValueOnce(startA.promise);

    const p1 = useScratchpad.getState().ensureSession("/space-a");
    const p2 = useScratchpad.getState().ensureSession("/space-a");

    expect(mockEnsure).toHaveBeenCalledTimes(1);

    const infoA = makeSession("sp-a", "/space-a");
    startA.resolve(infoA);

    const [r1, r2] = await Promise.all([p1, p2]);
    expect(r1).toEqual(infoA);
    expect(r2).toEqual(infoA);
    expect(useScratchpad.getState().startingBySpace["/space-a"]).toBeUndefined();
  });

  it("forwards optional images to addUserMessage and sendPrompt including image-only sends", async () => {
    const info = makeSession("sp-img", "/space-a");
    mockEnsure.mockResolvedValue(info);
    mockSendPrompt.mockResolvedValue("end_turn");

    const img = {
      name: "shot.png",
      mimeType: "image/png",
      sizeBytes: 42,
      data: "AAAA",
    };

    await useScratchpad.getState().sendPrompt("/space-a", "", [img]);

    expect(mockSendPrompt).toHaveBeenCalledWith("sp-img", "", [img]);
    const msgs = useSessions.getState().messages["sp-img"] ?? [];
    expect(msgs).toHaveLength(1);
    expect(msgs[0]).toMatchObject({ kind: "user", text: "", images: [img] });
  });

  // ── THE RE-ATTACH. The Rust half (ADR 0138) makes `scratchpad_ensure_session`
  // RESUME a stored session and refresh its seq-0 row, so the transcript is
  // already durable the moment Task 1 landed — but nothing in the renderer ever
  // READ it back, which is why a Space click used to leave a blank pane holding a
  // live session. These cases pin the half that makes persistence visible. ────

  it("reads history on cold ensureSession and skips redundant reads on subsequent calls", async () => {
    const info = makeSession("sp-res", "/space-a");
    mockEnsure.mockResolvedValue(info);
    // A page the REAL reducer will hydrate: `hydrateRow` needs `payloadJson.text`.
    vi.mocked(loadHistory).mockResolvedValue(
      historyPage(
        userRow("sp-res", 1, "the first prototype"),
        userRow("sp-res", 2, "and the follow-up"),
      ),
    );

    // First call: Rust's `scratchpad_ensure_session` may resume a persisted
    // session from SQLite, so the cold arm must read its stored rows right away.
    const first = await useScratchpad.getState().ensureSession("/space-a");
    expect(first).toEqual(info);
    expect(mockEnsure).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledWith("sp-res");

    const resumed = useScratchpad.getState().resumedHistory["sp-res"];
    expect(resumed).toHaveLength(2);
    expect(resumed?.[0]).toMatchObject({
      kind: "user",
      text: "the first prototype",
    });
    expect(resumed?.[1]).toMatchObject({
      kind: "user",
      text: "and the follow-up",
    });

    // Second call for the SAME Space: already attached and resumed — no second
    // wire call and no redundant history read on every prompt.
    const second = await useScratchpad.getState().ensureSession("/space-a");
    expect(second).toEqual(info);
    expect(mockEnsure).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledTimes(1);
  });

  it("clears loadingHistoryFor in a finally, so a rejected history read leaves the pane un-spinning and retryable", async () => {
    const info = makeSession("sp-brick", "/space-a");
    mockEnsure.mockResolvedValue(info);
    let rejectRead!: (e: unknown) => void;
    const held = new Promise<HistoryPage>((_resolve, reject) => {
      rejectRead = reject;
    });
    vi.mocked(loadHistory).mockImplementationOnce(() => held);

    // Start ensureSession, hold its history read open, and observe the flag window.
    const attach = useScratchpad.getState().ensureSession("/space-a");
    await waitFor(() => {
      expect(useScratchpad.getState().loadingHistoryFor).toBe("sp-brick");
    });

    rejectRead(new Error("db is on fire"));
    await attach;
    // THE ACTUAL BUG THIS PREVENTS: a setter that is never cleared ships the pane
    // spinning forever, so a rejected read renders a spinner instead of a transcript.
    expect(useScratchpad.getState().loadingHistoryFor).toBeNull();
    // A failed read must not stamp `resumedForSpace`, so re-entering can retry.
    expect(useScratchpad.getState().resumedForSpace["/space-a"]).toBeUndefined();
  });

  it("calls the wire verb scratchpadEnsureSession — a re-attach cannot start a second session", async () => {
    mockEnsure.mockResolvedValue(makeSession("sp-wire", "/space-a"));

    await useScratchpad.getState().ensureSession("/space-a");

    // If the store still called the OLD name, the spread barrel's real wrapper
    // would be the one invoked, it would reach `invoke` and reject on jsdom's
    // missing `window.__TAURI_INTERNALS__`, and this spy would be never-called —
    // the failure mode that keeps `pnpm build` green while the feature is dead.
    expect(mockEnsure).toHaveBeenCalledTimes(1);
    expect(mockEnsure).toHaveBeenCalledWith("/space-a");
  });

  // ── THE PER-SESSION LOADING FLAG. The app-wide `loadingHistory` boolean this
  // replaces was documented as "the same flag" on the argument that the
  // Scratchpad has at most ONE live session per Space — true of
  // `sessionsBySpace`, but `MessageList`'s `isLoadingHistory` branch is GLOBAL:
  // it suppresses `EmptyStateFilm` for whichever transcript is rendered, so a
  // Scratchpad read in flight stole the empty-state film of whatever CODING
  // session the user had open. These three pin the keying. ────────────────────

  it("keys the history read on the session, so a second session's read does not clear the first's flag", async () => {
    const infoA = makeSession("sp-flag-a", "/space-a");
    const infoB = makeSession("sp-flag-b", "/space-b");
    mockEnsure.mockImplementation((spacePath: string) =>
      Promise.resolve(spacePath === "/space-a" ? infoA : infoB),
    );
    vi.mocked(loadHistory).mockResolvedValue(EMPTY_PAGE);
    // The hold is a SEAM on the read rather than a deferred `loadHistory`, because
    // a cold start reads too: a `mockReturnValueOnce` armed before the first
    // `ensureSession` is consumed by THAT read, so by the time the re-attach reads
    // nothing is held and the window this case is about has already closed.
    let releaseA!: () => void;
    const heldA = new Promise<void>((resolve) => {
      releaseA = resolve;
    });

    // Re-attach A (the session is already live, so this is the early-return arm)
    // with its read parked.
    useScratchpad.setState({ sessionsBySpace: { "/space-a": infoA } });
    const heldRead = useScratchpad
      .getState()
      .loadResumedHistory("sp-flag-a", { held: heldA });
    await waitFor(() => {
      expect(useScratchpad.getState().loadingHistoryFor).toBe("sp-flag-a");
    });

    // A DIFFERENT session's read starts AND finishes while A's is still open.
    const secondRead = useScratchpad.getState().loadResumedHistory("sp-flag-b");
    await secondRead;

    // THE BUG: an app-wide boolean was flipped back to `false` by B's `finally`,
    // un-spinning a read that was still open — and the flag then named nobody while
    // A's read was still running.
    expect(useScratchpad.getState().loadingHistoryFor).toBe("sp-flag-a");

    releaseA();
    await heldRead;
    expect(useScratchpad.getState().loadingHistoryFor).toBeNull();
  });

  it("does not let a read for one session clear the flag another session's in-flight read owns", async () => {
    const info = makeSession("sp-flag-c", "/space-c");
    mockEnsure.mockResolvedValue(info);
    vi.mocked(loadHistory).mockResolvedValue(EMPTY_PAGE);

    // No live session yet, so arm one directly — this case is about the FLAG's
    // keying, not about how the session got there.
    useScratchpad.setState({
      sessionsBySpace: { "/space-c": info },
    });

    // Hold C's read open through the same seam — without it the read settles inside
    // the same microtask drain and there is no window to assert on.
    let releaseC!: () => void;
    const heldC = new Promise<void>((resolve) => {
      releaseC = resolve;
    });
    const heldRead = useScratchpad
      .getState()
      .loadResumedHistory("sp-flag-c", { held: heldC });
    await waitFor(() => {
      expect(useScratchpad.getState().loadingHistoryFor).toBe("sp-flag-c");
    });

    // Now a read for a DIFFERENT session starts AND finishes. Its `finally` must
    // not clear the flag: it is not the session the flag names.
    const other = await useScratchpad.getState().loadResumedHistory("sp-other");
    expect(other).toEqual([]);
    expect(useScratchpad.getState().loadingHistoryFor).toBe("sp-flag-c");

    releaseC();
    await heldRead;
    expect(useScratchpad.getState().loadingHistoryFor).toBeNull();
  });

  it("drops a Space's resumedHistory on clearSpace, so a destroyed transcript cannot come back", async () => {
    const info = makeSession("sp-clear", "/space-a");
    mockEnsure.mockResolvedValue(info);
    vi.mocked(loadHistory).mockResolvedValue(
      historyPage(userRow("sp-clear", 1, "prototype")),
    );

    await useScratchpad.getState().ensureSession("/space-a");
    await useScratchpad.getState().ensureSession("/space-a");
    expect(useScratchpad.getState().resumedHistory["sp-clear"]).toHaveLength(1);

    vi.mocked(scratchpadClearSession).mockResolvedValue(undefined);
    await useScratchpad.getState().clearSpace("/space-a");

    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();
    // The merge is keyed on the session id, and the id is gone after Clear — so
    // the entry is stale by construction. Delete it anyway: "correct by
    // coincidence" is not correct, and a later id reuse would resurrect a
    // destroyed transcript.
    expect(useScratchpad.getState().resumedHistory["sp-clear"]).toBeUndefined();
    expect(useScratchpad.getState().loadingHistoryFor).toBeNull();
  });

  it("drops a Space's resumedHistory on promoteSpace, same rule as Clear", async () => {
    const info = makeSession("sp-promote", "/space-a");
    mockEnsure.mockResolvedValue(info);
    vi.mocked(loadHistory).mockResolvedValue(
      historyPage(userRow("sp-promote", 1, "worth keeping")),
    );

    await useScratchpad.getState().ensureSession("/space-a");
    await useScratchpad.getState().ensureSession("/space-a");
    expect(useScratchpad.getState().resumedHistory["sp-promote"]).toHaveLength(1);

    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    const promoted = await useScratchpad.getState().promoteSpace("/space-a");

    expect(promoted).toBe("sp-promote");
    // Promoted into the SESSION LIST, the transcript now lives in `useSessions`
    // and is read from there — the scratchpad-side copy must not linger.
    expect(useScratchpad.getState().resumedHistory["sp-promote"]).toBeUndefined();
    expect(useScratchpad.getState().loadingHistoryFor).toBeNull();
    // Promoted into `useSessions`, its previously resumed messages must stay visible.
    expect(useSessions.getState().messages["sp-promote"]).toHaveLength(1);
  });

  it("carries the title stored before promotion into the regular Session list", async () => {
    const info = makeSession("sp-titled-before-save", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    vi.mocked(listSessions).mockResolvedValue([
      { ...info, title: "The title generated while Scratchpad was hidden" },
    ]);

    await expect(useScratchpad.getState().promoteSpace("/space-a")).resolves.toBe(
      info.sessionId,
    );
    await flushAsyncWork();

    expect(useSessions.getState().sessions[0]).toMatchObject({
      sessionId: "sp-titled-before-save",
      title: "The title generated while Scratchpad was hidden",
    });
  });

  it("refreshes an older title carried by the Scratchpad attachment", async () => {
    const info = {
      ...makeSession("sp-stale-title", "/space-a"),
      title: "Older title from the Scratchpad",
    };
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    vi.mocked(listSessions).mockResolvedValue([
      { ...info, title: "Newer title stored after promotion" },
    ]);

    await useScratchpad.getState().promoteSpace("/space-a");
    await flushAsyncWork();

    expect(useSessions.getState().sessions[0].title).toBe(
      "Newer title stored after promotion",
    );
  });

  it("does not overwrite a newer title event with an older stored title during promotion", async () => {
    const info = makeSession("sp-title-race", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    const rows = deferred<Awaited<ReturnType<typeof listSessions>>>();
    vi.mocked(listSessions).mockReturnValue(rows.promise);

    const promoting = useScratchpad.getState().promoteSpace("/space-a");
    await expect(promoting).resolves.toBe(info.sessionId);
    await waitFor(() => expect(listSessions).toHaveBeenCalled());
    useSessions.getState().titleSession(info.sessionId, "Newer title event");
    rows.resolve([{ ...info, title: "Older stored title" }]);
    await flushAsyncWork();

    expect(useSessions.getState().sessions[0].title).toBe("Newer title event");
  });

  it("keeps the promoted Session when the optional title refresh fails", async () => {
    const info = makeSession("sp-title-read-failure", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    vi.mocked(listSessions).mockRejectedValue(new Error("title read failed"));

    await expect(useScratchpad.getState().promoteSpace("/space-a")).resolves.toBe(
      info.sessionId,
    );
    await flushAsyncWork();
    expect(useSessions.getState().sessions[0].sessionId).toBe(info.sessionId);
    expect(useScratchpad.getState().error).toBeNull();
  });

  it("does not apply a stored title after a concurrent writer replaced the promoted row with equal values", async () => {
    const info = makeSession("sp-title-row-race", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    const rows = deferred<Awaited<ReturnType<typeof listSessions>>>();
    vi.mocked(listSessions).mockReturnValue(rows.promise);

    const promoting = useScratchpad.getState().promoteSpace("/space-a");
    await expect(promoting).resolves.toBe(info.sessionId);
    await waitFor(() => expect(listSessions).toHaveBeenCalled());

    // Replace the row with a DIFFERENT object carrying the same values. Value
    // equality cannot protect an intervening write; identity can.
    useSessions.setState((state) => ({
      sessions: state.sessions.map((row) =>
        row.sessionId === info.sessionId ? { ...row } : row,
      ),
    }));
    rows.resolve([{ ...info, title: "Stored title" }]);
    await flushAsyncWork();

    expect(useSessions.getState().sessions[0].title).toBeUndefined();
  });

  it("returns the promoted id without waiting for a title read when the target generation changes", async () => {
    const info = makeSession("sp-title-generation", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    const rows = deferred<Awaited<ReturnType<typeof listSessions>>>();
    vi.mocked(listSessions).mockReturnValue(rows.promise);

    const promoting = useScratchpad.getState().promoteSpace("/space-a");
    await waitFor(() => expect(listSessions).toHaveBeenCalled());
    advanceTargetGeneration();

    await expect(promoting).resolves.toBe(info.sessionId);
    rows.resolve([{ ...info, title: "Stale target title" }]);
    await flushAsyncWork();

    expect(useSessions.getState().sessions[0].title).toBeUndefined();
  });

  it("does not wait for a pending title read before completing promotion", async () => {
    const info = makeSession("sp-title-pending", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    vi.mocked(scratchpadPromoteSession).mockResolvedValue("/space-a");
    const rows = deferred<Awaited<ReturnType<typeof listSessions>>>();
    vi.mocked(listSessions).mockReturnValue(rows.promise);

    const promoting = useScratchpad.getState().promoteSpace("/space-a");
    await waitFor(() => expect(listSessions).toHaveBeenCalled());

    await expect(promoting).resolves.toBe(info.sessionId);
    expect(useSessions.getState().sessions[0].sessionId).toBe(info.sessionId);
    rows.resolve([]);
    await flushAsyncWork();
  });

  it("promotes and navigates on session-saved without a second scratchpadPromoteSession call", async () => {
    const info = makeSession("sp-event", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    useSessions.setState({
      sessions: [],
      activeSessionId: null,
      activeSpacePath: "/space-a",
      messages: { "sp-event": [{ kind: "user", text: "keep me", at: 1 }] },
    });
    vi.mocked(loadHistory).mockResolvedValue(
      historyPage(userRow("sp-event", 1, "keep me")),
    );

    await expect(
      useScratchpad.getState().promoteSpaceFromEvent("sp-event", "/space-a"),
    ).resolves.toBe("sp-event");

    expect(scratchpadPromoteSession).not.toHaveBeenCalled();
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();
    expect(useSessions.getState().activeSessionId).toBe("sp-event");
    expect(useSessions.getState().sessions[0].sessionId).toBe("sp-event");
    expect(useSessions.getState().messages["sp-event"]).toHaveLength(1);
  });

  it("keeps the current session when an event-driven background save does not navigate", async () => {
    const info = makeSession("sp-background", "/space-a");
    useScratchpad.setState({ sessionsBySpace: { "/space-a": info } });
    useSessions.setState({
      sessions: [],
      activeSessionId: "session-b",
      activeSpacePath: "/space-b",
      messages: {},
    });

    await expect(
      useScratchpad
        .getState()
        .promoteSpaceFromEvent("sp-background", "/space-a", { navigate: false }),
    ).resolves.toBe("sp-background");

    expect(useSessions.getState().activeSessionId).toBe("session-b");
    expect(useSessions.getState().activeSpacePath).toBe("/space-b");
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();
  });

  it("loads stored history on cold ensureSession when Rust resumes a persisted Scratchpad after restart", async () => {
    const info = makeSession("sp-cold-resume", "/space-a");
    mockEnsure.mockResolvedValueOnce(info);
    vi.mocked(loadHistory).mockResolvedValueOnce(
      historyPage(
        userRow("sp-cold-resume", 1, "from before the restart"),
        userRow("sp-cold-resume", 2, "still here"),
      ),
    );

    // Cold store: sessionsBySpace is empty, matching app startup after restart.
    const attached = await useScratchpad.getState().ensureSession("/space-a");
    expect(attached).toEqual(info);
    expect(loadHistory).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledWith("sp-cold-resume");
    expect(useScratchpad.getState().resumedHistory["sp-cold-resume"]).toHaveLength(2);
    expect(useScratchpad.getState().resumedForSpace["/space-a"]).toBe("sp-cold-resume");

    // Once resumed, a subsequent ensureSession (e.g. from sendPrompt) is a no-op
    // and does not re-read history on every prompt.
    await useScratchpad.getState().ensureSession("/space-a");
    expect(loadHistory).toHaveBeenCalledTimes(1);
  });

  it("re-attaches and reloads history when a cached Space Scratchpad worker is stalled", async () => {
    const info = makeSession("sp-stalled", "/space-a");
    mockEnsure.mockResolvedValue(info);
    vi.mocked(loadHistory).mockResolvedValue(
      historyPage(userRow("sp-stalled", 1, "before crash")),
    );

    await useScratchpad.getState().ensureSession("/space-a");
    expect(mockEnsure).toHaveBeenCalledTimes(1);

    // Simulate a Worker crash (`session-stalled`).
    useSessions.getState().markStalled("sp-stalled", 9999, "/tmp/crash.log");

    await useScratchpad.getState().ensureSession("/space-a");
    expect(mockEnsure).toHaveBeenCalledTimes(2);
    expect(useSessions.getState().stalled["sp-stalled"]).toBeUndefined();
    expect(useScratchpad.getState().resumedHistory["sp-stalled"]).toHaveLength(1);
  });

  it("deletes a session whose cold ensure is still pending and invalidates its late history", async () => {
    const info = makeSession("sp-delete-cold", "/space-a");
    const start = deferred<SessionInfo>();
    const page = deferred<HistoryPage>();
    mockEnsure.mockReturnValueOnce(start.promise);
    vi.mocked(loadHistory).mockReturnValueOnce(page.promise);
    vi.mocked(scratchpadClearSession).mockResolvedValue(undefined);

    const ensuring = useScratchpad.getState().ensureSession("/space-a");
    const clearing = useScratchpad.getState().clearSpace("/space-a");
    start.resolve(info);
    await waitFor(() => {
      expect(loadHistory).toHaveBeenCalledWith("sp-delete-cold");
    });
    page.resolve(historyPage(userRow("sp-delete-cold", 1, "late history")));
    await Promise.all([ensuring, clearing]);

    expect(scratchpadClearSession).toHaveBeenCalledWith("sp-delete-cold");
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();
    expect(useScratchpad.getState().resumedHistory["sp-delete-cold"]).toBeUndefined();
    expect(useScratchpad.getState().resumedForSpace["/space-a"]).toBeUndefined();
    expect(useScratchpad.getState().clearing).toBe(false);
  });

  it("does not resurrect resumedHistory or stamp resumedForSpace if clearSpace runs while loadHistory is in flight", async () => {
    const info = makeSession("sp-race-clear", "/space-a");
    mockEnsure.mockResolvedValueOnce(info);
    vi.mocked(scratchpadClearSession).mockResolvedValueOnce(undefined);
    const heldPage = deferred<HistoryPage>();
    vi.mocked(loadHistory).mockImplementationOnce(() => heldPage.promise);

    const ensurePromise = useScratchpad.getState().ensureSession("/space-a");
    // A prompt queued on the cold start while history is still loading must not
    // dispatch against the deleted session if Clear runs before the read settles.
    const sendPromise = useScratchpad
      .getState()
      .sendPrompt("/space-a", "queued during load");
    await waitFor(() => {
      expect(useScratchpad.getState().sessionsBySpace["/space-a"]?.sessionId).toBe(
        "sp-race-clear",
      );
    });

    await useScratchpad.getState().clearSpace("/space-a");
    heldPage.resolve(historyPage(userRow("sp-race-clear", 1, "should stay deleted")));
    const ensured = await ensurePromise;
    await sendPromise;

    expect(ensured).toBeNull();
    expect(mockSendPrompt).not.toHaveBeenCalled();
    expect(useSessions.getState().messages["sp-race-clear"]).toBeUndefined();
    expect(useScratchpad.getState().sessionsBySpace["/space-a"]).toBeUndefined();
    expect(useScratchpad.getState().resumedHistory["sp-race-clear"]).toBeUndefined();
    expect(useScratchpad.getState().resumedForSpace["/space-a"]).toBeUndefined();
  });
});
