import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { dispatchTaskToRemote, type RemoteTaskSession } from "../lib/tauri";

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

describe("remote Task dispatch wrapper", () => {
  it("dispatches with the target, stage, and fully composed prompt", async () => {
    mockedInvoke.mockImplementation(() => Promise.resolve(session));
    await expect(
      dispatchTaskToRemote("tsk_1", "device-b", "research", "Let's work on Research."),
    ).resolves.toEqual(session);
    expect(mockedInvoke).toHaveBeenCalledWith("dispatch_task_to_remote", {
      taskId: "tsk_1",
      deviceId: "device-b",
      stageSlug: "research",
      prompt: "Let's work on Research.",
    });
  });

  it("preserves a structured unmapped Space error", async () => {
    mockedInvoke.mockImplementation(() =>
      Promise.reject({
        kind: "remote_space_unmapped",
        message: "This Space is not linked on the target machine.",
      }),
    );

    const rejection = await dispatchTaskToRemote(
      "tsk_1",
      "device-b",
      "research",
      "prompt",
    ).then(
      () => {
        throw new Error("expected dispatch to reject");
      },
      (error: unknown) => error,
    );

    expect(rejection).toBeInstanceOf(Error);
    expect((rejection as Error & { kind?: string }).kind).toBe(
      "remote_space_unmapped",
    );
    expect((rejection as Error).message).toBe(
      "This Space is not linked on the target machine.",
    );
  });

  it("uses the IPC description when no structured dispatch error is present", async () => {
    mockedInvoke.mockRejectedValue("transport unavailable");

    await expect(
      dispatchTaskToRemote("tsk_1", "device-b", "research", "prompt"),
    ).rejects.toThrow("transport unavailable");
  });

  it("decodes the controller string envelope", async () => {
    mockedInvoke.mockImplementation(() =>
      Promise.reject(
        'remote: POST /remote/v1/tasks/dispatch answered 409 Conflict: {"kind":"remote_space_unmapped","message":"This Space is not linked on the target machine."}',
      ),
    );

    const rejection = await dispatchTaskToRemote(
      "tsk_1",
      "device-b",
      "research",
      "prompt",
    ).then(
      () => {
        throw new Error("expected dispatch to reject");
      },
      (error: unknown) => error,
    );

    expect(rejection).toBeInstanceOf(Error);
    expect((rejection as Error & { kind?: string }).kind).toBe(
      "remote_space_unmapped",
    );
    expect((rejection as Error).message).toBe(
      "This Space is not linked on the target machine.",
    );
  });
});
