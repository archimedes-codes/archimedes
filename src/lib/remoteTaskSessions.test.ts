import { describe, expect, it } from "vitest";
import type { RemoteTaskSession } from "./tauri";
import {
  isRemoteSessionOpenable,
  mergeRemoteSessionRows,
  remoteDispatchFailureMessage,
  type RemoteDispatchFailure,
} from "./remoteTaskSessions";

const row = (overrides: Partial<RemoteTaskSession> = {}): RemoteTaskSession => ({
  taskId: "tsk_1",
  deviceId: "device-b",
  deviceName: "PC B",
  sessionId: "arch_remote",
  stageSlug: "research",
  status: "running",
  updatedAt: 1,
  ...overrides,
});

describe("remote task session helpers", () => {
  it("exposes running, settled and stalled sessions but not closed or unknown rows", () => {
    expect(isRemoteSessionOpenable(row({ status: "running" }))).toBe(true);
    expect(isRemoteSessionOpenable(row({ status: "settled" }))).toBe(true);
    expect(isRemoteSessionOpenable(row({ status: "stalled" }))).toBe(true);
    expect(isRemoteSessionOpenable(row({ status: "closed" }))).toBe(false);
    expect(isRemoteSessionOpenable(row({ status: "future-status" }))).toBe(false);
  });

  it("keeps a newer dispatch override and retires it when the database catches up", () => {
    const returned = row({ updatedAt: 10, status: "running" });
    const merged = mergeRemoteSessionRows([], [returned]);
    expect(merged).toEqual([returned]);

    const caughtUp = mergeRemoteSessionRows([returned], [returned]);
    expect(caughtUp).toEqual([returned]);

    const newerDatabaseRow = row({ updatedAt: 11, status: "settled" });
    expect(mergeRemoteSessionRows([newerDatabaseRow], [returned])).toEqual([
      newerDatabaseRow,
    ]);
  });

  it("does not resurrect a different historical row during a merge", () => {
    const historical = row({ sessionId: "arch_old", status: "closed" });
    const returned = row({ sessionId: "arch_new", updatedAt: 2 });
    expect(mergeRemoteSessionRows([], [returned])).toEqual([returned]);
    expect(mergeRemoteSessionRows([historical], [returned])).toEqual([
      historical,
      returned,
    ]);
  });

  it("names the selected device and the Sync recovery instructions", () => {
    const failure = Object.assign(new Error("not linked"), {
      kind: "remote_space_unmapped",
      deviceId: "device-b",
      deviceName: "PC B",
      taskId: "tsk_1",
      spacePath: "/w/alpha",
    }) as RemoteDispatchFailure;

    expect(remoteDispatchFailureMessage(failure)).toBe(
      "This Space is not linked on PC B. Open the folder on PC B and link its sync key in Settings → Sync.",
    );
  });
});
