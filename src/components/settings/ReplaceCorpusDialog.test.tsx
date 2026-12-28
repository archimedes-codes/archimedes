import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { leverReplaceCorpus } from "@/lib/tauri";
import ReplaceCorpusDialog from "./ReplaceCorpusDialog";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return { ...actual, leverReplaceCorpus: vi.fn() };
});

const mockedReplace = vi.mocked(leverReplaceCorpus);

function renderDialog(overrides: Partial<Parameters<typeof ReplaceCorpusDialog>[0]> = {}) {
  const onClose = vi.fn();
  const onReplaced = vi.fn();
  render(
    <ReplaceCorpusDialog
      open
      onClose={onClose}
      onReplaced={onReplaced}
      {...overrides}
    />,
  );
  return {
    dialog: screen.getByRole("dialog"),
    onClose,
    onReplaced,
  };
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("ReplaceCorpusDialog", () => {
  it("names all seven synced domains and the exact no-backup warning", () => {
    const { dialog } = renderDialog();
    const text = dialog.textContent ?? "";
    for (const domain of [
      "SpaceConfig",
      "Stage",
      "WorkflowAction",
      "WorkflowEdge",
      "Task",
      "TaskArtifact",
      "RemoteTaskSession",
    ]) {
      expect(text).toContain(domain);
    }
    expect(text).toContain("In-scope unsynced edits and local-only synced rows will be discarded.");
    expect(text).toContain("No backup is created. This cannot be undone.");
    expect(within(dialog).queryByRole("button", { name: "Close" })).toBeNull();
  });

  it("uses ghost Cancel and a destructive Replace corpus footer", () => {
    const { dialog } = renderDialog();
    expect(within(dialog).getByRole("button", { name: "Cancel" }).getAttribute("data-variant")).toBe("ghost");
    expect(
      within(dialog).getByRole("button", { name: "Replace corpus" }).getAttribute("data-variant"),
    ).toBe("destructive");
  });

  it("Cancel performs zero IPC", () => {
    const { dialog, onClose } = renderDialog();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(mockedReplace).not.toHaveBeenCalled();
  });

  it("Escape cancels an idle dialog without IPC", () => {
    const { dialog, onClose } = renderDialog();
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(mockedReplace).not.toHaveBeenCalled();
  });

  it("overlay cancellation performs zero IPC", async () => {
    const { onClose } = renderDialog();
    await waitFor(() => expect(document.querySelector("[data-slot=dialog-overlay]")).not.toBeNull());
    const overlay = document.querySelector("[data-slot=dialog-overlay]")!;
    await new Promise((resolve) => setTimeout(resolve, 0));
    fireEvent.pointerDown(overlay, { button: 0 });
    fireEvent.pointerUp(overlay);
    fireEvent.click(overlay);
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(mockedReplace).not.toHaveBeenCalled();
  });

  it("confirm calls leverReplaceCorpus once and reports the outcome", async () => {
    const outcome = { applied: 7, deleted: 2, skipped: 1, cursor: 42, pages: 3 };
    mockedReplace.mockResolvedValue(outcome);
    const { dialog, onClose, onReplaced } = renderDialog();
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace corpus" }));
    await waitFor(() => expect(mockedReplace).toHaveBeenCalledTimes(1));
    expect(onReplaced).toHaveBeenCalledWith(outcome);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("prevents duplicate calls and closing while busy", async () => {
    let resolveReplace!: (value: { applied: number; deleted: number; skipped: number; cursor: number; pages: number }) => void;
    mockedReplace.mockImplementation(
      () => new Promise((resolve) => { resolveReplace = resolve; }),
    );
    const { dialog, onClose } = renderDialog();
    const confirm = within(dialog).getByRole("button", { name: "Replace corpus" });
    fireEvent.click(confirm);
    fireEvent.click(confirm);
    expect(mockedReplace).toHaveBeenCalledTimes(1);
    expect((within(dialog).getByRole("button", { name: "Cancel" }) as HTMLButtonElement).disabled).toBe(true);
    expect((within(dialog).getByRole("button", { name: "Replacing…" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
    const overlay = document.querySelector("[data-slot=dialog-overlay]")!;
    await new Promise((resolve) => setTimeout(resolve, 0));
    fireEvent.pointerDown(overlay, { button: 0 });
    fireEvent.pointerUp(overlay);
    fireEvent.click(overlay);
    expect(onClose).not.toHaveBeenCalled();
    resolveReplace({ applied: 0, deleted: 0, skipped: 0, cursor: 0, pages: 0 });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it.each([
    "lever_snapshot_unsupported",
    "lever_snapshot_incomplete",
    "lever_snapshot_invalid",
    "lever_replace_conflict",
    "lever_cursor_ahead",
  ])("renders the Rust refusal for %s unchanged with actionable advice", async (kind) => {
    const message = `rust refusal for ${kind}`;
    mockedReplace.mockRejectedValue({ kind, message });
    const { dialog } = renderDialog();
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace corpus" }));
    const alert = await screen.findByTestId("replace-corpus-error");
    expect(alert.textContent).toContain(message);
    expect(alert.textContent).toMatch(/retry|update|resolve|pull|check/i);
    if (kind === "lever_snapshot_unsupported") {
      expect(alert.textContent).toContain("Update lever");
    }
  });

  it("does not claim restored everything after a refusal", async () => {
    mockedReplace.mockRejectedValue({
      kind: "lever_snapshot_invalid",
      message: "lever replace: the sync snapshot contains an invalid record",
    });
    const { dialog } = renderDialog();
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace corpus" }));
    await screen.findByTestId("replace-corpus-error");
    expect(dialog.textContent).not.toMatch(/restored everything/i);
    expect(mockedReplace).toHaveBeenCalledTimes(1);
  });

  it("clears a previous refusal when the dialog is reopened", async () => {
    mockedReplace.mockRejectedValueOnce({
      kind: "lever_snapshot_invalid",
      message: "first refusal",
    });
    const onClose = vi.fn();
    const onReplaced = vi.fn();
    const { rerender } = render(
      <ReplaceCorpusDialog open onClose={onClose} onReplaced={onReplaced} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Replace corpus" }));
    await screen.findByTestId("replace-corpus-error");

    rerender(
      <ReplaceCorpusDialog
        open={false}
        onClose={onClose}
        onReplaced={onReplaced}
      />,
    );
    rerender(
      <ReplaceCorpusDialog open onClose={onClose} onReplaced={onReplaced} />,
    );
    expect(screen.queryByTestId("replace-corpus-error")).toBeNull();
    expect(mockedReplace).toHaveBeenCalledTimes(1);
  });

  it("renders a Rust refusal verbatim without inventing a recovery promise", async () => {
    const message =
      "lever replace: the sync snapshot contains an invalid record: /home/daniel/private";
    mockedReplace.mockRejectedValue({ kind: "lever_snapshot_invalid", message });
    const { dialog } = renderDialog();
    fireEvent.click(within(dialog).getByRole("button", { name: "Replace corpus" }));
    const alert = await screen.findByTestId("replace-corpus-error");
    expect(alert.textContent).toContain(message);
    expect(dialog.textContent).not.toMatch(/restored everything/i);
  });
});
