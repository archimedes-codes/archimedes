import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import {
  listRemoteTaskSessions,
  remoteConnect,
  type RemoteTaskSession,
} from "../tauri";

const mockedInvoke = vi.mocked(invoke);

const session: RemoteTaskSession = {
  taskId: "tsk_1",
  deviceId: "device-b",
  deviceName: "PC B",
  sessionId: "arch_remote",
  stageSlug: "research",
  status: "running",
  updatedAt: 1_700_000_000_000,
};

describe("remote Task session list wrapper", () => {
  it("lists remote sessions for a Space without reshaping the rows", async () => {
    mockedInvoke.mockImplementation(() => Promise.resolve([session]));
    await expect(listRemoteTaskSessions("/w/alpha")).resolves.toEqual([session]);
    expect(mockedInvoke).toHaveBeenCalledWith("list_remote_task_sessions", {
      spacePath: "/w/alpha",
    });
  });
});

describe("remoteConnect wrapper", () => {
  it("invokes remote_connect with only deviceId and no lanAddr", async () => {
    mockedInvoke.mockClear();
    mockedInvoke.mockResolvedValueOnce(undefined);
    await expect(remoteConnect("dev-1")).resolves.toBeUndefined();
    expect(mockedInvoke).toHaveBeenCalledWith("remote_connect", {
      deviceId: "dev-1",
    });
  });
});
