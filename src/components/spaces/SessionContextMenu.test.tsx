import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

vi.mock("../../lib/tauri", () => ({
  remoteListTargets: vi.fn(),
  sendSessionToRemote: vi.fn(),
}));

import { remoteListTargets, sendSessionToRemote } from "../../lib/tauri";
import { useRemoteTarget } from "../../store/remoteTarget";
import { resetStores } from "../../test/resetStores";
import { SessionContextMenu } from "./SessionContextMenu";

const PEER_A = {
  deviceId: "dev-desktop",
  name: "Workstation",
  lanAddrs: ["192.168.1.20:43210"],
  will: "offline",
  expiresAt: "2026-12-30T12:00:00Z",
  isSelf: false,
};

const PEER_B = {
  deviceId: "dev-laptop",
  name: "MacBook",
  lanAddrs: ["192.168.1.21:43210"],
  will: "offline",
  expiresAt: "2026-12-30T12:00:00Z",
  isSelf: false,
};

describe("SessionContextMenu", () => {
  beforeEach(() => {
    resetStores();
    vi.clearAllMocks();
    vi.mocked(remoteListTargets).mockResolvedValue({ targets: [PEER_A, PEER_B] });
    vi.mocked(sendSessionToRemote).mockResolvedValue({
      deviceId: PEER_A.deviceId,
      deviceName: PEER_A.name,
      sessionId: "sess-1",
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("opens on right-click with Stop, Archive, and the Send session to flyout when peers are visible", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "local" },
      targets: [PEER_A, PEER_B],
    });
    const onStop = vi.fn();
    const onArchive = vi.fn();

    render(
      <SessionContextMenu
        sessionId="sess-1"
        isLive={true}
        onStop={onStop}
        onArchive={onArchive}
      >
        <div role="button">My Session</div>
      </SessionContextMenu>,
    );

    fireEvent.contextMenu(screen.getByRole("button", { name: "My Session" }));

    expect(await screen.findByText("Stop")).toBeTruthy();
    expect(screen.getByText("Archive")).toBeTruthy();
    const sendTrigger = screen.getByRole("menuitem", {
      name: "Send session to",
    });
    expect(sendTrigger).toBeTruthy();

    // Open the flyout submenu and pick Workstation.
    fireEvent.click(sendTrigger);
    const workstation = await screen.findByText("Workstation");
    expect(screen.getByText("MacBook")).toBeTruthy();

    fireEvent.click(workstation);
    await waitFor(() => {
      expect(sendSessionToRemote).toHaveBeenCalledWith("sess-1", "dev-desktop");
    });
  });

  it("omits Send session to when no other devices are visible", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "local" },
      targets: [],
    });
    vi.mocked(remoteListTargets).mockResolvedValue({ targets: [] });

    render(
      <SessionContextMenu sessionId="sess-1" onArchive={vi.fn()}>
        <div role="button">Solo Session</div>
      </SessionContextMenu>,
    );

    fireEvent.contextMenu(screen.getByRole("button", { name: "Solo Session" }));
    expect(await screen.findByText("Archive")).toBeTruthy();
    expect(screen.queryByText("Send session to")).toBeNull();
  });
});
