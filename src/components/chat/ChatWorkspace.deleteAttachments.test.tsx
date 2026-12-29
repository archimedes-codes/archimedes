import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { open as openFilePicker } from "@tauri-apps/plugin-dialog";
import {
  chatEnsureScratchpadSession,
  inspectAttachedFile,
  scratchpadClearSession,
  sendPrompt,
} from "../../lib/tauri";
import { useChat } from "../../store/chat";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import ChatWorkspace from "./ChatWorkspace";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return {
    ...actual,
    chatEnsureScratchpadSession: vi.fn(),
    inspectAttachedFile: vi.fn(),
    scratchpadClearSession: vi.fn(),
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    loadHistory: vi.fn().mockResolvedValue({ rows: [], hasMore: false, todos: null }),
    cancelSession: vi.fn().mockResolvedValue(undefined),
    compactSession: vi.fn().mockResolvedValue(true),
  };
});

const scratchpad = {
  sessionId: "chat-pad-delete",
  cwd: "/app-data/chat-workspace",
  capabilities: { loadSession: true, promptCapabilities: { image: true } },
  archived: false,
};

describe("ChatWorkspace — Delete clears staged attachments", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useChat.setState({ scratchpadOpen: true });
    vi.mocked(chatEnsureScratchpadSession).mockResolvedValue(scratchpad);
    vi.mocked(scratchpadClearSession).mockResolvedValue(undefined);
    vi.mocked(sendPrompt).mockResolvedValue("end_turn");
  });

  afterEach(() => {
    resetStores();
  });

  it("removes a staged file on Delete and cannot send it with the next prompt", async () => {
    vi.mocked(openFilePicker).mockResolvedValueOnce(["/tmp/staged.txt"]);
    vi.mocked(inspectAttachedFile).mockResolvedValueOnce({
      path: "/tmp/staged.txt",
      name: "staged.txt",
      sizeBytes: 6,
      mimeType: "text/plain",
      kind: "text",
      textContent: "staged",
      truncated: false,
    });
    render(<ChatWorkspace />);
    await waitFor(() => {
      expect(useChat.getState().scratchpadSession?.sessionId).toBe(
        "chat-pad-delete",
      );
    });
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));
    await waitFor(() => {
      expect(screen.getByTestId("staged-file-attachment")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("chat-scratchpad-clear"));

    await waitFor(() => {
      expect(screen.queryByTestId("staged-file-attachment")).toBeNull();
    });
    fireEvent.change(screen.getByRole("textbox", { name: /Chat/ }), {
      target: { value: "next prompt" },
    });
    fireEvent.click(screen.getByRole("button", { name: /Send/ }));
    await waitFor(() => expect(sendPrompt).toHaveBeenCalled());
    const sentText = vi.mocked(sendPrompt).mock.calls[0]![1] as string;
    expect(sentText).toBe("next prompt");
    expect(sentText).not.toContain("staged.txt");
    expect(sentText).not.toContain("<attached_file");
    expect(useSessions.getState().messages["chat-pad-delete"]?.[0]).toMatchObject({
      kind: "user",
      text: "next prompt",
    });
  });
});
