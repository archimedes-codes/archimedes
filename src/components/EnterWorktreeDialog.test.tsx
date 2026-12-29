import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import EnterWorktreeDialog from "./EnterWorktreeDialog";
import * as tauri from "../lib/tauri";
import { resetStores } from "../test/resetStores";
import { useRemoteTarget } from "../store/remoteTarget";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    createSessionWorktree: vi.fn().mockResolvedValue({
      sessionId: "s1",
      cwd: "/tmp/worktrees/repo/session-one",
      branch: "feature/session-one",
      created: true,
      outsideSpace: true,
    }),
    changeSessionExecutionDirectory: vi.fn().mockResolvedValue({
      sessionId: "s1",
      cwd: "/tmp/worktrees/repo/session-one",
      outsideSpace: true,
    }),
  };
});

beforeEach(() => {
  resetStores();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.clearAllMocks();
});

describe("EnterWorktreeDialog", () => {
  it("creates or reuses first and never relocates silently", async () => {
    const onClose = vi.fn();
    render(
      <EnterWorktreeDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.change(screen.getByLabelText("Worktree name"), {
      target: { value: "session-one" },
    });
    fireEvent.change(screen.getByLabelText("Branch"), {
      target: { value: "feature/session-one" },
    });
    fireEvent.click(
      screen.getByRole("button", { name: "Create or reuse worktree" }),
    );
    await waitFor(() =>
      expect(tauri.createSessionWorktree).toHaveBeenCalledWith(
        "s1",
        "session-one",
        "feature/session-one",
      ),
    );
    expect(tauri.changeSessionExecutionDirectory).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(
      screen.getByRole("button", { name: "Enter worktree" }),
    ).toBeTruthy();
  });

  it("requires explicit outside-Space approval before entering", async () => {
    render(
      <EnterWorktreeDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={vi.fn()}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Create or reuse worktree" }),
    );
    const enter = (await screen.findByRole("button", {
      name: "Enter worktree",
    })) as HTMLButtonElement;
    expect(enter.disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox"));
    expect(enter.disabled).toBe(false);
    fireEvent.click(enter);
    await waitFor(() =>
      expect(tauri.changeSessionExecutionDirectory).toHaveBeenCalledWith(
        "s1",
        "/tmp/worktrees/repo/session-one",
        true,
      ),
    );
  });

  it("passes false when the returned worktree is inside the identity directory", async () => {
    vi.mocked(tauri.createSessionWorktree).mockResolvedValueOnce({
      sessionId: "s1",
      cwd: "/tmp/identity/nested",
      branch: "feature/session-one",
      created: false,
      outsideSpace: false,
    });
    render(
      <EnterWorktreeDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={vi.fn()}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Create or reuse worktree" }),
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Enter worktree" }),
    );
    await waitFor(() =>
      expect(tauri.changeSessionExecutionDirectory).toHaveBeenCalledWith(
        "s1",
        "/tmp/identity/nested",
        false,
      ),
    );
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("surfaces backend refusals and keeps the dialog open", async () => {
    vi.mocked(tauri.createSessionWorktree).mockRejectedValueOnce({
      kind: "command",
      message: "branch is already checked out elsewhere",
    });
    const onClose = vi.fn();
    render(
      <EnterWorktreeDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Create or reuse worktree" }),
    );
    expect(
      await screen.findByText("branch is already checked out elsewhere"),
    ).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
    expect(tauri.changeSessionExecutionDirectory).not.toHaveBeenCalled();
  });

  it("never offers local worktree creation on a Remote target", () => {
    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "remote", deviceId: "target-1", name: "Target" },
    }));
    render(
      <EnterWorktreeDialog
        sessionId="s1"
        identityCwd="/controller/identity"
        onClose={vi.fn()}
      />,
    );
    const create = screen.getByRole("button", {
      name: "Create or reuse worktree",
    }) as HTMLButtonElement;
    expect(create.disabled).toBe(true);
    expect(
      screen.getByText(/Worktree creation is local only/),
    ).toBeTruthy();
    expect(tauri.createSessionWorktree).not.toHaveBeenCalled();
    expect(tauri.changeSessionExecutionDirectory).not.toHaveBeenCalled();
  });
});
