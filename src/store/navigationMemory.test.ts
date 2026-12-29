import { beforeEach, describe, expect, it } from "vitest";
import {
  computeArchiveStateUpdate,
  pickSpaceLandingSession,
  useNavigationMemory,
  type SpaceSessionPools,
} from "./navigationMemory";
import type { SessionInfo } from "../lib/tauri";
import { resetStores } from "../test/resetStores";

const info = (sessionId: string, cwd: string, archived = false): SessionInfo => ({
  sessionId,
  cwd,
  capabilities: {},
  archived,
});

function pools(overrides: Partial<SpaceSessionPools> = {}): SpaceSessionPools {
  return {
    sessions: [],
    historySessions: [],
    archivedSessions: [],
    sessionRecency: {},
    messages: {},
    activeSpacePath: "/a",
    activeSessionId: null,
    ...overrides,
  };
}

describe("navigationMemory", () => {
  beforeEach(() => {
    resetStores();
  });

  it("remembers each Space's last active session when returning from another Space", () => {
    useNavigationMemory.getState().recordSpaceSwitch("/a", "a1", "/b");
    expect(useNavigationMemory.getState().bySpace["/a"]).toEqual({
      view: "workspace",
      sessionId: "a1",
    });

    // Returning to /a prefers remembered session a1 over a newer live/stored session a2.
    const landed = pickSpaceLandingSession(
      pools({
        activeSpacePath: "/b",
        sessions: [info("a2", "/a")],
        historySessions: [info("a1", "/a")],
        sessionRecency: { a1: 100, a2: 999 },
      }),
      "/a",
    );
    expect(landed).toBe("a1");
  });

  it("falls back to standard recency order when remembered session was archived or deleted", () => {
    useNavigationMemory.getState().recordSpaceSwitch("/a", "a1", "/b");
    useNavigationMemory.getState().forgetSession("a1");

    const landed = pickSpaceLandingSession(
      pools({
        activeSpacePath: "/b",
        historySessions: [info("a2", "/a")],
        archivedSessions: [info("a1", "/a", true)],
        sessionRecency: { a1: 999, a2: 100 },
      }),
      "/a",
    );
    expect(landed).toBe("a2");
  });

  it("computeArchiveStateUpdate switches to the next non-archived session when one remains", () => {
    const a1 = info("a1", "/a");
    const a2 = info("a2", "/a");
    const res = computeArchiveStateUpdate(
      pools({
        activeSpacePath: "/a",
        activeSessionId: "a1",
        historySessions: [a1, a2],
      }),
      "a1",
      a1,
    );

    expect(res.patch?.activeSessionId).toBe("a2");
    expect(res.nextOpenSessionId).toBe("a2");
    expect(res.openedScratchpad).toBe(false);
    expect(res.patch?.historySessions).toEqual([a2]);
    expect(res.patch?.archivedSessions).toEqual([a1]);
  });

  it("computeArchiveStateUpdate clears activeSessionId and requests New Session when archiving the LAST non-archived session", () => {
    const a1 = info("a1", "/a");
    const oldArchived = info("a0", "/a", true);
    const res = computeArchiveStateUpdate(
      pools({
        activeSpacePath: "/a",
        activeSessionId: "a1",
        historySessions: [a1],
        archivedSessions: [oldArchived],
      }),
      "a1",
      a1,
    );

    expect(res.patch?.activeSessionId).toBeNull();
    expect(res.nextOpenSessionId).toBeNull();
    expect(res.openedScratchpad).toBe(true);
    expect(res.patch?.historySessions).toEqual([]);
    expect(res.patch?.archivedSessions).toEqual([oldArchived, a1]);
  });

  it("computeArchiveStateUpdate does not disturb activeSessionId when archiving a non-active session", () => {
    const a1 = info("a1", "/a");
    const a2 = info("a2", "/a");
    const res = computeArchiveStateUpdate(
      pools({
        activeSpacePath: "/a",
        activeSessionId: "a1",
        historySessions: [a1, a2],
      }),
      "a2",
      a2,
    );

    expect(res.patch?.activeSessionId).toBeUndefined();
    expect(res.nextOpenSessionId).toBeNull();
    expect(res.openedScratchpad).toBe(false);
  });
});
