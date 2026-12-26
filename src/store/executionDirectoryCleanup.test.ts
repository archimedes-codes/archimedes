import { afterEach, describe, expect, it, vi } from "vitest";
import type { SessionExecutionDirectoryResult } from "../lib/tauri";
import {
  evictedSubagentIds,
  removeAcceptedExecutionDirectories,
  retireAcceptedExecutionDirectories,
  subscribeAcceptedExecutionDirectoryRetirement,
} from "./executionDirectoryCleanup";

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

  it("reports actual evictions, not a running entry replaced in place", () => {
    const previous = { running: {}, closed: {}, survivor: {} };
    const current = { running: {}, survivor: {} };
    expect(evictedSubagentIds(previous, current)).toEqual(["closed"]);
    expect(evictedSubagentIds(previous, { ...previous })).toEqual([]);
  });
});
