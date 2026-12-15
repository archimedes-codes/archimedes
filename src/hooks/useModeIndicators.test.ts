import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";
import {
  resolveModeIndicator,
  useModeIndicators,
} from "./useModeIndicators";
import type { AppMode } from "../store/appMode";
import type { AppView } from "../lib/appView";
import { useSessions } from "../store/sessions";
import { useChat } from "../store/chat";
import { useScratchpad } from "../store/scratchpad";
import { useTaskAssistant } from "../store/taskAssistant";
import { usePermissions } from "../store/permissions";
import { useInteractive } from "../store/interactive";
import { useSubagents } from "../store/subagents";
import { resetStores } from "../test/resetStores";
import type { SessionInfo } from "../lib/tauri";

const makeSession = (sessionId: string, cwd = "/repo"): SessionInfo => ({
  sessionId,
  cwd,
  capabilities: {},
  archived: false,
  title: null,
});

beforeEach(() => {
  resetStores();
});

afterEach(() => {
  cleanup();
  resetStores();
});

describe("resolveModeIndicator", () => {
  it("prioritizes attention > working > null (two colours, two precedences)", () => {
    expect(
      resolveModeIndicator({
        actionNeeded: false,
        working: false,
        hasNotification: false,
      }),
    ).toBeNull();

    expect(
      resolveModeIndicator({
        actionNeeded: false,
        working: false,
        hasNotification: true,
      }),
    ).toBe("attention");

    expect(
      resolveModeIndicator({
        actionNeeded: false,
        working: true,
        hasNotification: true,
      }),
    ).toBe("working");

    expect(
      resolveModeIndicator({
        actionNeeded: true,
        working: true,
        hasNotification: true,
      }),
    ).toBe("attention");
  });
});

