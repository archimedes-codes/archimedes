import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetStores } from "../test/resetStores";
import * as tauri from "../lib/tauri";
import { releaseUnseenTranscripts, useSessions } from "./sessions";
import { registerLiveTranscriptIdProvider } from "./transcriptPins";
import { useChat } from "./chat";
import { useScratchpad } from "./scratchpad";
import { useTaskAssistant } from "./taskAssistant";

vi.mock("../lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("../lib/tauri")>("../lib/tauri");
  return {
    ...actual,
    chatStartSession: vi.fn(),
    chatResumeSession: vi.fn(),
    chatListSessions: vi.fn(),
    chatEnsureScratchpadSession: vi.fn(),
    scratchpadEnsureSession: vi.fn(),
    scratchpadClearSession: vi.fn(),
    closeSession: vi.fn(),
    loadHistory: vi.fn(),
  };
});

function makeInfo(sessionId: string, cwd: string): tauri.SessionInfo {
  return {
    sessionId,
    cwd,
    capabilities: { loadSession: true },
    configOptions: [],
    archived: false,
  };
}

function userRow(sessionId: string, id: number, text: string): tauri.MessageRow {
  return {
    id,
    sessionId,
    kind: "user",
    messageKey: null,
    payloadJson: JSON.stringify({ text }),
    createdAt: 1000 + id,
  };
}

describe("live narrowed-tenant transcripts survive releaseUnseenTranscripts", () => {
  beforeEach(() => {
    resetStores();
    vi.clearAllMocks();
  });

  afterEach(() => {
    resetStores();
  });

  it("keeps live messages for a resumed Chat session across coding-session navigation (prot-paladin stale-history regression)", async () => {
    vi.mocked(tauri.chatResumeSession).mockResolvedValueOnce(
      makeInfo("prot-paladin", "/app-data/chat-workspace"),
    );
    vi.mocked(tauri.loadHistory).mockResolvedValueOnce({
      rows: [userRow("prot-paladin", 1, "old gear question")],
      hasMore: false,
      todos: null,
    });

    await useChat.getState().resumeSession("prot-paladin");

    // Newer turns stream into useSessions.messages after the resume.
    useSessions.setState((st) => ({
      messages: {
        ...st.messages,
        "prot-paladin": [
          { kind: "user", text: "new trinket question", at: 2000 },
          {
            kind: "agent-text",
            messageId: "m-new",
            text: "use the mitigation trinket",
            at: 2001,
          },
        ],
      },
    }));
    useSessions.getState().turnCompleted("prot-paladin", "end_turn");

    // Navigating to Spaces and opening a coding session triggers ADR 0073 eviction.
    releaseUnseenTranscripts("coding-session-1");

    // The live Chat session's newer messages must NOT be evicted — otherwise
    // returning to Chat mode renders only the stale resumedHistory snapshot.
    const surviving = useSessions.getState().messages["prot-paladin"];
    expect(surviving).toHaveLength(2);
    expect(surviving?.[0]).toMatchObject({
      kind: "user",
      text: "new trinket question",
    });

    // Once the user explicitly stops the idle Chat worker, it is no longer live
    // and eviction is free to reclaim its messages.
    vi.mocked(tauri.closeSession).mockResolvedValueOnce(undefined);
    await useChat.getState().stopSession("prot-paladin");
    releaseUnseenTranscripts("coding-session-1");
    expect(useSessions.getState().messages["prot-paladin"]).toBeUndefined();
  });

  it("keeps live messages for Chat Scratchpad across coding-session navigation", async () => {
    vi.mocked(tauri.chatEnsureScratchpadSession).mockResolvedValueOnce(
      makeInfo("chat-sp-1", "/app-data/chat-workspace"),
    );
    vi.mocked(tauri.loadHistory).mockResolvedValueOnce({
      rows: [],
      hasMore: false,
      todos: null,
    });

    await useChat.getState().ensureScratchpadSession();
    useSessions.setState((st) => ({
      messages: {
        ...st.messages,
        "chat-sp-1": [{ kind: "user", text: "draft idea in chat scratchpad", at: 3000 }],
      },
    }));

    releaseUnseenTranscripts("coding-session-1");

    expect(useSessions.getState().messages["chat-sp-1"]).toHaveLength(1);
    expect(useSessions.getState().messages["chat-sp-1"]?.[0]).toMatchObject({
      kind: "user",
      text: "draft idea in chat scratchpad",
    });
  });

  it("keeps live messages for Space Scratchpad across coding-session navigation", async () => {
    vi.mocked(tauri.scratchpadEnsureSession).mockResolvedValueOnce(
      makeInfo("space-sp-1", "/tmp/space-a"),
    );
    vi.mocked(tauri.loadHistory).mockResolvedValueOnce({
      rows: [],
      hasMore: false,
      todos: null,
    });

    await useScratchpad.getState().ensureSession("/tmp/space-a");
    useSessions.setState((st) => ({
      messages: {
        ...st.messages,
        "space-sp-1": [{ kind: "user", text: "prototype in space scratchpad", at: 4000 }],
      },
    }));

    // Space Scratchpad is NOT in useSessions.sessions (hidden from sidebar).
    expect(useSessions.getState().sessions).toHaveLength(0);

    releaseUnseenTranscripts("coding-session-1");

    expect(useSessions.getState().messages["space-sp-1"]).toHaveLength(1);
    expect(useSessions.getState().messages["space-sp-1"]?.[0]).toMatchObject({
      kind: "user",
      text: "prototype in space scratchpad",
    });
  });

  it("keeps live messages for Task Assistant across coding-session navigation", () => {
    useTaskAssistant.setState({
      activeSessionBySpace: { "/tmp/space-a": "ta-1" },
    });
    useSessions.setState((st) => ({
      messages: {
        ...st.messages,
        "ta-1": [{ kind: "user", text: "triage this backlog", at: 5000 }],
      },
    }));

    releaseUnseenTranscripts("coding-session-1");

    expect(useSessions.getState().messages["ta-1"]).toHaveLength(1);
    expect(useSessions.getState().messages["ta-1"]?.[0]).toMatchObject({
      kind: "user",
      text: "triage this backlog",
    });
  });

  it("unpins a provider when its unregister callback is invoked", () => {
    const unregister = registerLiveTranscriptIdProvider(() => ["custom-pin-1"]);
    useSessions.setState((st) => ({
      messages: {
        ...st.messages,
        "custom-pin-1": [{ kind: "user", text: "pinned", at: 6000 }],
      },
    }));

    releaseUnseenTranscripts("coding-session-1");
    expect(useSessions.getState().messages["custom-pin-1"]).toHaveLength(1);

    unregister();
    releaseUnseenTranscripts("coding-session-1");
    expect(useSessions.getState().messages["custom-pin-1"]).toBeUndefined();
  });
});
