import { afterEach, describe, expect, it, vi } from "vitest";
import type { SessionExecutionDirectoryResult } from "../lib/tauri";
import {
  evictedSubagentIds,
  removeAcceptedExecutionDirectories,
  retireAcceptedExecutionDirectories,
  subscribeAcceptedExecutionDirectoryRetirement,
} from "./executionDirectoryCleanup";
import { onSessionClosed } from "./sessionLifecycle";
import { useSessions } from "./sessions";
import * as tauri from "../lib/tauri";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return { ...actual, deleteSession: vi.fn().mockResolvedValue(undefined) };
});

const accepted = (sessionId: string): SessionExecutionDirectoryResult => ({
  sessionId,
  cwd: `/work/${sessionId}`,
  outsideSpace: false,
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("accepted execution-directory retirement", () => {
  it("removes only explicitly retired sessions", () => {
    const current = {
      closed: accepted("closed"),
      deleted: accepted("deleted"),
      evicted: accepted("evicted"),
    };
    const next = removeAcceptedExecutionDirectories(current, ["deleted", "evicted"]);
    expect(next).toEqual({ closed: current.closed });
    expect(current.deleted).toBeDefined();
  });

  it("notifies listeners of confirmed retirement and unsubscribes cleanly", () => {
    const listener = vi.fn();
    const unsubscribe = subscribeAcceptedExecutionDirectoryRetirement(listener);
    retireAcceptedExecutionDirectories(["deleted"]);
    retireAcceptedExecutionDirectories([]);
    expect(listener).toHaveBeenCalledOnce();
    expect(listener).toHaveBeenCalledWith(["deleted"]);
    unsubscribe();
    retireAcceptedExecutionDirectories(["deleted"]);
    expect(listener).toHaveBeenCalledOnce();
  });

  it("retains accepted directories on close and retires them after confirmed deletion", async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeAcceptedExecutionDirectoryRetirement(listener);
    onSessionClosed("closed", "user");
    expect(listener).not.toHaveBeenCalled();
    expect(useSessions.getState().activeSessionId).not.toBe("closed");

    await useSessions.getState().deleteSession("deleted");
    expect(listener).toHaveBeenCalledWith(["deleted"]);
    unsubscribe();
  });

  it("retires accepted directories only after the main-session delete command succeeds", async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeAcceptedExecutionDirectoryRetirement(listener);
    vi.mocked(tauri.deleteSession).mockRejectedValueOnce(new Error("delete failed"));

    await expect(useSessions.getState().deleteSession("chat_1")).rejects.toThrow("delete failed");
    expect(listener).not.toHaveBeenCalled();

    await useSessions.getState().deleteSession("chat_1");
    expect(listener).toHaveBeenCalledWith(["chat_1"]);
    unsubscribe();
  });

  it("reports actual evictions, not a running entry replaced in place", () => {
    const previous = { running: {}, closed: {}, survivor: {} };
    const current = { running: {}, survivor: {} };
    expect(evictedSubagentIds(previous, current)).toEqual(["closed"]);
    expect(evictedSubagentIds(previous, { ...previous })).toEqual([]);
  });
});