describe("useModeIndicators", () => {
  it("returns null for all modes when idle", () => {
    const { result } = renderHook(() => useModeIndicators("spaces", "workspace"));
    expect(result.current).toEqual({ spaces: null, chat: null });
  });

  it("reports working (green) for active turns in Spaces, Spaces Scratchpad, Task Assistant, Chat and Chat Scratchpad", () => {
    useSessions.setState({
      sessions: [makeSession("sp-1")],
      inTurn: {},
    });
    useScratchpad.setState({
      sessionsBySpace: { "/repo": makeSession("sp-pad") },
    });
    useTaskAssistant.setState({
      activeSessionBySpace: { "/repo": "sp-task" },
    });
    useChat.setState({
      sessions: [{ sessionId: "chat-1", createdAt: 1000, title: "Chat", archived: false }],
      scratchpadSession: makeSession("chat-pad", "/chat"),
    });

    const { result } = renderHook(() => useModeIndicators("spaces", "workspace"));
    expect(result.current).toEqual({ spaces: null, chat: null });

    act(() => {
      useSessions.setState({ inTurn: { "sp-1": true } });
    });
    expect(result.current).toEqual({ spaces: "working", chat: null });

    act(() => {
      useSessions.setState({ inTurn: { "sp-pad": true } });
    });
    expect(result.current.spaces).toBe("working");

    act(() => {
      useSessions.setState({ inTurn: { "sp-task": true } });
    });
    expect(result.current.spaces).toBe("working");

    act(() => {
      useSessions.setState({ inTurn: { "chat-1": true } });
    });
    expect(result.current.chat).toBe("working");

    act(() => {
      useSessions.setState({ inTurn: { "chat-pad": true } });
    });
    expect(result.current.chat).toBe("working");
  });

  it("reports attention over working for permission prompts, interactive asks, and child gates", () => {
    useSessions.setState({
      sessions: [makeSession("sp-1")],
      inTurn: { "sp-1": true, "chat-1": true },
    });
    useChat.setState({
      sessions: [{ sessionId: "chat-1", createdAt: 1000, title: "Chat", archived: false }],
    });

    const { result } = renderHook(() => useModeIndicators("spaces", "workspace"));
    expect(result.current).toEqual({ spaces: "working", chat: "working" });

    // Interactive ask on Spaces session overrides working.
    act(() => {
      useInteractive.setState({
        requests: {
          "sp-1": [
            {
              requestId: "req-1",
              method: "ask",
              source: "native",
              params: { question: "Proceed?" },
            },
          ],
        },
      });
    });
    expect(result.current.spaces).toBe("attention");
    expect(result.current.chat).toBe("working");

    // Permission prompt on Chat session overrides working.
    act(() => {
      usePermissions.setState({
        prompts: {
          "chat-1": [
            {
              requestId: "perm-1",
              toolTitle: "Run command",
              options: [],
            },
          ],
        },
      });
    });
    expect(result.current.chat).toBe("attention");

    // Clear direct prompts; a child subagent gate on Spaces still triggers action.
    act(() => {
      useInteractive.setState({ requests: {} });
      usePermissions.setState({ prompts: {} });
      useSubagents.setState({
        entries: {
          "child-1": {
            sessionId: "child-1",
            parentSessionId: "sp-1",
            agentName: "researcher",
            task: "Inspect codebase",
            status: "running",
            startedAt: 1000,
          },
        },
      });
      useInteractive.setState({
        requests: {
          "child-1": [
            {
              requestId: "child-req-1",
              method: "ask",
              source: "native",
              params: { question: "Child question?" },
            },
          ],
        },
      });
    });
    expect(result.current.spaces).toBe("attention");
  });

  it("sets attention (blue) when a session finishes while viewing another mode or Settings, and clears on return", () => {
    useSessions.setState({
      sessions: [makeSession("sp-1")],
      inTurn: { "sp-1": true },
    });
    useChat.setState({
      sessions: [{ sessionId: "chat-1", createdAt: 1000, title: "Chat", archived: false }],
    });

    const { result, rerender } = renderHook(
      ({ mode, view }: { mode: AppMode; view: AppView }) =>
        useModeIndicators(mode, view),
      { initialProps: { mode: "chat" as AppMode, view: "workspace" as AppView } },
    );

    expect(result.current.spaces).toBe("working");

    // Spaces session finishes while user is in Chat -> blue notification dot.
    // The finish is a REAL one: `turnCompleted` writes `inTurn` and
    // `stopReasons` in ONE store `set()`, and the dot rule is the `end_turn`
    // whitelist (issue #193), so the reason rides along with the fall.
    act(() => {
      useSessions.setState({ inTurn: {}, stopReasons: { "sp-1": "end_turn" } });
    });
    expect(result.current.spaces).toBe("attention");

    // Switching to Settings keeps Spaces notification visible.
    rerender({ mode: "chat", view: "settings" });
    expect(result.current.spaces).toBe("attention");

    // Switching into Spaces clears the notification immediately.
    rerender({ mode: "spaces", view: "workspace" });
    expect(result.current.spaces).toBeNull();

    // Leaving Spaces again does not resurrect the cleared notification.
    rerender({ mode: "chat", view: "workspace" });
    expect(result.current.spaces).toBeNull();

    // Finishing while ALREADY viewing that mode does NOT set a notification.
    act(() => {
      useSessions.setState({ inTurn: { "chat-1": true } });
    });
    expect(result.current.chat).toBe("working");
    act(() => {
      useSessions.setState({ inTurn: {} });
    });
    expect(result.current.chat).toBeNull();

    // Greptile #271: a turn that did NOT end in `end_turn` is not a finish.
    // The dot rule must use `attention.ts`'s `=== "end_turn"` WHITELIST (issue
    // #193), not a "the turn stopped" rule — a `cancelled` turn the user
    // Stop-ed, a `max_tokens` cut-off, and `max_turn_requests` all end with
    // `inTurn` falling, and the blue "finished" dot must not light for any
    // of them.
    for (const reason of ["cancelled", "max_tokens", "max_turn_requests", "error"] as const) {
      act(() => {
        useSessions.setState({ inTurn: { "sp-1": true }, stopReasons: {} });
      });
      act(() => {
        useSessions.setState({
          inTurn: {},
          stopReasons: { "sp-1": reason },
        });
      });
      expect(result.current.spaces).toBeNull();
    }

    // And the whitelist still lets a REAL finish through.
    act(() => {
      useSessions.setState({ inTurn: { "sp-1": true }, stopReasons: {} });
    });
    act(() => {
      useSessions.setState({
        inTurn: {},
        stopReasons: { "sp-1": "end_turn" },
      });
    });
    expect(result.current.spaces).toBe("attention");
  });
});
