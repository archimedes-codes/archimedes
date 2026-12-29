import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import SpaceSyncLinksCard from "./SpaceSyncLinksCard";
import {
  leverListSpaceLinks,
  leverSetSpaceSyncKey,
  type SpaceSyncLink,
} from "@/lib/tauri";
import { useRemoteTarget } from "@/store/remoteTarget";

vi.mock("@/lib/tauri", () => ({
  leverListSpaceLinks: vi.fn(),
  leverSetSpaceSyncKey: vi.fn(),
}));

const listMock = vi.mocked(leverListSpaceLinks);
const setMock = vi.mocked(leverSetSpaceSyncKey);

function link(overrides: Partial<SpaceSyncLink> = {}): SpaceSyncLink {
  return {
    spacePath: "/home/alice/work/shared",
    syncKey: "team-shared-key",
    gitRemote: null,
    isWorktree: false,
    updatedAt: 1,
    ...overrides,
  };
}

async function flush(): Promise<void> {
  await act(async () => {
    await Promise.resolve();
  });
}

describe("SpaceSyncLinksCard", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
    listMock.mockResolvedValue([link()]);
    setMock.mockResolvedValue(link());
  });

  it("loads links and edits a custom key", async () => {
    render(<SpaceSyncLinksCard />);
    await flush();

    expect(screen.getByText("team-shared-key")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Edit link" }));
    const input = screen.getByLabelText("Sync key for /home/alice/work/shared");
    fireEvent.change(input, { target: { value: "custom-key" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await flush();

    expect(setMock).toHaveBeenCalledWith("/home/alice/work/shared", "custom-key");
  });

  it("copies the current sync key", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });
    render(<SpaceSyncLinksCard />);
    await flush();

    fireEvent.click(
      screen.getByRole("button", { name: "Copy sync key for /home/alice/work/shared" }),
    );
    expect(writeText).toHaveBeenCalledWith("team-shared-key");
  });

  it("shows list errors even when there are no links", async () => {
    listMock.mockRejectedValue(new Error("sync links unavailable"));
    render(<SpaceSyncLinksCard />);
    await flush();

    expect(screen.getByText("sync links unavailable")).toBeTruthy();
  });

  it("shows link errors", async () => {
    setMock.mockRejectedValue(new Error("key already linked"));
    render(<SpaceSyncLinksCard />);
    await flush();

    fireEvent.click(screen.getByRole("button", { name: "Edit link" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await flush();

    expect(screen.getByText("key already linked")).toBeTruthy();
  });

  it("renders structured IPC error envelopes without [object Object] on list and save", async () => {
    listMock.mockRejectedValueOnce({
      kind: "remote_read_only",
      message: "lever_list_space_links is not available on a remote target",
    });
    const { unmount } = render(<SpaceSyncLinksCard />);
    await flush();

    expect(
      screen.getByText("lever_list_space_links is not available on a remote target"),
    ).toBeTruthy();
    expect(screen.queryByText("[object Object]")).toBeNull();
    unmount();

    listMock.mockResolvedValueOnce([link()]);
    setMock.mockRejectedValueOnce({
      kind: "lever_space_link_conflict",
      message: "sync key is already assigned to another Space",
    });
    render(<SpaceSyncLinksCard />);
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Edit link" }));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await flush();

    expect(
      screen.getByText("sync key is already assigned to another Space"),
    ).toBeTruthy();
    expect(screen.queryByText("[object Object]")).toBeNull();
  });

  it("does not call leverListSpaceLinks while a Remote target is active", async () => {
    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    }));
    const { container } = render(<SpaceSyncLinksCard />);
    await flush();

    expect(listMock).not.toHaveBeenCalled();
    expect(container.innerHTML).toBe("");
  });
});
