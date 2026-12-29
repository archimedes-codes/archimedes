// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { open as openFilePicker } from "@tauri-apps/plugin-dialog";
import {
  inspectAttachedFile,
  readFileBytes,
  sendPrompt,
} from "../lib/tauri";
import { useSessions } from "../store/sessions";
import { resetStores } from "../test/resetStores";
import ChatStream from "./ChatStream";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    sendPrompt: vi.fn().mockResolvedValue("end_turn"),
    cancelSession: vi.fn().mockResolvedValue(undefined),
    readFileBytes: vi.fn().mockResolvedValue(null),
    inspectAttachedFile: vi.fn().mockResolvedValue(null),
    readClipboardImage: vi.fn().mockResolvedValue(null),
    listSkills: vi.fn().mockResolvedValue([]),
    listAgentDefinitionsForSpace: vi.fn().mockResolvedValue([]),
    listSpaceListing: vi.fn().mockResolvedValue({ entries: [], truncated: false }),
    listCompletionEntries: vi.fn().mockResolvedValue({ entries: [], truncated: false }),
    getBoard: vi.fn().mockResolvedValue({ stages: [], tasks: [] }),
    workflowLoopRunForSession: vi.fn().mockResolvedValue(null),
    creditWorkflowLoopTaskForSession: vi.fn().mockResolvedValue(null),
  };
});

function seedSession(imageCapable: boolean) {
  useSessions.setState({
    activeSessionId: "s1",
    activeSpacePath: "/home/u/proj",
    sessions: [
      {
        sessionId: "s1",
        cwd: "/home/u/proj",
        capabilities: imageCapable ? { promptCapabilities: { image: true } } : {},
        archived: false,
      },
    ],
    spaces: [{ path: "/home/u/proj", createdAt: 1, lastOpenedAt: 1, trusted: true }],
    historySessions: [],
    messages: { s1: [] },
    inTurn: {},
  });
}

describe("ChatStream — smart all-file attachments", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  it("attaches a non-image file via `+` even when the agent does not support images, and renders it nicely in the chat stream", async () => {
    seedSession(false);
    vi.mocked(openFilePicker).mockResolvedValueOnce(["/home/u/docs/schema.sql"]);
    vi.mocked(inspectAttachedFile).mockResolvedValueOnce({
      path: "/home/u/docs/schema.sql",
      name: "schema.sql",
      sizeBytes: 42,
      mimeType: "application/sql",
      kind: "text",
      textContent: "CREATE TABLE users (id INT);\n",
      truncated: false,
    });

    render(<ChatStream />);
    const attachBtn = screen.getByRole("button", { name: "Attach files" });
    expect(attachBtn.hasAttribute("disabled")).toBe(false);

    fireEvent.click(attachBtn);
    await waitFor(() =>
      expect(screen.getByTestId("staged-file-attachment")).toBeTruthy(),
    );
    expect(screen.getByTestId("staged-file-attachment").textContent).toContain(
      "schema.sql",
    );

    // Send without typing any prose (file-only send must be enabled and work).
    const sendBtn = screen.getByRole("button", { name: "Send" });
    expect(sendBtn.hasAttribute("disabled")).toBe(false);
    fireEvent.click(sendBtn);

    await waitFor(() => expect(vi.mocked(sendPrompt)).toHaveBeenCalledTimes(1));
    const [sessionId, sentText] = vi.mocked(sendPrompt).mock.calls[0]!;
    expect(sessionId).toBe("s1");
    expect(sentText).toContain('<attached_file name="schema.sql"');
    expect(sentText).toContain("CREATE TABLE users (id INT);");

    // Staged chip leaves composer; chat stream renders a clean AttachedFileCard.
    await waitFor(() =>
      expect(screen.queryByTestId("staged-file-attachment")).toBeNull(),
    );
    const card = screen.getByTestId("attached-file-card");
    expect(card.textContent).toContain("schema.sql");
    expect(card.textContent).toContain("SQL");
  });

  it("attaches a mixed batch of an image and a PDF in one picker selection, numbering only the image as #1", async () => {
    seedSession(true);
    vi.mocked(openFilePicker).mockResolvedValueOnce([
      "/home/u/docs/report.pdf",
      "/home/u/pics/shot.png",
    ]);
    vi.mocked(inspectAttachedFile).mockResolvedValueOnce({
      path: "/home/u/docs/report.pdf",
      name: "report.pdf",
      sizeBytes: 512_000,
      mimeType: "application/pdf",
      kind: "binary",
      textContent: null,
      truncated: false,
    });
    vi.mocked(readFileBytes).mockResolvedValueOnce([0x89, 0x50, 0x4e, 0x47, 1]);

    render(<ChatStream />);
    fireEvent.click(screen.getByRole("button", { name: "Attach files" }));

    await waitFor(() => {
      expect(screen.getByTestId("staged-file-attachment")).toBeTruthy();
      expect(
        screen.getByRole("button", { name: "Remove image attachment" }),
      ).toBeTruthy();
    });

    // Draft gets `[image-1]` for the image only (not for the PDF).
    const box = screen.getByRole("textbox") as HTMLTextAreaElement;
    expect(box.value).toBe("[image-1] ");

    // Removing the PDF leaves `[image-1]` and the image thumbnail intact.
    fireEvent.click(
      screen.getByRole("button", { name: "Remove file attachment report.pdf" }),
    );
    expect(screen.queryByTestId("staged-file-attachment")).toBeNull();
    expect(box.value).toBe("[image-1] ");
    expect(
      screen.getByRole("button", { name: "Remove image attachment" }),
    ).toBeTruthy();
  });
});
