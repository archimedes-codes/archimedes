import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import * as chatAttachments from "../../lib/chatAttachments";
import { resetStores } from "../../test/resetStores";
import { useSessions } from "../../store/sessions";
import { useScratchpad } from "../../store/scratchpad";
import ScratchpadWorkspace from "./ScratchpadWorkspace";

const mockStart = vi.fn();
const mockClear = vi.fn();
const mockPromote = vi.fn();
const mockSendPrompt = vi.fn();
const mockCancel = vi.fn();
const mockCompact = vi.fn();
const mockListSkills = vi.fn();

vi.mock("../../lib/tauri", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/tauri")>();
  return {
    ...actual,
    scratchpadStartSession: (...args: unknown[]) => mockStart(...args),
    scratchpadClearSession: (...args: unknown[]) => mockClear(...args),
    scratchpadPromoteSession: (...args: unknown[]) => mockPromote(...args),
    sendPrompt: (...args: unknown[]) => mockSendPrompt(...args),
    cancelSession: (...args: unknown[]) => mockCancel(...args),
    compactSession: (...args: unknown[]) => mockCompact(...args),
    listSkills: (...args: unknown[]) => mockListSkills(...args),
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
    mockCompact.mockReset();
    mockListSkills.mockReset();
    mockListSkills.mockResolvedValue([]);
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

  it("intercepts /compact and calls compactSession without calling sendPrompt", async () => {
    mockCompact.mockResolvedValue(true);
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });

    render(<ScratchpadWorkspace />);

    const composer = screen.getByLabelText("Scratchpad message");
    fireEvent.change(composer, { target: { value: "/compact keep decisions" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(mockCompact).toHaveBeenCalledWith("sp-1", "keep decisions");
    });
    expect(mockSendPrompt).not.toHaveBeenCalled();
  });

  it("expands $skill mentions before calling sendPrompt", async () => {
    mockStart.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");
    mockListSkills.mockResolvedValue([
      {
        name: "review",
        description: "Review changes",
        path: "/tmp/my-space/.agents/skills/review/SKILL.md",
        source: "space",
      },
    ]);

    render(<ScratchpadWorkspace />);
    await waitFor(() => {
      expect(mockListSkills).toHaveBeenCalledWith("/tmp/my-space");
    });

    const composer = screen.getByLabelText("Scratchpad message");
    fireEvent.change(composer, { target: { value: "please run $review" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    });
    const sentText = mockSendPrompt.mock.calls[0][1] as string;
    expect(sentText).toContain('<skill name="review"');
  });

  it("sends pasted image attachments via sendPrompt", async () => {
    mockStart.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ScratchpadWorkspace />);

    const composer = screen.getByLabelText("Scratchpad message");
    const file = new File([new Uint8Array([137, 80, 78, 71])], "clip.png", {
      type: "image/png",
    });
    fireEvent.paste(composer, {
      clipboardData: {
        files: [file],
        items: [{ kind: "file", type: "image/png", getAsFile: () => file }],
        types: ["Files"],
        getData: () => "",
      },
    });

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Send" })).toBeTruthy();
      expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(false);
    });

    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledTimes(1);
    });
    const [, , images] = mockSendPrompt.mock.calls[0];
    expect(images).toEqual([
      expect.objectContaining({
        name: "clip.png",
        mimeType: "image/png",
        data: expect.any(String),
      }),
    ]);
  });

  it("aborts sending without clearing the draft if activeSpacePath changes during an async image read", async () => {
    mockStart.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");

    let resolveRead!: (v: string) => void;
    const readSpy = vi
      .spyOn(chatAttachments, "readAttachmentAsBase64")
      .mockImplementationOnce(
        () =>
          new Promise<string>((r) => {
            resolveRead = r;
          }),
      );

    try {
      render(<ScratchpadWorkspace />);

      const composer = screen.getByLabelText(
        "Scratchpad message",
      ) as HTMLTextAreaElement;
      const file = new File([new Uint8Array([137, 80, 78, 71])], "space.png", {
        type: "image/png",
      });
      fireEvent.paste(composer, {
        clipboardData: {
          files: [file],
          items: [{ kind: "file", type: "image/png", getAsFile: () => file }],
          types: ["Files"],
          getData: () => "",
        },
      });

      await waitFor(() => {
        expect(
          (screen.getByRole("button", { name: "Send" }) as HTMLButtonElement)
            .disabled,
        ).toBe(false);
      });

      const draftBefore = composer.value;
      fireEvent.click(screen.getByRole("button", { name: "Send" }));

      // Switch Space while the image read is still pending.
      await act(async () => {
        useSessions.setState({ activeSpacePath: "/tmp/other-space" });
      });
      await act(async () => {
        resolveRead("AAAA");
        await new Promise((r) => setTimeout(r, 0));
      });

      expect(mockSendPrompt).not.toHaveBeenCalled();
      expect(composer.value).toBe(draftBefore);
    } finally {
      readSpy.mockRestore();
    }
  });
});
