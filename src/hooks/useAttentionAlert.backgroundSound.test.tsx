import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppView } from "../lib/appView";
import { useAttentionAlert } from "./useAttentionAlert";
import { useSessions } from "../store/sessions";
import { useSettings } from "../store/settings";
import { useScratchpad } from "../store/scratchpad";
import { resetStores } from "../test/resetStores";
import { playAlertSound, type SessionInfo } from "../lib/tauri";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    attentionArm: vi.fn(() => Promise.resolve(undefined)),
    attentionDisarm: vi.fn(() => Promise.resolve(undefined)),
    leverNotify: vi.fn(() => Promise.resolve({ queued: true, reason: "queued" })),
    playAlertSound: vi.fn(() => Promise.resolve(true)),
  };
});

function makeSession(sessionId: string, cwd = "/space/a"): SessionInfo {
  return {
    sessionId,
    cwd,
    capabilities: {},
    configOptions: [],
    archived: false,
    title: sessionId,
  };
}

function Harness({ view = "workspace" }: { view?: AppView }) {
  useAttentionAlert(view);
  return null;
}

describe("useAttentionAlert — background session sound notifications", () => {
  beforeEach(() => {
    resetStores();
    vi.mocked(playAlertSound).mockClear();
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    useSettings.setState({
      settings: {
        attentionAlertsEnabled: true,
        attentionAlertDelaySecs: 15,
        attentionAlertSound: "chime",
      },
    } as never);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("plays the configured alert sound immediately when a non-active session finishes", () => {
    useSessions.setState({
      sessions: [makeSession("s-active"), makeSession("s-bg", "/space/b")],
      activeSessionId: "s-active",
      inTurn: { "s-bg": true },
      messages: { "s-bg": [{ kind: "user", text: "hi", at: 1 }] },
    });

    render(<Harness view="workspace" />);
    expect(playAlertSound).not.toHaveBeenCalled();

    act(() => {
      useSessions.setState({
        inTurn: { "s-bg": false },
        stopReasons: { "s-bg": "end_turn" },
        messages: {
          "s-bg": [
            { kind: "user", text: "hi", at: 1 },
            { kind: "agent-text", messageId: "m-1", text: "done", at: 2 },
          ],
        },
      });
    });

    expect(playAlertSound).toHaveBeenCalledTimes(1);
    expect(playAlertSound).toHaveBeenCalledWith("chime");
  });

  it("stays silent when the actively viewed session finishes while focused", () => {
    useSessions.setState({
      sessions: [makeSession("s-active")],
      activeSessionId: "s-active",
      inTurn: { "s-active": true },
      messages: { "s-active": [{ kind: "user", text: "hi", at: 1 }] },
    });

    render(<Harness view="workspace" />);

    act(() => {
      useSessions.setState({
        inTurn: { "s-active": false },
        stopReasons: { "s-active": "end_turn" },
        messages: {
          "s-active": [
            { kind: "user", text: "hi", at: 1 },
            { kind: "agent-text", messageId: "m-1", text: "done", at: 2 },
          ],
        },
      });
    });

    expect(playAlertSound).not.toHaveBeenCalled();
  });

  it("plays when activeSessionId finishes while the user is on another tab (e.g. board)", () => {
    useSessions.setState({
      sessions: [makeSession("s-active")],
      activeSessionId: "s-active",
      inTurn: { "s-active": true },
      messages: { "s-active": [{ kind: "user", text: "hi", at: 1 }] },
    });

    render(<Harness view="board" />);

    act(() => {
      useSessions.setState({
        inTurn: { "s-active": false },
        stopReasons: { "s-active": "end_turn" },
        messages: {
          "s-active": [
            { kind: "user", text: "hi", at: 1 },
            { kind: "agent-text", messageId: "m-1", text: "done", at: 2 },
          ],
        },
      });
    });

    expect(playAlertSound).toHaveBeenCalledTimes(1);
    expect(playAlertSound).toHaveBeenCalledWith("chime");
  });

  it("plays when a background Space Scratchpad session finishes in another Space", () => {
    useSessions.setState({
      sessions: [makeSession("s-active", "/space/a")],
      activeSessionId: "s-active",
      activeSpacePath: "/space/a",
      inTurn: { "sp-b": true },
      messages: { "sp-b": [{ kind: "user", text: "hi", at: 1 }] },
    });
    useScratchpad.setState({
      sessionsBySpace: { "/space/b": makeSession("sp-b", "/space/b") },
    });

    render(<Harness view="workspace" />);

    act(() => {
      useSessions.setState({
        inTurn: { "sp-b": false },
        stopReasons: { "sp-b": "end_turn" },
        messages: {
          "sp-b": [
            { kind: "user", text: "hi", at: 1 },
            { kind: "agent-text", messageId: "m-1", text: "done", at: 2 },
          ],
        },
      });
    });

    expect(playAlertSound).toHaveBeenCalledTimes(1);
    expect(playAlertSound).toHaveBeenCalledWith("chime");
  });
});
