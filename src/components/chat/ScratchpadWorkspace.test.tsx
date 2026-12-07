import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { resetStores } from "../../test/resetStores";
import { useSessions } from "../../store/sessions";
import { useScratchpad } from "../../store/scratchpad";
import ScratchpadWorkspace from "./ScratchpadWorkspace";

const mockStart = vi.fn();
const mockClear = vi.fn();
const mockPromote = vi.fn();
const mockSendPrompt = vi.fn();
const mockCancel = vi.fn();

vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return {
    ...actual,
    scratchpadStartSession: (...args: unknown[]) => mockStart(...args),
    scratchpadClearSession: (...args: unknown[]) => mockClear(...args),
    scratchpadPromoteSession: (...args: unknown[]) => mockPromote(...args),
    sendPrompt: (...args: unknown[]) => mockSendPrompt(...args),
    cancelSession: (...args: unknown[]) => mockCancel(...args),
  };
});

const stubSession = {
  sessionId: "sp-1",
  cwd: "/tmp/my-space",
  capabilities: { loadSession: true },
  configOptions: [],
  archived: false,
};

describe("ScratchpadWorkspace", () => {
  beforeEach(() => {
    resetStores();
    mockStart.mockReset();
    mockClear.mockReset();
    mockPromote.mockReset();
    mockSendPrompt.mockReset();
    mockCancel.mockReset();
    useSessions.setState({ activeSpacePath: "/tmp/my-space" });
  });

  afterEach(() => {
    resetStores();
  });

  it("starts a scratchpad lazily on first prompt and disables Save/Clear until active", async () => {
    mockStart.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ScratchpadWorkspace />);

    expect((screen.getByTestId("scratchpad-promote") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("scratchpad-clear") as HTMLButtonElement).disabled).toBe(true);

    const composer = screen.getByLabelText("Scratchpad message");
    fireEvent.change(composer, { target: { value: "quick check" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(mockStart).toHaveBeenCalledWith("/tmp/my-space");
      expect(mockSendPrompt).toHaveBeenCalledWith("sp-1", "quick check");
    });

    // The scratchpad session stays out of the regular sidebar session list.
    expect(useSessions.getState().sessions).toHaveLength(0);
    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]?.sessionId).toBe("sp-1");
  });

  it("promotes the scratchpad into a regular Session when Save as Session is clicked", async () => {
    mockPromote.mockResolvedValue("/tmp/my-space");
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });
    useSessions.setState({
      messages: {
        "sp-1": [{ kind: "user", text: "prototype idea", at: 1 }],
      },
    });
    const onPromoted = vi.fn();

    render(<ScratchpadWorkspace onPromotedToSession={onPromoted} />);

    fireEvent.click(screen.getByTestId("scratchpad-promote"));

    await waitFor(() => {
      expect(mockPromote).toHaveBeenCalledWith("sp-1");
      expect(onPromoted).toHaveBeenCalledTimes(1);
    });

    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]).toBeUndefined();
    expect(useSessions.getState().activeSessionId).toBe("sp-1");
    expect(useSessions.getState().sessions.map((s) => s.sessionId)).toContain("sp-1");
  });

  it("clears the scratchpad session and messages when Clear is clicked", async () => {
    mockClear.mockResolvedValue(undefined);
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });
    useSessions.setState({
      messages: {
        "sp-1": [{ kind: "user", text: "throwaway", at: 1 }],
      },
    });

    render(<ScratchpadWorkspace />);
    fireEvent.click(screen.getByTestId("scratchpad-clear"));

    await waitFor(() => {
      expect(mockClear).toHaveBeenCalledWith("sp-1");
    });

    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]).toBeUndefined();
    expect(useSessions.getState().messages["sp-1"]).toBeUndefined();
  });
});
