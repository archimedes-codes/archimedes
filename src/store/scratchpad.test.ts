import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";
import { resetStores } from "../test/resetStores";
import {
  loadHistory,
  scratchpadClearSession,
  scratchpadPromoteSession,
} from "../lib/tauri";
import { useScratchpad } from "./scratchpad";
import { useSessions } from "./sessions";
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

describe("useScratchpad", () => {
  beforeEach(() => {
    resetStores();
    mockEnsure.mockReset();
    mockSendPrompt.mockReset();
    vi.mocked(scratchpadClearSession).mockClear();
    vi.mocked(scratchpadPromoteSession).mockClear();
    vi.mocked(scratchpadPromoteSession).mockClear();
  });

  afterEach(() => {
    resetStores();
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

  it("re-reads history and populates resumedHistory when ensureSession re-attaches to an existing session", async () => {
    const info = makeSession("sp-res", "/space-a");
    mockEnsure.mockResolvedValue(info);
    // A page the REAL reducer will hydrate: `hydrateRow` needs `payloadJson.text`.
    vi.mocked(loadHistory).mockResolvedValue(
      historyPage(
        userRow("sp-res", 1, "the first prototype"),
        userRow("sp-res", 2, "and the follow-up"),
      ),
    );

    // First call: no session for this Space yet, so it STARTS (and must not read
    // history — there is nothing stored yet).
    const first = await useScratchpad.getState().ensureSession("/space-a");
    expect(first).toEqual(info);
    expect(mockEnsure).toHaveBeenCalledTimes(1);
    expect(useScratchpad.getState().resumedHistory["sp-res"]).toBeUndefined();

    // Second call for the SAME Space: the early-return arm. This is the re-attach.
    const second = await useScratchpad.getState().ensureSession("/space-a");
    expect(second).toEqual(info);
    // ONE wire call — a re-attach must not start a second session.
    expect(mockEnsure).toHaveBeenCalledTimes(1);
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
  });

  it("clears loadingHistory in a finally, so a rejected history read leaves the pane un-spinning", async () => {
    const info = makeSession("sp-brick", "/space-a");
    mockEnsure.mockResolvedValue(info);
    let rejectRead!: (e: unknown) => void;
    const held = new Promise<HistoryPage>((_resolve, reject) => {
      rejectRead = reject;
    });
    vi.mocked(loadHistory).mockImplementationOnce(() => held);

    await useScratchpad.getState().ensureSession("/space-a");

    // Arm the re-attach, then hold the read open and observe the flag WINDOW.
    const reattach = useScratchpad.getState().ensureSession("/space-a");
    await waitFor(() => {
      expect(useScratchpad.getState().loadingHistory).toBe(true);
    });

    rejectRead(new Error("db is on fire"));
    await reattach;
    // THE ACTUAL BUG THIS PREVENTS: a setter that is never cleared ships the pane
    // spinning forever, so a rejected read renders a spinner instead of a transcript.
    expect(useScratchpad.getState().loadingHistory).toBe(false);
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
    expect(useScratchpad.getState().loadingHistory).toBe(false);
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
    expect(useScratchpad.getState().loadingHistory).toBe(false);
  });
});
