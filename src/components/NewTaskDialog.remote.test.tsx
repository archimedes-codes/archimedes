import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";

import NewTaskDialog from "./NewTaskDialog";
import { useRemoteTarget } from "../store/remoteTarget";
import { useRemoteTasks } from "../store/remoteTasks";
import { useTasks } from "../store/tasks";
import { resetStores } from "../test/resetStores";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import { clearMentionCatalogsCache } from "../hooks/useMentionCatalogs";
import {
  createTask,
  dispatchTaskToRemote,
  listAgentDefinitionsForSpace,
  listCompletionEntries,
  listSkills,
  listSpaceListing,
  loadHistory,
  moveTask,
  type RemoteTargetSummary,
  type StageWithTasks,
  type TaskRow,
} from "../lib/tauri";

const SPACE = "/w/alpha";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getBoard: vi.fn(),
    createTask: vi.fn(),
    getTask: vi.fn(),
    editTask: vi.fn(),
    moveTask: vi.fn(),
    reorderTasks: vi.fn(),
    linkSession: vi.fn(),
    startTaskSession: vi.fn(),
    sendPrompt: vi.fn(),
    setSessionConfigOption: vi.fn(),
    listSkills: vi.fn(),
    listAgentDefinitionsForSpace: vi.fn(),
    listSpaceListing: vi.fn(),
    listCompletionEntries: vi.fn(),
    loadHistory: vi.fn(),
    cancelSession: vi.fn(),
    dispatchTaskToRemote: vi.fn(),
    listRemoteTaskSessions: vi.fn(),
    remoteListTargets: vi.fn(),
    remoteGetActiveTarget: vi.fn(),
    remoteConnect: vi.fn(),
    remoteDisconnect: vi.fn(),
    listSessions: vi.fn(),
    listSpaces: vi.fn(),
    sessionRecency: vi.fn(),
    taskNumbers: vi.fn(),
    listModels: vi.fn(),
  };
});

const target: RemoteTargetSummary = {
  deviceId: "device-b",
  name: "PC B",
  lanAddrs: [],
  will: "offline",
  expiresAt: "2999-01-01T00:00:00Z",
  isSelf: false,
};

const task: TaskRow = {
  id: "tsk1",
  spacePath: SPACE,
  number: 1,
  title: "Remote draft",
  body: null,
  specPath: null,
  stageSlug: "research",
  sortOrder: 0,
  createdAt: 1,
  updatedAt: 1,
  archived: false,
  tags: "",
};

const boards: StageWithTasks[] = [
  {
    stage: {
      spacePath: SPACE,
      slug: "backlog",
      label: "Backlog",
      sortOrder: 0,
      onEnter: "none",
      onEnterSkill: null,
      nextSlugs: null,
      auto: false,
      promptPrefix: null,
    },
    tasks: [],
  },
  {
    stage: {
      spacePath: SPACE,
      slug: "research",
      label: "Research",
      sortOrder: 1,
      onEnter: "none",
      onEnterSkill: "research",
      nextSlugs: null,
      auto: false,
      promptPrefix: null,
    },
    tasks: [],
  },
];

beforeEach(() => {
  resetStores();
  useTasks.getState().reset();
  clearSkillCatalogCache();
  clearMentionCatalogsCache();
  vi.clearAllMocks();
  useTasks.setState({ boardsBySpace: { [SPACE]: boards } });
  useRemoteTarget.setState({ targets: [target] });
  vi.mocked(listSkills).mockResolvedValue([
    {
      name: "research",
      description: "research",
      path: "/research/SKILL.md",
      dir: "/research",
      scope: "user",
      body: "RESEARCH",
      disableModelInvocation: false,
      shadowed: [],
    },
  ]);
  vi.mocked(listAgentDefinitionsForSpace).mockResolvedValue([]);
  vi.mocked(listSpaceListing).mockResolvedValue({ entries: [], truncated: false });
  vi.mocked(listCompletionEntries).mockResolvedValue({ entries: [], truncated: false });
  vi.mocked(loadHistory).mockResolvedValue({ rows: [], hasMore: false, todos: null });
  vi.mocked(createTask).mockResolvedValue(task);
  vi.mocked(moveTask).mockResolvedValue({ onEnter: "none", boostNote: null, boostError: null, archived: false });
});

