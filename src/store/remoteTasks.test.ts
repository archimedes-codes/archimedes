import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../lib/tauri", () => ({
  dispatchTaskToRemote: vi.fn(),
}));

import { dispatchTaskToRemote } from "../lib/tauri";
import { resetRemoteTasks, useRemoteTasks } from "./remoteTasks";
import { useTasks } from "./tasks";

const row = {
  taskId: "tsk_1",
  deviceId: "device-b",
  deviceName: "PC B",
  sessionId: "arch_remote",
  stageSlug: "research",
  status: "running",
  updatedAt: 1,
};

const target = {
  deviceId: "device-b",
  name: "PC B",
  lanAddrs: [],
  will: "online",
  expiresAt: "2999-01-01T00:00:00Z",
  isSelf: false,
};

describe("remote task dispatch store", () => {
  beforeEach(() => {
    resetRemoteTasks();
    useTasks.setState(useTasks.getInitialState(), true);
    vi.mocked(dispatchTaskToRemote).mockReset();
  });

  it("dispatches to the selected device and keeps the returned link visible", async () => {
    vi.mocked(dispatchTaskToRemote).mockResolvedValue(row);
    useTasks.setState({
      remoteSessionsBySpace: {
        "/w/alpha": [
          { ...row, sessionId: "arch_historical", status: "closed" },
        ],
      },
      remoteSessionOverridesBySpace: {},
    });

    await expect(
      useRemoteTasks.getState().dispatch(
        "/w/alpha",
        "tsk_1",
        target,
        "research",
        "prompt",
      ),
    ).resolves.toEqual(row);
    expect(dispatchTaskToRemote).toHaveBeenCalledWith(
      "tsk_1",
      "device-b",
      "research",
      "prompt",
    );
    expect(useTasks.getState().remoteSessionsBySpace["/w/alpha"]).toEqual([
      row,
      { ...row, sessionId: "arch_historical", status: "closed" },
    ]);
    expect(
      useTasks.getState().remoteSessionOverridesBySpace["/w/alpha"],
    ).toEqual([row]);
    expect(useRemoteTasks.getState().error).toBeNull();
  });

  it("does not let an older dispatch replace a newer row", async () => {
    const newer = { ...row, status: "settled", updatedAt: 2 };
    useTasks.setState({
      remoteSessionsBySpace: { "/w/alpha": [newer] },
      remoteSessionOverridesBySpace: { "/w/alpha": [newer] },
    });
    vi.mocked(dispatchTaskToRemote).mockResolvedValue(row);

    await useRemoteTasks
      .getState()
      .dispatch("/w/alpha", "tsk_1", target, "research", "prompt");

    expect(useTasks.getState().remoteSessionsBySpace["/w/alpha"]).toEqual([newer]);
    expect(
      useTasks.getState().remoteSessionOverridesBySpace["/w/alpha"],
    ).toEqual([newer]);
  });

  it("ignores a dispatch result superseded by a newer operation", async () => {
    let finishFirst!: (value: typeof row) => void;
    vi.mocked(dispatchTaskToRemote)
      .mockReturnValueOnce(
        new Promise<typeof row>((resolve) => {
          finishFirst = resolve;
        }),
      )
      .mockResolvedValueOnce({ ...row, sessionId: "arch_second", updatedAt: 2 });

    const first = useRemoteTasks
      .getState()
      .dispatch("/w/alpha", "tsk_1", target, "research", "first");
    await useRemoteTasks
      .getState()
      .dispatch("/w/alpha", "tsk_1", target, "research", "second");
    finishFirst(row);
    await first;

    expect(
      useTasks.getState().remoteSessionsBySpace["/w/alpha"]?.map((session) => session.sessionId),
    ).toEqual(["arch_second"]);
  });

  it("adopts a returned row after a target switch bumps the UI epoch", async () => {
    let finishDispatch!: (value: typeof row) => void;
    vi.mocked(dispatchTaskToRemote).mockReturnValueOnce(
      new Promise<typeof row>((resolve) => {
        finishDispatch = resolve;
      }),
    );

    const pending = useRemoteTasks
      .getState()
      .dispatch("/w/alpha", "tsk_1", target, "research", "prompt");
    resetRemoteTasks();
    useTasks.setState({ remoteSessionsBySpace: {}, remoteSessionOverridesBySpace: {} });
    finishDispatch(row);

    await expect(pending).resolves.toEqual(row);
    expect(useTasks.getState().remoteSessionsBySpace["/w/alpha"]).toEqual([row]);
    expect(useTasks.getState().remoteSessionOverridesBySpace["/w/alpha"]).toEqual([row]);
    expect(useRemoteTasks.getState().error).toBeNull();
    expect(useRemoteTasks.getState().dispatchingTaskId).toBeNull();
  });

  it("keeps the structured failure and selected device identity", async () => {
    vi.mocked(dispatchTaskToRemote).mockRejectedValue({
      kind: "remote_space_unmapped",
      message: "This Space is not linked on the target machine.",
    });

    const rejection = await useRemoteTasks
      .getState()
      .dispatch("/w/alpha", "tsk_1", target, "research", "prompt")
      .then(
        () => {
          throw new Error("expected dispatch to reject");
        },
        (error: unknown) => error,
      );

    expect(rejection).toBeInstanceOf(Error);
    expect(rejection).toMatchObject({
      kind: "remote_space_unmapped",
      deviceId: "device-b",
      deviceName: "PC B",
    });
    expect(useRemoteTasks.getState().error).toMatchObject({
      kind: "remote_space_unmapped",
      deviceId: "device-b",
      deviceName: "PC B",
    });
    expect(useRemoteTasks.getState().error?.message).toContain("not linked");
    expect(useRemoteTasks.getState().dispatchingTaskId).toBeNull();
  });
});
