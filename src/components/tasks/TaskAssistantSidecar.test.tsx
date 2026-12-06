import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useSessions } from "../../store/sessions";
import { useTaskAssistant } from "../../store/taskAssistant";
import { useTasks } from "../../store/tasks";
import { resetStores } from "../../test/resetStores";
import TasksBoard from "../TasksBoard";
import TaskAssistantSidecar from "./TaskAssistantSidecar";

describe("TaskAssistantSidecar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders bg-chat island, loads per-Space sessions on mount, switches/starts sessions, and closes sidecar", () => {
    const loadSessions = vi.fn().mockResolvedValue(undefined);
    const startSession = vi.fn().mockResolvedValue("ta_new");
    const resumeSession = vi.fn().mockResolvedValue(undefined);

    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions,
      startSession,
      resumeSession,
      sessionsBySpace: {
        "/repo": [
          {
            sessionId: "ta_sess_1",
            spacePath: "/repo",
            createdAt: 1_700_000_000_000,
            title: "Plan auth epic",
          },
          {
            sessionId: "ta_sess_2",
            spacePath: "/repo",
            createdAt: 1_700_000_050_000,
            title: null,
          },
        ],
      },
    });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    const island = screen.getByTestId("task-assistant-sidecar");
    expect(island.className).toContain("bg-chat");
    expect(island.style.width).toBe("400px");
    expect(screen.getByText("Task Assistant")).toBeTruthy();
    expect(loadSessions).toHaveBeenCalledWith("/repo");

    const switcher = screen.getByRole("combobox", {
      name: /Task Assistant sessions/i,
    });
    fireEvent.click(switcher);
    expect(screen.getByRole("option", { name: "Plan auth epic" })).toBeTruthy();
    fireEvent.click(screen.getByRole("option", { name: /ta_sess_2/i }));
    expect(resumeSession).toHaveBeenCalledWith("/repo", "ta_sess_2");

    fireEvent.click(screen.getByRole("button", { name: /New Session/i }));
    expect(startSession).toHaveBeenCalledWith("/repo");

    fireEvent.click(
      screen.getByRole("button", { name: /Close Task Assistant/i }),
    );
    expect(useTaskAssistant.getState().sidecarOpen).toBe(false);
  });

  it("sends prompt on Enter and renders live messages + error banner", () => {
    const loadSessions = vi.fn().mockResolvedValue(undefined);
    const sendPrompt = vi.fn().mockResolvedValue(undefined);

    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions,
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_1" },
      errorBySpace: { "/repo": "provider unreachable" },
    });
    useSessions.setState({
      messages: {
        ta_1: [
          {
            kind: "user",
            text: "List our backlog",
            at: 1000,
          },
        ],
      },
    });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    expect(screen.getByText("List our backlog")).toBeTruthy();
    expect(screen.getByText("provider unreachable")).toBeTruthy();

    const textarea = screen.getByPlaceholderText("Ask Task Assistant…");
    fireEvent.change(textarea, {
      target: { value: "Draft a ticket for caching" },
    });
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: false });

    expect(sendPrompt).toHaveBeenCalledWith(
      "/repo",
      "Draft a ticket for caching",
    );
  });

  it("toggles TaskAssistantSidecar from TasksBoard header button and ⌘J / Ctrl+J", () => {
    const loadSessions = vi.fn().mockResolvedValue(undefined);
    useSessions.setState({ activeSpacePath: "/repo" });
    useTasks.setState({
      load: vi.fn().mockResolvedValue(undefined),
      boardsBySpace: { "/repo": [] },
    });
    useTaskAssistant.setState({ loadSessions });

    render(<TasksBoard />);
    expect(screen.queryByTestId("task-assistant-sidecar")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Task Assistant" }));
    expect(screen.getByTestId("task-assistant-sidecar")).toBeTruthy();

    fireEvent.keyDown(window, { key: "j", metaKey: true });
    expect(screen.queryByTestId("task-assistant-sidecar")).toBeNull();

    fireEvent.keyDown(window, { key: "j", ctrlKey: true });
    expect(screen.getByTestId("task-assistant-sidecar")).toBeTruthy();
  });
});
