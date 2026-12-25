import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";

import { RemoteSessionBadge } from "./RemoteSessionBadge";
import type { RemoteTaskSession } from "../lib/tauri";

const session: RemoteTaskSession = {
  taskId: "tsk_1",
  deviceId: "device-b",
  deviceName: "PC B",
  sessionId: "arch_remote",
  stageSlug: "research",
  status: "running",
  updatedAt: 1,
};

describe("RemoteSessionBadge", () => {
  it("stops propagation when opening a remote session", () => {
    const onOpen = vi.fn();
    const onParentClick = vi.fn();
    render(
      <div onClick={onParentClick}>
        <RemoteSessionBadge session={session} active={false} onOpen={onOpen} />
      </div>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Open remote session on PC B" }));

    expect(onOpen).toHaveBeenCalledWith(session);
    expect(onParentClick).not.toHaveBeenCalled();
  });
});
