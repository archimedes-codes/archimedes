import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { act, cleanup, renderHook } from "@testing-library/react";
import { useSpaceTabIndicators } from "./useSpaceTabIndicators";
import { useModeIndicators } from "./useModeIndicators";
import { useSessions } from "../store/sessions";
import { useScratchpad } from "../store/scratchpad";
import { useTaskAssistant } from "../store/taskAssistant";
import { usePermissions } from "../store/permissions";
import { useInteractive } from "../store/interactive";
import { useSubagents } from "../store/subagents";
import { resetStores } from "../test/resetStores";
import { makeSpaceRow } from "../test/fixtures";
import type { SessionInfo } from "../lib/tauri";

const makeSession = (sessionId: string, cwd: string): SessionInfo => ({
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

describe("useSpaceTabIndicators", () => {
  it("returns null per space when all sessions are idle", () => {
    useSessions.setState({
      spaces: [makeSpaceRow({ path: "/w/alpha" }), makeSpaceRow({ path: "/w/beta" })],
      activeSpacePath: "/w/alpha",
      sessions: [makeSession("s-alpha", "/w/alpha")],
    });

    const { result } = renderHook(() => useSpaceTabIndicators());
    expect(result.current).toEqual({ "/w/alpha": null, "/w/beta": null });
  });

  it("reports working (green) for regular, Scratchpad, and Task Assistant sessions per space", () => {
    useSessions.setState({
      spaces: [makeSpaceRow({ path: "/w/alpha" }), makeSpaceRow({ path: "/w/beta" })],
      activeSpacePath: "/w/alpha",
      sessions: [makeSession("s-alpha", "/w/alpha")],
    });
    useScratchpad.setState({
      sessionsBySpace: { "/w/beta": makeSession("pad-beta", "/w/beta") },
    });
    useTaskAssistant.setState({
      activeSessionBySpace: { "/w/beta": "task-beta" },
    });

    const { result } = renderHook(() => useSpaceTabIndicators());

    act(() => {
      useSessions.setState({ inTurn: { "s-alpha": true } });
    });
    expect(result.current["/w/alpha"]).toBe("working");
    expect(result.current["/w/beta"]).toBeNull();

    act(() => {
      useSessions.setState({ inTurn: { "pad-beta": true } });
    });
    expect(result.current["/w/beta"]).toBe("working");

    act(() => {
      useSessions.setState({ inTurn: { "task-beta": true } });
    });
    expect(result.current["/w/beta"]).toBe("working");
  });

  it("reports action (orange) over working for permission prompts, interactive asks, and child gates", () => {
    useSessions.setState({
      spaces: [makeSpaceRow({ path: "/w/alpha" }), makeSpaceRow({ path: "/w/beta" })],
      activeSpacePath: "/w/alpha",
      sessions: [
        makeSession("s-alpha", "/w/alpha"),
        makeSession("s-beta", "/w/beta"),
      ],
      inTurn: { "s-alpha": true, "s-beta": true },
    });

    const { result } = renderHook(() => useSpaceTabIndicators());
    expect(result.current).toEqual({
      "/w/alpha": "working",
      "/w/beta": "working",
    });

    act(() => {
      usePermissions.setState({
        prompts: {
          "s-alpha": [{ requestId: "p-1", toolTitle: "bash", options: [] }],
        },
      });
    });
    expect(result.current["/w/alpha"]).toBe("action");
    expect(result.current["/w/beta"]).toBe("working");

    act(() => {
      usePermissions.setState({ prompts: {} });
      useSubagents.setState({
        entries: {
          "child-beta": {
            sessionId: "child-beta",
            parentSessionId: "s-beta",
            agentName: "researcher",
            task: "Check",
            status: "running",
            startedAt: 1000,
          },
        },
      });
      useInteractive.setState({
        requests: {
          "child-beta": [
            {
              requestId: "r-1",
              method: "ask",
              source: "native",
              params: { question: "Continue?" },
            },
          ],
        },
      });
    });
    expect(result.current["/w/alpha"]).toBe("working");
    expect(result.current["/w/beta"]).toBe("action");
  });

  it("marks inactive spaces as notification (blue) on turn end and clears when selected, without marking the active space", () => {
    useSessions.setState({
      spaces: [makeSpaceRow({ path: "/w/alpha" }), makeSpaceRow({ path: "/w/beta" })],
      activeSpacePath: "/w/alpha",
      sessions: [
        makeSession("s-alpha", "/w/alpha"),
        makeSession("s-beta", "/w/beta"),
      ],
      inTurn: { "s-alpha": true, "s-beta": true },
    });

    const { result } = renderHook(() => useSpaceTabIndicators());
    expect(result.current).toEqual({
      "/w/alpha": "working",
      "/w/beta": "working",
    });

    // Both finish while alpha is active: alpha clears directly, beta turns blue.
    // The finish is a REAL one — `stopReasons` rides the fall in the same store
    // write `turnCompleted` makes, and the dot rule is the `end_turn`
    // whitelist (issue #193).
    act(() => {
      useSessions.setState({
        inTurn: {},
        stopReasons: { "s-alpha": "end_turn", "s-beta": "end_turn" },
      });
    });
    expect(result.current["/w/alpha"]).toBeNull();
    expect(result.current["/w/beta"]).toBe("notification");

    // Selecting beta clears its blue notification immediately.
    act(() => {
      useSessions.setState({ activeSpacePath: "/w/beta" });
    });
    expect(result.current["/w/beta"]).toBeNull();

    // Switching back to alpha does not resurrect beta's cleared notification.
    act(() => {
      useSessions.setState({ activeSpacePath: "/w/alpha" });
    });
    expect(result.current["/w/beta"]).toBeNull();
  });

  it("retains a blue notification for a Space that finished while the user was in Chat mode until that Space is selected", () => {
    useSessions.setState({
      spaces: [makeSpaceRow({ path: "/w/alpha" }), makeSpaceRow({ path: "/w/beta" })],
      activeSpacePath: "/w/alpha",
      sessions: [makeSession("s-beta", "/w/beta")],
      inTurn: { "s-beta": true },
    });

    // User is in Chat mode (SpaceTabs is unmounted; only useModeIndicators is mounted in App).
    const modeHook = renderHook(() => useModeIndicators("chat", "workspace"));
    expect(modeHook.result.current.spaces).toBe("working");

    // beta finishes while user is in Chat — a REAL finish, `end_turn` riding
    // the same store write (issue #193's whitelist).
    act(() => {
      useSessions.setState({ inTurn: {}, stopReasons: { "s-beta": "end_turn" } });
    });
    expect(modeHook.result.current.spaces).toBe("notification");

    // User switches back to Spaces (activeSpacePath is still /w/alpha) and SpaceTabs mounts.
    const tabsHook = renderHook(() => useSpaceTabIndicators());
    expect(tabsHook.result.current["/w/beta"]).toBe("notification");
    expect(tabsHook.result.current["/w/alpha"]).toBeNull();

    // Clicking beta clears it.
    act(() => {
      useSessions.setState({ activeSpacePath: "/w/beta" });
    });
    expect(tabsHook.result.current["/w/beta"]).toBeNull();
  });
});
