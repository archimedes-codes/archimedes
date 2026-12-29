import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { open as openFilePicker } from "@tauri-apps/plugin-dialog";
import {
  getBoard,
  inspectAttachedFile,
  readFileBytes,
  sendPrompt,
  type StageWithTasks,
  type TaskRow,
} from "../../lib/tauri";
import { useTaskAssistant } from "../../store/taskAssistant";
import { useTasks } from "../../store/tasks";
import { resetStores } from "../../test/resetStores";
import TaskAssistantSidecar from "./TaskAssistantSidecar";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return {
    ...actual,
    getBoard: vi.fn(),
    inspectAttachedFile: vi.fn(),
    readFileBytes: vi.fn().mockResolvedValue(null),
    sendPrompt: vi.fn().mockResolvedValue(undefined),
  };
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

function taskBoard(): StageWithTasks[] {
  const task: TaskRow = {
    id: "task-12",
    spacePath: "/repo",
    number: 12,
    title: "Ship it",
    body: null,
    specPath: null,
    stageSlug: "backlog",
    sortOrder: 0,
    createdAt: 1,
    updatedAt: 1,
    archived: false,
    tags: "",
  };
  return [
    {
      stage: {
        spacePath: "/repo",
        slug: "backlog",
        label: "Backlog",
        sortOrder: 0,
        onEnter: "none",
        onEnterSkill: null,
        nextSlugs: null,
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
  ];
}

describe("TaskAssistantSidecar — attachment removal during mention expansion", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta-race" },
    });
    useTasks.setState({ boardsBySpace: {} });
  });

  afterEach(() => {
    resetStores();
  });

  it("does not send a file removed while getBoard is pending", async () => {
    vi.mocked(openFilePicker).mockResolvedValueOnce(["/tmp/stale.txt"]);
    vi.mocked(inspectAttachedFile).mockResolvedValueOnce({
      path: "/tmp/stale.txt",
      name: "stale.txt",
      sizeBytes: 4,
      mimeType: "text/plain",
      kind: "text",
      textContent: "stale",
      truncated: false,
    });
    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
    await waitFor(() => {
      expect(screen.getByTestId("staged-file-attachment")).toBeTruthy();
    });
    const board = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(board.promise);
    fireEvent.change(screen.getByPlaceholderText(/Ask anything/), {
      target: { value: "inspect #t12 " },
    });
    fireEvent.keyDown(screen.getByPlaceholderText(/Ask anything/), {
      key: "Enter",
      shiftKey: false,
    });
    await waitFor(() => expect(getBoard).toHaveBeenCalled());

    fireEvent.click(
      screen.getByRole("button", { name: "Remove file attachment stale.txt" }),
    );
    await act(async () => {
      board.resolve(taskBoard());
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(sendPrompt).toHaveBeenCalledTimes(1);
    const sentText = vi.mocked(sendPrompt).mock.calls[0]![1] as string;
    expect(sentText).toContain("<taskmention");
    expect(sentText).not.toContain("stale.txt");
    expect(sentText).not.toContain("<attached_file");
  });

  it("reconciles a removed image after the final mention-expansion await", async () => {
    vi.mocked(openFilePicker).mockResolvedValueOnce(["/tmp/stale.png"]);
    vi.mocked(readFileBytes).mockResolvedValueOnce([1, 2, 3]);
    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Remove image attachment" })).toBeTruthy();
    });
    const board = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(board.promise);
    fireEvent.change(screen.getByPlaceholderText(/Ask anything/), {
      target: { value: "inspect #t12 " },
    });
    fireEvent.keyDown(screen.getByPlaceholderText(/Ask anything/), {
      key: "Enter",
      shiftKey: false,
    });
    await waitFor(() => expect(getBoard).toHaveBeenCalled());

    fireEvent.click(screen.getByRole("button", { name: "Remove image attachment" }));
    await act(async () => {
      board.resolve(taskBoard());
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(sendPrompt).toHaveBeenCalledTimes(1);
    expect(vi.mocked(sendPrompt).mock.calls[0]![2]).toBeUndefined();
    const sentText = vi.mocked(sendPrompt).mock.calls[0]![1] as string;
    expect(sentText).toContain("<taskmention");
    expect(sentText).not.toContain("[image-1]");
  });
});
