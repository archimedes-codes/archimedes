import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Message } from "../../lib/sessionTypes";
import { rewindTranscriptToUserMessage } from "../../store/transcriptRewind";
import { useSessions } from "../../store/sessions";
import { useTaskAssistant } from "../../store/taskAssistant";
import { useTasks } from "../../store/tasks";
import { resetStores } from "../../test/resetStores";
import TasksBoard from "../TasksBoard";
import TaskAssistantSidecar from "./TaskAssistantSidecar";

// The rewind is parked per test; this mocks the store helper, not the `lib/tauri`
// barrel, so the barrel mocker census is unaffected.
vi.mock("../../store/transcriptRewind", () => ({
  rewindTranscriptToUserMessage: vi.fn(),
}));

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

/**
 * Greptile #255 P1: a Task Assistant Resend or Edit that straddles a session switch
 * (or a Space switch — sessions are keyed per Space) must not write into the session
 * the user moved to, and a send must not overlap a rewind.
 */
describe("TaskAssistantSidecar — the rewind race (Greptile #255 P1)", () => {
  const rewind = vi.mocked(rewindTranscriptToUserMessage);

  function parkRewind(result: unknown): { settle: () => void } {
    let settle!: () => void;
    rewind.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = () => resolve(result as never);
        }),
    );
    return { settle: () => settle() };
  }

  function seedUserTurn(sessionId: string, text: string) {
    const user: Message = { kind: "user", text, at: 900 };
    useSessions.setState({
      messages: {
        [sessionId]: [user, { kind: "agent-text", messageId: "m", text: "ok", at: 901 }],
      },
      inTurn: {},
    });
    return user;
  }

  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("does not resend chat A's prompt into the session the user switched to mid-rewind", async () => {
    seedUserTurn("ta_A", "resend me");
    const sendPrompt = vi.fn().mockResolvedValue(undefined);
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_A" },
    });
    const parked = parkRewind({ rawText: "resend me", editableText: "resend me", resendText: "resend me", taskBlockRaw: null, images: undefined });

    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("resend-user-message"));
    await act(async () => {
      useTaskAssistant.setState({ activeSessionBySpace: { "/repo": "ta_B" } });
    });
    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });

    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("does not put chat A's edited prose into the composer after the user switched sessions", async () => {
    seedUserTurn("ta_A", "edit me");
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta_A" },
    });
    const parked = parkRewind({ rawText: "edit me", editableText: "edit me", resendText: "edit me", taskBlockRaw: null, images: undefined });

    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("edit-user-message"));
    await act(async () => {
      useTaskAssistant.setState({ activeSessionBySpace: { "/repo": "ta_B" } });
    });
    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });

    const textarea = screen.getByPlaceholderText("Ask Task Assistant…") as HTMLTextAreaElement;
    expect(textarea.value).toBe("");
  });

  it("does not put the edit into the composer after the user switched to another SPACE mid-rewind", async () => {
    seedUserTurn("ta_A", "edit me");
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta_A", "/other": "ta_X" },
    });
    const parked = parkRewind({ rawText: "edit me", editableText: "edit me", resendText: "edit me", taskBlockRaw: null, images: undefined });

    const { rerender } = render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("edit-user-message"));
    rerender(<TaskAssistantSidecar spacePath="/other" />);
    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });

    const textarea = screen.getByPlaceholderText("Ask Task Assistant…") as HTMLTextAreaElement;
    expect(textarea.value).toBe("");
  });

  it("refuses a submit and disables Send while a rewind is in flight", async () => {
    seedUserTurn("ta_A", "resend me");
    const sendPrompt = vi.fn().mockResolvedValue(undefined);
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_A" },
    });
    const parked = parkRewind({ rawText: "resend me", editableText: "resend me", resendText: "resend me", taskBlockRaw: null, images: undefined });

    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("resend-user-message"));
    const textarea = screen.getByPlaceholderText("Ask Task Assistant…");
    fireEvent.change(textarea, { target: { value: "follow-up" } });
    const send = screen.getByRole("button", { name: "Send message" }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: false });
    expect(sendPrompt).not.toHaveBeenCalled();

    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });
  });
});
