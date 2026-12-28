import { beforeEach, describe, expect, it, vi } from "vitest";
import { loadHistory, resumeSession } from "../lib/tauri";
import { loadHistoryForTarget, resumeSessionForTarget } from "./resumeIpc";
import {
  nextTargetGeneration,
  resetTargetGenerationForTests,
} from "./targetGeneration";
import { StaleTargetResumeError } from "./staleTargetResume";
import { useSessions } from "./sessions";
import { resetStores } from "../test/resetStores";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    loadHistory: vi.fn(),
    resumeSession: vi.fn(),
  };
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const page = { rows: [], hasMore: false, todos: null };
const session = {
  sessionId: "s1",
  cwd: "/workspace",
  capabilities: {},
  archived: false,
};

describe("target-scoped session IPC", () => {
  beforeEach(() => {
    resetStores();
    resetTargetGenerationForTests();
    vi.mocked(loadHistory).mockReset();
    vi.mocked(resumeSession).mockReset();
  });

  it("rejects a resume result that arrives after the target changes", async () => {
    const pending = deferred<typeof session>();
    vi.mocked(resumeSession).mockReturnValue(pending.promise);
    const generation = nextTargetGeneration();
    const result = resumeSessionForTarget(
      "s1",
      "/workspace",
      generation,
      () => {},
    );

    nextTargetGeneration();
    pending.resolve(session);

    await expect(result).rejects.toBeInstanceOf(StaleTargetResumeError);
  });

  it("does not apply an old target's resume result to the new target store", async () => {
    const pending = deferred<typeof session>();
    vi.mocked(resumeSession).mockReturnValue(pending.promise);
    useSessions.setState({
      sessions: [],
      historySessions: [session],
      archivedSessions: [],
      activeSessionId: null,
    });

    const result = useSessions.getState().resumeSession("s1");
    nextTargetGeneration();
    useSessions.setState({
      sessions: [],
      historySessions: [],
      archivedSessions: [],
      activeSessionId: null,
    });
    pending.resolve(session);

    await expect(result).rejects.toBeInstanceOf(StaleTargetResumeError);
    expect(useSessions.getState().sessions).toEqual([]);
    expect(useSessions.getState().historySessions).toEqual([]);
    expect(useSessions.getState().activeSessionId).toBeNull();
  });

  it("applies a resume result in the same continuation while the target is unchanged", async () => {
    vi.mocked(resumeSession).mockResolvedValue(session);
    const generation = nextTargetGeneration();
    const apply = vi.fn();

    await expect(
      resumeSessionForTarget("s1", "/workspace", generation, apply),
    ).resolves.toEqual(session);
    expect(apply).toHaveBeenCalledWith(session);
  });

  it("drops a history page that arrives after the target changes", async () => {
    const pending = deferred<typeof page>();
    vi.mocked(loadHistory).mockReturnValue(pending.promise);
    const generation = nextTargetGeneration();
    const result = loadHistoryForTarget("s1", undefined, generation);

    nextTargetGeneration();
    pending.resolve(page);

    await expect(result).resolves.toBeNull();
  });

  it("returns a history page while the target is unchanged", async () => {
    vi.mocked(loadHistory).mockResolvedValue(page);
    const generation = nextTargetGeneration();

    await expect(
      loadHistoryForTarget("s1", undefined, generation),
    ).resolves.toEqual(page);
  });

  it("does not clear a new target's loadingMore when a resumed history reload resolves late", async () => {
    const historyDef = deferred<typeof page>();
    vi.mocked(resumeSession).mockResolvedValue(session);
    vi.mocked(loadHistory).mockReturnValue(historyDef.promise);
    useSessions.setState({
      sessions: [],
      historySessions: [session],
      archivedSessions: [],
      activeSessionId: "s1",
    });

    await useSessions.getState().resumeSession("s1");
    nextTargetGeneration();
    useSessions.setState({
      activeSessionId: "s1",
      history: {
        s1: {
          oldestRowId: null,
          hasMore: false,
          loadingMore: true,
          generation: 1,
          epoch: 1,
        },
      },
    });

    historyDef.resolve(page);
    await new Promise((r) => setTimeout(r, 0));
    expect(useSessions.getState().history["s1"]?.loadingMore).toBe(true);
  });
});