describe("NewTaskDialog remote dispatch errors", () => {
  it("shows the selected device and Sync instructions without suppressing ordinary errors", async () => {
    vi.mocked(dispatchTaskToRemote).mockRejectedValue({
      kind: "remote_space_unmapped",
      message: "This Space is not linked on the target machine.",
    });
    render(
      <NewTaskDialog spacePath={SPACE} onClose={vi.fn()} onCreated={vi.fn()} />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), {
      target: { value: "Remote draft" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: target.deviceId },
    });
    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "Research" }) as HTMLButtonElement)
          .disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByRole("button", { name: "Research" }));

    await waitFor(() => {
      expect(screen.getByTestId("remote-dispatch-error").textContent).toContain(
        "PC B",
      );
    });
    expect(screen.getByTestId("remote-dispatch-error").textContent).toContain(
      "Settings → Sync",
    );
    expect(
      (screen.getByRole("button", { name: "Research" }) as HTMLButtonElement)
        .disabled,
    ).toBe(false);
  });

  it("does not show a dispatch failure from another task or device", async () => {
    useRemoteTasks.setState({
      error: Object.assign(new Error("another task failed"), {
        kind: "remote_dispatch_error",
        deviceId: target.deviceId,
        deviceName: target.name,
        taskId: "another-task",
        spacePath: SPACE,
      }),
    });
    render(
      <NewTaskDialog spacePath={SPACE} onClose={vi.fn()} onCreated={vi.fn()} />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), {
      target: { value: "Remote draft" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: target.deviceId },
    });

    expect(screen.queryByTestId("remote-dispatch-error")).toBeNull();
  });

  it("clears the failed attempt's banner when the target changes", async () => {
    const otherTarget: RemoteTargetSummary = {
      ...target,
      deviceId: "device-c",
      name: "PC C",
    };
    useRemoteTarget.setState({ targets: [target, otherTarget] });
    vi.mocked(dispatchTaskToRemote).mockRejectedValue(new Error("dispatch failed"));
    render(
      <NewTaskDialog spacePath={SPACE} onClose={vi.fn()} onCreated={vi.fn()} />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), {
      target: { value: "Remote draft" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: target.deviceId },
    });
    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "Research" }) as HTMLButtonElement)
          .disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByRole("button", { name: "Research" }));
    await screen.findByTestId("remote-dispatch-error");
    await waitFor(() =>
      expect(
        (screen.getByRole("combobox", { name: "Run on target" }) as HTMLSelectElement)
          .disabled,
      ).toBe(false),
    );

    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: otherTarget.deviceId },
    });

    expect(screen.queryByTestId("remote-dispatch-error")).toBeNull();
  });

  it("retries the existing card instead of creating a duplicate", async () => {
    vi.mocked(dispatchTaskToRemote)
      .mockRejectedValueOnce(new Error("dispatch failed"))
      .mockResolvedValueOnce({
        taskId: task.id,
        deviceId: target.deviceId,
        deviceName: target.name,
        sessionId: "arch_remote",
        stageSlug: "research",
        status: "running",
        updatedAt: 1,
      });
    const onCreated = vi.fn();
    const onClose = vi.fn();
    render(
      <NewTaskDialog spacePath={SPACE} onClose={onClose} onCreated={onCreated} />,
    );

    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), {
      target: { value: "Remote draft" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: target.deviceId },
    });
    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "Research" }) as HTMLButtonElement)
          .disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByRole("button", { name: "Research" }));
    await screen.findByTestId("remote-dispatch-error");
    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "Research" }) as HTMLButtonElement)
          .disabled,
      ).toBe(false),
    );
    fireEvent.click(screen.getByRole("button", { name: "Research" }));

    await waitFor(() => expect(createTask).toHaveBeenCalledTimes(1));
    expect(dispatchTaskToRemote).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(onCreated).toHaveBeenCalledTimes(1));
    expect(onCreated).toHaveBeenCalledWith(task, null);
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(useTasks.getState().remoteSessionsBySpace[SPACE]).toEqual([
      expect.objectContaining({ taskId: task.id, sessionId: "arch_remote" }),
    ]);
  });
});
