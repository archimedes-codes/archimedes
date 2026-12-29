// @vitest-environment jsdom
import { useState } from "react";
import { beforeEach, describe, expect, it } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import type { AppView } from "../lib/appView";
import { useNavigationMemory } from "../store/navigationMemory";
import { useSessions } from "../store/sessions";
import { useNavigationMemorySync } from "./useNavigationMemory";
import { resetStores } from "../test/resetStores";

function Harness({ isRemoteTarget = false }: { isRemoteTarget?: boolean }) {
  const [view, setView] = useState<AppView>("workspace");
  const activeSpacePath = useSessions((s) => s.activeSpacePath);
  useNavigationMemorySync({ view, setView, isRemoteTarget });
  return (
    <div>
      <span data-testid="view">{view}</span>
      <span data-testid="space">{activeSpacePath ?? "none"}</span>
      <button onClick={() => setView("workflows")}>Workflows</button>
      <button onClick={() => setView("board")}>Tasks</button>
      <button onClick={() => setView("scratchpad")}>New Session</button>
      <button onClick={() => setView("workspace")}>Workspace</button>
      <button
        onClick={() =>
          setView((c) =>
            c === "settings"
              ? useNavigationMemory.getState().viewBeforeSettings
              : "settings",
          )
        }
      >
        Toggle Settings
      </button>
    </div>
  );
}

describe("useNavigationMemorySync", () => {
  beforeEach(() => {
    resetStores();
  });

  it("remembers per-Space views across Space switches (Space A workflows -> Space B workspace -> Space A workflows)", () => {
    useSessions.setState({
      spaces: [
        { path: "/a", createdAt: 1, lastOpenedAt: 1, trusted: true },
        { path: "/b", createdAt: 2, lastOpenedAt: 2, trusted: true },
      ],
      activeSpacePath: "/a",
      activeSessionId: "s-a1",
      sessions: [
        { sessionId: "s-a1", cwd: "/a", capabilities: {}, archived: false },
        { sessionId: "s-b1", cwd: "/b", capabilities: {}, archived: false },
      ],
    });

    render(<Harness />);
    expect(screen.getByTestId("view").textContent).toBe("workspace");

    // Open Workflow editor in Space A.
    fireEvent.click(screen.getByRole("button", { name: "Workflows" }));
    expect(screen.getByTestId("view").textContent).toBe("workflows");

    // Switch to Space B -> lands on Space B's session workspace.
    act(() => {
      useSessions.getState().selectSpace("/b");
    });
    expect(screen.getByTestId("space").textContent).toBe("/b");
    expect(screen.getByTestId("view").textContent).toBe("workspace");

    // Switch back to Space A -> restores Space A's Workflow editor!
    act(() => {
      useSessions.getState().selectSpace("/a");
    });
    expect(screen.getByTestId("space").textContent).toBe("/a");
    expect(screen.getByTestId("view").textContent).toBe("workflows");
  });

  it("restores the prior view when toggling Settings off", () => {
    useSessions.setState({
      spaces: [{ path: "/a", createdAt: 1, lastOpenedAt: 1, trusted: true }],
      activeSpacePath: "/a",
    });

    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: "Workflows" }));
    expect(screen.getByTestId("view").textContent).toBe("workflows");

    fireEvent.click(screen.getByRole("button", { name: "Toggle Settings" }));
    expect(screen.getByTestId("view").textContent).toBe("settings");

    fireEvent.click(screen.getByRole("button", { name: "Toggle Settings" }));
    expect(screen.getByTestId("view").textContent).toBe("workflows");
  });

  it("switches workspace to New Session (scratchpad) when openScratchpadNonce fires", () => {
    useSessions.setState({
      spaces: [{ path: "/a", createdAt: 1, lastOpenedAt: 1, trusted: true }],
      activeSpacePath: "/a",
    });

    render(<Harness />);
    expect(screen.getByTestId("view").textContent).toBe("workspace");

    act(() => {
      useNavigationMemory.getState().requestOpenScratchpad("/a");
    });
    expect(screen.getByTestId("view").textContent).toBe("scratchpad");
  });
});
