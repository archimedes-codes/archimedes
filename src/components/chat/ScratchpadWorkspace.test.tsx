import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import * as chatAttachments from "../../lib/chatAttachments";
import { resetStores } from "../../test/resetStores";
import { loadHistory } from "../../lib/tauri";
import type { HistoryPage, MessageRow } from "../../lib/tauri";
import { useSessions } from "../../store/sessions";
import { useScratchpad } from "../../store/scratchpad";
import ScratchpadWorkspace from "./ScratchpadWorkspace";

const mockEnsure = vi.fn();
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
    scratchpadEnsureSession: (...args: unknown[]) => mockEnsure(...args),
    scratchpadClearSession: (...args: unknown[]) => mockClear(...args),
    scratchpadPromoteSession: (...args: unknown[]) => mockPromote(...args),
    sendPrompt: (...args: unknown[]) => mockSendPrompt(...args),
    cancelSession: (...args: unknown[]) => mockCancel(...args),
    compactSession: (...args: unknown[]) => mockCompact(...args),
    listSkills: (...args: unknown[]) => mockListSkills(...args),
    // Empirically required, same measurement as `store/scratchpad.test.ts`:
    // the re-attach case below calls `ensureSession` twice and the second call
    // reads history, so the SPY must exist. The resolved default is NOT required
    // (the case stubs it), so it is omitted on purpose — see that file's note.
    loadHistory: vi.fn(),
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
    mockEnsure.mockReset();
    mockClear.mockReset();
    mockPromote.mockReset();
    mockSendPrompt.mockReset();
    mockCancel.mockReset();
    mockCompact.mockReset();
    mockListSkills.mockReset();
    mockListSkills.mockResolvedValue([]);
    vi.mocked(loadHistory).mockReset();
    useSessions.setState({ activeSpacePath: "/tmp/my-space" });
  });

  afterEach(() => {
    resetStores();
  });

  it("starts a scratchpad lazily on first prompt and disables Save/Clear until active", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ScratchpadWorkspace />);

    expect((screen.getByTestId("scratchpad-promote") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("scratchpad-clear") as HTMLButtonElement).disabled).toBe(true);

    const composer = screen.getByLabelText("Scratchpad message");
    fireEvent.change(composer, { target: { value: "quick check" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      expect(mockEnsure).toHaveBeenCalledWith("/tmp/my-space");
      expect(mockSendPrompt).toHaveBeenCalledWith("sp-1", "quick check");
    });

    // The scratchpad session stays out of the regular sidebar session list.
    expect(useSessions.getState().sessions).toHaveLength(0);
    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]?.sessionId).toBe("sp-1");
  });

  it("promotes the scratchpad into a regular Session when Save Session is clicked", async () => {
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
    mockEnsure.mockResolvedValue(stubSession);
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
    mockEnsure.mockResolvedValue(stubSession);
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
    mockEnsure.mockResolvedValue(stubSession);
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

  // THE LEAK GUARD. THE SUBAGENT VIEW IS THE ONE SURFACE THAT DELIBERATELY DOES
  // NOT GROUP: `SubagentTranscript` passes `flat` to `groupConsecutiveFileWrites`
  // (Task 1) because it is the only place a child's tool calls are visible at
  // all. THE SCRATCHPAD IS THE NEGATIVE CONTROL that proves that opt-out did not
  // leak here. Do NOT "simplify" this pin into the subagent view's own: it
  // asserts the collapsed row IS here on purpose. The Scratchpad calls the
  // grouper with NO argument, so a default that flipped to opt-out would
  // silently ungroup this transcript and nothing else in the suite would notice.
  it("still folds a run of two consecutive tool calls into one collapsed group row", () => {
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });
    useSessions.setState({
      messages: {
        "sp-1": [
          { kind: "user", text: "prototype it", at: 1 },
          {
            kind: "tool-call",
            id: "tc-group-1",
            title: "bash",
            status: "completed",
            at: 2,
          },
          {
            kind: "tool-call",
            id: "tc-group-2",
            title: "read",
            status: "completed",
            at: 3,
          },
        ],
      },
    });

    render(<ScratchpadWorkspace />);

    // STRUCTURAL first: the group card's OWN root marker, preferred over the
    // word `Worked`, which is also a plausible verb elsewhere in the app.
    expect(document.querySelectorAll("[data-working-group-row]").length).toBe(1);
    // The header's settled verb (`anyPending ? "Working" : "Worked"` — both
    // members are `completed`).
    expect(screen.getByText("Worked")).toBeTruthy();
    // The negative half: a COLLAPSED group mounts zero step toggles (member
    // cards render only inside `{open && …}`, `useState(false)`). Ungrouped,
    // each step's header would emit one.
    expect(screen.queryAllByTestId("tool-call-toggle")).toHaveLength(0);
  });

  // ── THE HEADER TEARDOWN. These strings were COMPLETELY UNPINNED before this
  // commit: grounding measured that the only user-visible-copy assertion in the
  // whole Rust+TS surface was `agent/session/scratchpad.rs:167`, so a
  // half-finished re-word shipped green. These four cases are the first pin. ──

  it("carries no <h1>, no <header>, and no privacy-word string anywhere on the surface", () => {
    mockEnsure.mockResolvedValue(stubSession);

    render(<ScratchpadWorkspace />);

    // The workspace's own `<h1>` is gone — the pane's `Scratchpad` title is the
    // only place the word appears now, and it is a div, not a heading.
    expect(document.querySelector("h1")).toBeNull();
    expect(screen.queryAllByText("Scratchpad", { selector: "h1" })).toHaveLength(0);
    // The retired `<header>` element itself, not merely its contents.
    expect(
      screen.queryByTestId("scratchpad-workspace")!.querySelector("header"),
    ).toBeNull();
    // And the privacy WORD the header used to lead with. `grep -rniE` for that
    // word across `src/` returns 0 as of this commit — the two remaining hits are
    // this comment and the regex below, which spells the word rather than writing
    // it out so this file does not put the literal back. It is the string the
    // whole change existed to make true.
    expect(document.body.textContent).not.toMatch(/incognito/i);
    // The old caption's other half, which described a wipe that no longer happens.
    expect(screen.queryByText(/not saved unless promoted/i)).toBeNull();
  });

  it("renders both controls in the SIDE PANE, still disabled with no live session, under the new label", () => {
    // NO session for this Space: `canPromote` and `canClear` are both false, so
    // this is the state that proves the buttons MOVED rather than VANISHED. The
    // `SidePane` slot renders unconditionally, which is what makes it possible —
    // gating them on a live session would redden this as "the button is gone".
    mockEnsure.mockResolvedValue(stubSession);

    render(<ScratchpadWorkspace />);

    const promote = screen.getByTestId("scratchpad-promote") as HTMLButtonElement;
    const clear = screen.getByTestId("scratchpad-clear") as HTMLButtonElement;
    expect(promote.disabled).toBe(true);
    expect(clear.disabled).toBe(true);

    // The label text changed; "as" is gone.
    expect(promote.textContent).toContain("Save Session");
    expect(promote.textContent).not.toContain("Save as Session");
    // `aria-label` survives: it is the only place the destructive OBJECT is named,
    // and Decision 2 keeps the visible verb ambiguous on purpose.
    expect(clear.getAttribute("aria-label")).toBe("Clear scratchpad");

    // And they are inside the pane's scroll column, not the workspace `<main>`.
    const workspace = screen.getByTestId("scratchpad-workspace");
    expect(workspace.contains(promote)).toBe(false);
    expect(workspace.contains(clear)).toBe(false);
    // The pane's own title is what remains as the surface's name.
    expect(screen.getAllByText("Scratchpad").length).toBeGreaterThan(0);
  });

  it("a re-attach reads the stored transcript back and renders it, with `Save Session` enabled on it", async () => {
    // A RE-ATTACH, driven the only way the store can be driven: `ensureSession`
    // has NO component caller (`grep -rn ensureSession src/` outside tests
    // reports the store's own three lines), so the early-return arm is reached
    // from `sendPrompt`'s `await get().ensureSession(...)` — i.e. the next prompt
    // in a Space whose session is already live. This is the real sequence:
    // session already live, transcript already in SQLite, nothing rendered yet.
    const stored: HistoryPage = {
      rows: [
        {
          id: 1,
          sessionId: "sp-1",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "the prototype from last time" }),
          createdAt: 1000,
        } as MessageRow,
      ],
      hasMore: false,
      todos: null,
    };
    vi.mocked(loadHistory).mockResolvedValue(stored);
    mockSendPrompt.mockResolvedValue("end_turn");
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });

    render(<ScratchpadWorkspace />);
    // Nothing rendered yet — the pane is over a live session with no transcript.
    expect(screen.queryByText("the prototype from last time")).toBeNull();

    fireEvent.change(screen.getByLabelText("Scratchpad message"), {
      target: { value: "and another" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    await waitFor(() => {
      // THE STORE'S HALF: the re-attach re-read the stored rows.
      expect(useScratchpad.getState().resumedHistory["sp-1"]).toHaveLength(1);
    });
    // THE RENDERER'S HALF, and the one that was missing before this commit: the
    // stored turn is on screen, MERGED with the live one rather than replacing it.
    await waitFor(() => {
      expect(screen.getByText("the prototype from last time")).toBeTruthy();
    });
    expect(screen.getByText("and another")).toBeTruthy();
    // THE FREE CORRECTNESS WIN, pinned: `canPromote`'s `messages.length > 0` arm
    // reads the SAME merged binding the renderer does, so a re-attached
    // transcript enables "Save Session" with no change to the predicate.
    expect(screen.getByTestId("scratchpad-promote")).toBeTruthy();
  });

  it("drops a re-attached transcript's copy when Clear is clicked, so a destroyed transcript cannot come back", async () => {
    const stored: HistoryPage = {
      rows: [
        {
          id: 1,
          sessionId: "sp-1",
          kind: "user",
          messageKey: null,
          payloadJson: JSON.stringify({ text: "throwaway prototype" }),
          createdAt: 1000,
        } as MessageRow,
      ],
      hasMore: false,
      todos: null,
    };
    vi.mocked(loadHistory).mockResolvedValue(stored);
    mockClear.mockResolvedValue(undefined);
    useScratchpad.setState({
      sessionsBySpace: { "/tmp/my-space": stubSession },
      resumedHistory: { "sp-1": [{ kind: "user", text: "throwaway prototype", at: 1 }] },
    });

    render(<ScratchpadWorkspace />);
    fireEvent.click(screen.getByTestId("scratchpad-clear"));

    await waitFor(() => {
      expect(mockClear).toHaveBeenCalledWith("sp-1");
    });

    // The store-side delete is what makes this true; the component only reads.
    expect(useScratchpad.getState().resumedHistory["sp-1"]).toBeUndefined();
    expect(useScratchpad.getState().loadingHistory).toBe(false);
  });
});
