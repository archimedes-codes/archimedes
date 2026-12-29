import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { open as openFilePicker } from "@tauri-apps/plugin-dialog";
import {
  getBoard,
  inspectAttachedFile,
  readFileBytes,
  scratchpadClearSession,
  scratchpadEnsureSession,
  sendPrompt,
  type StageWithTasks,
  type TaskRow,
} from "../../lib/tauri";
import { useSessions } from "../../store/sessions";
import { useScratchpad } from "../../store/scratchpad";
import { useTasks } from "../../store/tasks";
import { resetStores } from "../../test/resetStores";
import ScratchpadWorkspace from "./ScratchpadWorkspace";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return {
    ...actual,
    getBoard: vi.fn(),
    inspectAttachedFile: vi.fn(),
    readFileBytes: vi.fn().mockResolvedValue(null),
    scratchpadClearSession: vi.fn(),
    scratchpadEnsureSession: vi.fn(),
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    cancelSession: vi.fn().mockResolvedValue(undefined),
    compactSession: vi.fn().mockResolvedValue(true),
    loadHistory: vi.fn().mockResolvedValue({ rows: [], hasMore: false, todos: null }),
  };
});

const session = {
  sessionId: "sp-race",
  cwd: "/tmp/my-space",
  capabilities: { loadSession: true, promptCapabilities: { image: true } },
  archived: false,
};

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
    spacePath: "/tmp/my-space",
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
        spacePath: "/tmp/my-space",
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

describe("ScratchpadWorkspace — attachment removal during mention expansion", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useSessions.setState({
      activeSpacePath: "/tmp/my-space",
    });
    useScratchpad.setState({
      sessionsBySpace: { "/tmp/my-space": session },
      resumedForSpace: { "/tmp/my-space": "sp-race" },
    });
    vi.mocked(scratchpadEnsureSession).mockResolvedValue(session);
    vi.mocked(scratchpadClearSession).mockResolvedValue(undefined);
    vi.mocked(sendPrompt).mockResolvedValue("end_turn");
  });

  afterEach(() => {
    resetStores();
  });

  async function stageFile() {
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
    render(<ScratchpadWorkspace />);
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
    await waitFor(() => {
      expect(screen.getByTestId("staged-file-attachment")).toBeTruthy();
    });
  }

  it("does not send a file removed while getBoard is pending", async () => {
    await stageFile();
    useTasks.setState({ boardsBySpace: {} });
    const board = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(board.promise);
    const composer = screen.getByLabelText("Scratchpad message");
    fireEvent.change(composer, { target: { value: "inspect #t12 " } });
    fireEvent.click(
      screen.getByRole("button", { name: "Remove file attachment stale.txt" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(getBoard).toHaveBeenCalled());

    await act(async () => {
      board.resolve(taskBoard());
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(sendPrompt).toHaveBeenCalledTimes(1);
    const sentText = vi.mocked(sendPrompt).mock.calls[0]![1] as string;
    expect(sentText).toContain("inspect #t12");
    expect(sentText).not.toContain("stale.txt");
    expect(sentText).not.toContain("<attached_file");
  });

  it("reconciles a removed image after the final mention-expansion await", async () => {
    vi.mocked(openFilePicker).mockResolvedValueOnce(["/tmp/stale.png"]);
    vi.mocked(readFileBytes).mockResolvedValueOnce([1, 2, 3]);
    render(<ScratchpadWorkspace />);
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Remove image attachment" })).toBeTruthy();
    });
    useTasks.setState({ boardsBySpace: {} });
    const board = deferred<StageWithTasks[]>();
    vi.mocked(getBoard).mockReturnValueOnce(board.promise);
    fireEvent.change(screen.getByLabelText("Scratchpad message"), {
      target: { value: "inspect #t12 " },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(getBoard).toHaveBeenCalled());

    fireEvent.click(screen.getByRole("button", { name: "Remove image attachment" }));
    await act(async () => {
      board.resolve(taskBoard());
      await new Promise((resolve) => setTimeout(resolve, 0));
    });

    expect(sendPrompt).toHaveBeenCalledTimes(1);
    expect(vi.mocked(sendPrompt).mock.calls[0]![2]).toBeUndefined();
    const sentText = vi.mocked(sendPrompt).mock.calls[0]![1] as string;
    expect(sentText).toContain("inspect #t12");
    expect(sentText).not.toContain("[image-1]");
  });
});
