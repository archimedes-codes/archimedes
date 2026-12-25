import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";

import TaskDetailDialog from "./TaskDetailDialog";
import { useRemoteTarget } from "../store/remoteTarget";
import { useRemoteTasks } from "../store/remoteTasks";
import { useTasks } from "../store/tasks";
import { resetStores } from "../test/resetStores";
import { clearSkillCatalogCache } from "../hooks/useSkillCatalog";
import { clearMentionCatalogsCache } from "../hooks/useMentionCatalogs";
import {
  listAgentDefinitionsForSpace,
  listCompletionEntries,
  listSkills,
  listSpaceListing,
  loadHistory,
  moveTask,
  type RemoteTaskSession,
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
    moveTask: vi.fn(),
    startTaskSession: vi.fn(),
    sendPrompt: vi.fn(),
    linkSession: vi.fn(),
    getTask: vi.fn(),
    editTask: vi.fn(),
    getArtifact: vi.fn(),
    externalOpen: vi.fn(),
    reorderTasks: vi.fn(),
    loadHistory: vi.fn(),
    listSkills: vi.fn(),
    listAgentDefinitionsForSpace: vi.fn(),
    listSpaceListing: vi.fn(),
    listCompletionEntries: vi.fn(),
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
  lanAddrs: ["192.168.1.2:1234"],
  will: "offline",
  expiresAt: "2999-01-01T00:00:00Z",
  isSelf: false,
};

const task: TaskRow = {
  id: "tsk_1",
  spacePath: SPACE,
  number: 3,
  title: "Remote task",
  body: null,
  specPath: null,
  stageSlug: "backlog",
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
      nextSlugs: ["research"],
      auto: false,
      promptPrefix: null,
    },
    tasks: [
      {
        task,
        sessions: [],
        costUsd: null,
        artifactKeys: [],
        ready: false,
        readySessions: [],
      },
    ],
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

const remote = (overrides: Partial<RemoteTaskSession> = {}): RemoteTaskSession => ({
  taskId: task.id,
  deviceId: "device-b",
  deviceName: "PC B",
  sessionId: "arch_remote",
  stageSlug: "research",
  status: "running",
  updatedAt: 1,
  ...overrides,
});

function renderDialog(remoteSessions: RemoteTaskSession[] = [remote()]) {
  useTasks.setState({
    boardsBySpace: { [SPACE]: boards },
    remoteSessionsBySpace: { [SPACE]: remoteSessions },
  });
  return render(
    <TaskDetailDialog
      task={task}
      sessions={[]}
      costUsd={null}
      artifactKeys={[]}
      spacePath={SPACE}
      ready={false}
      onClose={vi.fn()}
      onOpenSession={vi.fn()}
      onLaunched={vi.fn()}
    />,
  );
}

beforeEach(() => {
  resetStores();
  useTasks.getState().reset();
  clearSkillCatalogCache();
  clearMentionCatalogsCache();
  vi.clearAllMocks();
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
  vi.mocked(moveTask).mockResolvedValue({ onEnter: "none", boostNote: null, boostError: null, archived: false });
});

describe("TaskDetailDialog remote sessions", () => {
  it("warns non-blockingly when another device has a running session", async () => {
    renderDialog();
    const warning = screen.getByTestId("remote-double-start-warning");
    expect(warning.textContent).toContain("PC B");
    expect(warning.getAttribute("role")).toBe("status");
    await waitFor(() =>
      expect(
        (screen.getByRole("button", { name: "Research" }) as HTMLButtonElement)
          .disabled,
      ).toBe(false),
    );
  });

  it("warns when the selected target already has a running session", async () => {
    useRemoteTarget.setState({ targets: [target] });
    renderDialog();

    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: target.deviceId },
    });

    const warning = screen.getByTestId("remote-double-start-warning");
    expect(warning.textContent).toContain("PC B");
  });

  it("opens a remote session through the target switcher", async () => {
    const open = vi.fn().mockResolvedValue(true);
    useRemoteTarget.setState({ switchToRemoteAndSelectSession: open });
    renderDialog();

    fireEvent.click(screen.getByRole("button", { name: "Open remote session on PC B" }));
    await waitFor(() =>
      expect(open).toHaveBeenCalledWith("device-b", "arch_remote"),
    );
  });

  it("does not expose closed or unknown remote sessions as actions", () => {
    renderDialog([
      remote({ sessionId: "arch_closed", status: "closed" }),
      remote({ sessionId: "arch_future", status: "future-status" }),
    ]);

    expect(
      screen.queryByRole("button", { name: "Open remote session on PC B" }),
    ).toBeNull();
  });

  it("does not show a dispatch failure for another device", () => {
    const otherTarget: RemoteTargetSummary = {
      ...target,
      deviceId: "device-c",
      name: "PC C",
    };
    useRemoteTarget.setState({ targets: [target, otherTarget] });
    renderDialog([]);
    fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
      target: { value: target.deviceId },
    });
    useRemoteTasks.setState({
      error: Object.assign(new Error("another device failed"), {
        kind: "remote_dispatch_error",
        deviceId: otherTarget.deviceId,
        deviceName: otherTarget.name,
        taskId: task.id,
        spacePath: SPACE,
      }),
    });

    expect(screen.queryByTestId("remote-dispatch-error")).toBeNull();
  });

  it("clears a dispatch failure when the picker target changes", async () => {
    const otherTarget: RemoteTargetSummary = {
      ...target,
      deviceId: "device-c",
      name: "PC C",
    };
    useRemoteTarget.setState({ targets: [target, otherTarget] });
    renderDialog([]);
    act(() => {
      fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
        target: { value: target.deviceId },
      });
    });
    await waitFor(() =>
      expect(
        (screen.getByRole("combobox", { name: "Run on target" }) as HTMLSelectElement)
          .value,
      ).toBe(target.deviceId),
    );
    await act(async () => {
      useRemoteTasks.setState({
        error: Object.assign(new Error("failed on PC B"), {
          kind: "remote_dispatch_error",
          deviceId: target.deviceId,
          deviceName: target.name,
          taskId: task.id,
          spacePath: SPACE,
        }),
      });
    });
    await waitFor(() =>
      expect(screen.getByTestId("remote-dispatch-error")).toBeTruthy(),
    );

    act(() => {
      fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
        target: { value: otherTarget.deviceId },
      });
    });
    await waitFor(() =>
      expect(
        (screen.getByRole("combobox", { name: "Run on target" }) as HTMLSelectElement)
          .value,
      ).toBe(otherTarget.deviceId),
    );
    await waitFor(() =>
      expect(screen.queryByTestId("remote-dispatch-error")).toBeNull(),
    );
  });

  it("renders a device-aware unmapped Space banner", async () => {
    renderDialog();
    act(() => {
      fireEvent.change(screen.getByRole("combobox", { name: "Run on target" }), {
        target: { value: target.deviceId },
      });
    });
    await waitFor(() =>
      expect(
        (screen.getByRole("combobox", { name: "Run on target" }) as HTMLSelectElement)
          .value,
      ).toBe(target.deviceId),
    );
    await act(async () => {
      useRemoteTasks.setState({
        error: Object.assign(new Error("not linked"), {
          kind: "remote_space_unmapped",
          deviceId: "device-b",
          deviceName: "PC B",
          taskId: task.id,
          spacePath: SPACE,
        }),
      });
    });

    const banner = await screen.findByTestId("remote-dispatch-error");
    expect(banner.textContent).toContain("PC B");
    expect(banner.textContent).toContain("Settings → Sync");
  });
});
