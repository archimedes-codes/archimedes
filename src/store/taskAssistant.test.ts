import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetStores } from "../test/resetStores";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("../lib/tauri")>(
    "../lib/tauri",
  );
  return {
    ...actual,
    taskAssistantStartSession: vi.fn(),
    taskAssistantResumeSession: vi.fn(),
    taskAssistantListSessions: vi.fn(),
    loadHistory: vi.fn(),
    sendPrompt: vi.fn(),
  };
});

import * as tauri from "../lib/tauri";
import { useSessions } from "./sessions";
import { useTaskAssistant } from "./taskAssistant";

const mockStart = vi.mocked(tauri.taskAssistantStartSession);
const mockResume = vi.mocked(tauri.taskAssistantResumeSession);
const mockList = vi.mocked(tauri.taskAssistantListSessions);
const mockLoadHistory = vi.mocked(tauri.loadHistory);
const mockSendPrompt = vi.mocked(tauri.sendPrompt);

function makeSessionInfo(sessionId: string, cwd: string): tauri.SessionInfo {
  return {
    sessionId,
    cwd,
    capabilities: {},
    archived: false,
    title: null,
    costUsd: null,
  };
}

describe("useTaskAssistant", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  it("opens and toggles the sidecar flag", () => {
    expect(useTaskAssistant.getState().sidecarOpen).toBe(false);
    useTaskAssistant.getState().toggleSidecar();
    expect(useTaskAssistant.getState().sidecarOpen).toBe(true);
    useTaskAssistant.getState().setSidecarOpen(false);
    expect(useTaskAssistant.getState().sidecarOpen).toBe(false);
  });

  it("loads and starts sessions per Space independently", async () => {
    mockStart.mockResolvedValueOnce(makeSessionInfo("ta_a1", "/repo-a"));
    mockList.mockResolvedValueOnce([
      {
        sessionId: "ta_a1",
        spacePath: "/repo-a",
        createdAt: 1000,
        title: null,
      },
    ]);
    mockStart.mockResolvedValueOnce(makeSessionInfo("ta_b1", "/repo-b"));
    mockList.mockResolvedValueOnce([
      {
        sessionId: "ta_b1",
        spacePath: "/repo-b",
        createdAt: 2000,
        title: "Plan B",
      },
    ]);

    const idA = await useTaskAssistant.getState().startSession("/repo-a");
    const idB = await useTaskAssistant.getState().startSession("/repo-b");

    expect(idA).toBe("ta_a1");
    expect(idB).toBe("ta_b1");
    expect(useTaskAssistant.getState().activeSessionBySpace["/repo-a"]).toBe(
      "ta_a1",
    );
    expect(useTaskAssistant.getState().activeSessionBySpace["/repo-b"]).toBe(
      "ta_b1",
    );
    expect(useTaskAssistant.getState().sessionsBySpace["/repo-a"]).toHaveLength(
      1,
    );
    expect(useTaskAssistant.getState().sessionsBySpace["/repo-b"]).toHaveLength(
      1,
    );
  });

  it("auto-starts a session on first sendPrompt and records user message + turn lifecycle", async () => {
    mockStart.mockResolvedValueOnce(makeSessionInfo("ta_1", "/repo-a"));
    mockList.mockResolvedValueOnce([
      {
        sessionId: "ta_1",
        spacePath: "/repo-a",
        createdAt: 1000,
        title: null,
      },
    ]);
    let resolveTurn!: (reason: tauri.StopReason) => void;
    mockSendPrompt.mockReturnValueOnce(
      new Promise<tauri.StopReason>((r) => {
        resolveTurn = r;
      }),
    );

    await useTaskAssistant
      .getState()
      .sendPrompt("/repo-a", "Help me scope an auth ticket");

    expect(mockStart).toHaveBeenCalledWith("/repo-a");
    expect(mockSendPrompt).toHaveBeenCalledWith(
      "ta_1",
      "Help me scope an auth ticket",
    );
    expect(useSessions.getState().inTurn["ta_1"]).toBe(true);
    expect(useSessions.getState().messages["ta_1"]).toHaveLength(1);
    expect(useSessions.getState().messages["ta_1"]?.[0]).toMatchObject({
      kind: "user",
      text: "Help me scope an auth ticket",
    });

    resolveTurn("end_turn");
    await vi.waitFor(() => {
      expect(useSessions.getState().inTurn["ta_1"]).toBe(false);
    });
  });

  it("resumes a past session and hydrates its transcript history", async () => {
    mockResume.mockResolvedValueOnce(makeSessionInfo("ta_old", "/repo-a"));
    mockLoadHistory.mockResolvedValueOnce({
      rows: [
        {
          id: 1,
          sessionId: "ta_old",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "What is in Backlog?" }),
          createdAt: 1000,
        },
      ],
      hasMore: false,
      todos: null,
    });

    await useTaskAssistant.getState().resumeSession("/repo-a", "ta_old");

    expect(mockResume).toHaveBeenCalledWith("ta_old");
    expect(mockLoadHistory).toHaveBeenCalledWith("ta_old");
    expect(useTaskAssistant.getState().activeSessionBySpace["/repo-a"]).toBe(
      "ta_old",
    );
    expect(useTaskAssistant.getState().resumedHistory["ta_old"]).toHaveLength(
      1,
    );
  });

  it("captures errors per Space when startSession fails", async () => {
    mockStart.mockRejectedValueOnce({
      kind: "command",
      message: "no models configured",
    });

    const id = await useTaskAssistant.getState().startSession("/repo-a");
    expect(id).toBeNull();
    expect(useTaskAssistant.getState().errorBySpace["/repo-a"]).toContain(
      "no models configured",
    );
  });
});
