import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import ChangeExecutionDirectoryDialog from "./ChangeExecutionDirectoryDialog";
import * as tauri from "../lib/tauri";
import { resetStores } from "../test/resetStores";
import { useRemoteTarget } from "../store/remoteTarget";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    changeSessionExecutionDirectory: vi.fn().mockResolvedValue({
      sessionId: "s1",
      cwd: "/tmp/accepted",
      outsideSpace: false,
    }),
  };
});

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

beforeEach(() => {
  resetStores();
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  vi.clearAllMocks();
});

describe("ChangeExecutionDirectoryDialog", () => {
  it("changes a typed directory without changing identity cwd", async () => {
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={vi.fn()}
      />,
    );
    const input = screen.getByPlaceholderText("/path/to/project");
    fireEvent.change(input, { target: { value: "/tmp/identity/accepted" } });
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    await waitFor(() =>
      expect(tauri.changeSessionExecutionDirectory).toHaveBeenCalledWith(
        "s1",
        "/tmp/identity/accepted",
        false,
      ),
    );
  });

  it("uses the directory picker result", async () => {
    const { open } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(open).mockResolvedValue("/tmp/picked");
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Browse…" }));
    await waitFor(() => expect(screen.getByDisplayValue("/tmp/picked")).toBeTruthy());
  });

  it("requires inline approval for an outside directory", async () => {
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={vi.fn()}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("/path/to/project"), {
      target: { value: "/tmp/outside" },
    });
    const change = screen.getByRole("button", { name: "Change directory" }) as HTMLButtonElement;
    expect(change.disabled).toBe(true);
    fireEvent.click(screen.getByRole("checkbox"));
    expect(change.disabled).toBe(false);
    fireEvent.click(change);
    await waitFor(() =>
      expect(tauri.changeSessionExecutionDirectory).toHaveBeenCalledWith(
        "s1",
        "/tmp/outside",
        true,
      ),
    );
  });

  it("submits a target-relative path in remote mode without a controller path", async () => {
    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "remote", deviceId: "target-1", name: "Target" },
    }));
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/controller/identity"
        onClose={vi.fn()}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("nested/work"), {
      target: { value: "nested/work" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    await waitFor(() =>
      expect(tauri.changeSessionExecutionDirectory).toHaveBeenCalledWith(
        "s1",
        null,
        false,
        "nested/work",
      ),
    );
  });

  it("submits the Space root as an empty relative path in remote mode", async () => {
    useRemoteTarget.setState((state) => ({
      ...state,
      activeTarget: { kind: "remote", deviceId: "target-1", name: "Target" },
    }));
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/controller/identity"
        onClose={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    await waitFor(() =>
      expect(tauri.changeSessionExecutionDirectory).toHaveBeenCalledWith(
        "s1",
        null,
        false,
        "",
      ),
    );
  });

  it("exposes approval after an outside-Space refusal keeps the dialog open", async () => {
    vi.mocked(tauri.changeSessionExecutionDirectory).mockRejectedValueOnce({
      kind: "approval_required",
      message: "execution directory is outside the session Space; approval is required",
    });
    const onClose = vi.fn();
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("/path/to/project"), {
      target: { value: "/tmp/identity/../outside" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    expect(await screen.findByText(/approval is required/)).toBeTruthy();
    const approval = screen.getByRole("checkbox") as HTMLInputElement;
    expect(approval).toBeTruthy();
    fireEvent.click(approval);
    const change = screen.getByRole("button", { name: "Change directory" }) as HTMLButtonElement;
    expect(change.disabled).toBe(false);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("exposes approval on kind approval_required even when the backend message is reworded", async () => {
    vi.mocked(tauri.changeSessionExecutionDirectory).mockRejectedValueOnce({
      kind: "approval_required",
      message: "target directory requires explicit operator confirmation",
    });
    const onClose = vi.fn();
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("/path/to/project"), {
      target: { value: "/tmp/identity/symlink-out" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    expect(
      await screen.findByText("target directory requires explicit operator confirmation"),
    ).toBeTruthy();
    expect(screen.getByRole("checkbox")).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("does NOT expose approval when prose mentions outside the session Space with kind command", async () => {
    vi.mocked(tauri.changeSessionExecutionDirectory).mockRejectedValueOnce({
      kind: "command",
      message: "execution directory is outside the session Space; approval is required",
    });
    const onClose = vi.fn();
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("/path/to/project"), {
      target: { value: "/tmp/identity/nested" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    expect(await screen.findByText(/outside the session Space/)).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("cancels without invoking the command", () => {
    const onClose = vi.fn();
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalled();
    expect(tauri.changeSessionExecutionDirectory).not.toHaveBeenCalled();
  });

  it("shows an IPC error and keeps the dialog open", async () => {
    vi.mocked(tauri.changeSessionExecutionDirectory).mockRejectedValueOnce("restart failed");
    const onClose = vi.fn();
    render(
      <ChangeExecutionDirectoryDialog
        sessionId="s1"
        identityCwd="/tmp/identity"
        onClose={onClose}
      />,
    );
    fireEvent.change(screen.getByPlaceholderText("/path/to/project"), {
      target: { value: "/tmp/identity/accepted" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Change directory" }));
    expect(await screen.findByText("restart failed")).toBeTruthy();
    expect(onClose).not.toHaveBeenCalled();
  });
});
