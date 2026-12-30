import { MARKER_ONLY_REFUSED_NOTHING_STAGED } from "../IpcErrorLine";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import * as chatAttachments from "../../lib/chatAttachments";
import { resetStores } from "../../test/resetStores";
import { loadHistory, listSessions } from "../../lib/tauri";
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
    listSessions: vi.fn().mockResolvedValue([]),
    // Empirically required, same measurement as `store/scratchpad.test.ts`:
    // the re-attach case below calls `ensureSession` twice and the second call
    // reads history, so the SPY must exist. The resolved default is NOT required
    // (the case stubs it), so it is omitted on purpose — see that file's note.
    loadHistory: vi.fn(),
  };
});

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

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
    vi.mocked(listSessions).mockReset();
    vi.mocked(listSessions).mockResolvedValue([]);
    // An EMPTY page is the default for a read a case does not stub. The entry
    // effect now reads history on a cold start as well, and a bare `vi.fn()`
    // resolves `undefined` — which `page.rows.flatMap` cannot read, and whose
    // rejection the store swallows into `error` where nothing in the test looks.
    vi.mocked(loadHistory).mockResolvedValue({ rows: [], hasMore: false, todos: null });
    useSessions.setState({ activeSpacePath: "/tmp/my-space" });
  });

  afterEach(() => {
    resetStores();
  });

  it("starts a scratchpad lazily on first prompt and keeps Save/Delete enabled immediately", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");

    render(<ScratchpadWorkspace />);

    expect((screen.getByTestId("scratchpad-promote") as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId("scratchpad-clear") as HTMLButtonElement).disabled).toBe(false);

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

  it("completes promotion and navigation while the optional title read is pending", async () => {
    mockPromote.mockResolvedValue("/tmp/my-space");
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });
    const onPromoted = vi.fn();
    const titleRead = deferred<Awaited<ReturnType<typeof listSessions>>>();
    vi.mocked(listSessions).mockReturnValue(titleRead.promise);

    render(<ScratchpadWorkspace onPromotedToSession={onPromoted} />);
    fireEvent.click(screen.getByTestId("scratchpad-promote"));

    await waitFor(() => {
      expect(listSessions).toHaveBeenCalledWith(true);
      expect(onPromoted).toHaveBeenCalledTimes(1);
    });
    expect(useSessions.getState().activeSessionId).toBe("sp-1");

    titleRead.resolve([]);
    await waitFor(() => expect(useScratchpad.getState().promoting).toBe(false));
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

  it("a marker-only draft says why nothing was sent (card #101 — the dead Send button)", async () => {
    // THE THIRD GUARD SITE, on the Scratchpad surface:
    // `handleSubmit`'s `if (!hasImages && (trimmed === "" ||
    // draftIsMarkerOnly(trimmed))) return;` used to drop a marker-only draft with
    // no feedback at all. It now speaks with the same line the other sites
    // produce, and leaves the draft alone.
    mockEnsure.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");
    // THE PREMISE, MEASURED: `imageCapable` is a hard-coded `const imageCapable =
    // true` on this surface too, so `hasImages` is TRUE for any staged attachment
    // and the guard is unreachable while one is staged — a spy on the base64 read
    // cannot help, because the guard runs BEFORE the read. The guard's position
    // here is therefore stood in by a marker-only draft with NOTHING staged, which
    // is what an Edit-rewind restore, a paste from another app or a v0.19.0 draft
    // all look like.
    render(<ScratchpadWorkspace />);

    const composer = screen.getByLabelText("Scratchpad message");
    // Set-up, not a claim: the read-back this replaced asserted the value the
    // change had just written. The same string is asserted at the END of this
    // test, after Send, where it means "the draft was LEFT ALONE".
    fireEvent.change(composer, { target: { value: "[image-1]" } });

    fireEvent.click(screen.getByRole("button", { name: "Send" }));

    // Nothing sent.
    expect(mockSendPrompt).not.toHaveBeenCalled();
    // A VISIBLE line, naming the actual reason. The line is the Scratchpad
    // surface's own error slot (`attachmentError` → `IpcErrorLine`), which is
    // where this component's other refusal copy already lands.
    await waitFor(() => {
      expect(
        screen.getByText(
          MARKER_ONLY_REFUSED_NOTHING_STAGED,
        ),
      ).toBeTruthy();
    });
    // THE DRAFT IS LEFT ALONE — the user must not lose their text.
    expect(
      (screen.getByLabelText("Scratchpad message") as HTMLTextAreaElement).value,
    ).toBe("[image-1]");
  });

  it("a marker refusal is spent by a submit that ACTS and never reaches the send tail (card #101)", async () => {
    // THE STICKY-LINE BUG, in the only shape that is actually reachable.
    //
    // What sticks: this pane keeps ONE slot for both halves of the marker-only
    // guard, and its only `null` clear sat in the send TAIL — below a successful
    // image read, which the refusal path returns before ever reaching. So the
    // sentence stayed in the destructive-ink slot reserved for "Failed to read an
    // attached image" until something reached that tail.
    //
    // What does NOT stick, measured while writing this pin, and recorded here
    // because it is the part a reviewer would otherwise have to discover: a
    // PLAIN-PROSE send reaches the tail and the tail clears the slot BEFORE
    // `await sendPrompt(...)` — so the refusal is already gone the moment that
    // send resolves, with or without the new clear. And an EMPTY-draft Send is
    // not a way to leave it up either: `ComposerRow` disables the Send button on
    // `draft.trim() === "" && !hasImages`, so that submit cannot be made.
    //
    // The reachable residue is a submit that ACTS and returns BEFORE the tail —
    // a Composer command (`/compact`), which is consumed by ADR 0044 and never
    // sends. Before the clear the pane answered such a command with the marker
    // refusal still on screen, which is the wrong line for what the user just
    // did. `ChatComposer.submit` avoids the whole class by keeping its `refusal`
    // in a slot of its own; this pane shares the slot, so it clears it instead.
    mockEnsure.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");
    mockCompact.mockResolvedValue(true);
    render(<ScratchpadWorkspace />);
    const composer = screen.getByLabelText("Scratchpad message");
    const refused =
      MARKER_ONLY_REFUSED_NOTHING_STAGED;

    // ── The refusal, earned. Nothing is sent and the line is up. ──────────
    fireEvent.change(composer, { target: { value: "[image-1]" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(screen.getByText(refused)).toBeTruthy());
    expect(mockSendPrompt).not.toHaveBeenCalled();

    // ── A SECOND refusal re-speaks the line: the clear must not lose it. The
    // draft is still marker-only, so the guard runs again. ─────────────────
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(screen.getByText(refused)).toBeTruthy());

    // ── The submit that exposes the bug: a command, consumed, no send. ────
    fireEvent.change(composer, { target: { value: "/compact now" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(mockCompact).toHaveBeenCalledTimes(1));
    // Nothing was sent, and the marker refusal is SPENT — the pane no longer
    // answers a `/compact` with a sentence about images.
    expect(mockSendPrompt).not.toHaveBeenCalled();
    expect(screen.queryByText(refused)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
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
      expect(composer.value).toBe("");
      await act(async () => {
        useSessions.setState({ activeSpacePath: "/tmp/my-space" });
      });
      expect(composer.value).toBe(draftBefore);
    } finally {
      readSpy.mockRestore();
    }
  });

  // THE LEAK GUARD. THE SUBAGENT VIEW IS THE ONE SURFACE THAT DELIBERATELY DOES
  // NOT GROUP: `SubagentTranscript` uses the normal `groupConsecutiveFileWrites` grouping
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

  it("renders both controls in the bottom bar inside the workspace, enabled immediately and during a turn", () => {
    mockEnsure.mockResolvedValue(stubSession);

    render(<ScratchpadWorkspace />);

    const bar = screen.getByTestId("scratchpad-floating-bar");
    const promote = screen.getByTestId("scratchpad-promote") as HTMLButtonElement;
    const clear = screen.getByTestId("scratchpad-clear") as HTMLButtonElement;
    expect(promote.disabled).toBe(false);
    expect(clear.disabled).toBe(false);

    expect(promote.textContent).toContain("Save Session");
    expect(promote.textContent).not.toContain("Save as Session");
    expect(clear.getAttribute("aria-label")).toBe("Delete session");
    expect(clear.textContent).toBe("");

    // Both controls sit inside the top bar of `<main>`.
    const workspace = screen.getByTestId("scratchpad-workspace");
    expect(workspace.contains(bar)).toBe(true);
    expect(workspace.lastElementChild).not.toBe(bar);
    expect(bar.className).toContain("pt-3");
    expect(bar.contains(promote)).toBe(true);
    expect(bar.contains(clear)).toBe(true);
    expect(bar.textContent).toContain(
      "Nothing here is saved to your session list unless you click Save Session.",
    );
    expect(screen.getAllByText("New Session").length).toBeGreaterThan(0);
  });

  it("allows Save Session and Delete session while a turn is running", async () => {
    mockClear.mockResolvedValue(undefined);
    useScratchpad.setState({
      sessionsBySpace: { "/tmp/my-space": stubSession },
      resumedForSpace: { "/tmp/my-space": "sp-1" },
    });
    useSessions.setState({
      inTurn: { "sp-1": true },
      messages: { "sp-1": [{ kind: "user", text: "still running", at: 1 }] },
    });

    render(<ScratchpadWorkspace />);

    const promote = screen.getByTestId("scratchpad-promote") as HTMLButtonElement;
    const clear = screen.getByTestId("scratchpad-clear") as HTMLButtonElement;
    expect(promote.disabled).toBe(false);
    expect(clear.disabled).toBe(false);

    fireEvent.click(clear);

    await waitFor(() => {
      expect(mockClear).toHaveBeenCalledWith("sp-1");
    });
    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]).toBeUndefined();
    expect(useSessions.getState().inTurn["sp-1"]).toBeUndefined();
  });

  it("Save Session lazily creates and promotes a session when clicked before any message", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    mockPromote.mockResolvedValue("/tmp/my-space");
    const onPromoted = vi.fn();

    render(<ScratchpadWorkspace onPromotedToSession={onPromoted} />);

    fireEvent.click(screen.getByTestId("scratchpad-promote"));

    await waitFor(() => {
      expect(mockEnsure).toHaveBeenCalledWith("/tmp/my-space");
      expect(mockPromote).toHaveBeenCalledWith("sp-1");
      expect(onPromoted).toHaveBeenCalledTimes(1);
    });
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

  // ── THE ENTRY-TIME RE-ATTACH (ADR 0138's user story, and the pin the branch
  // never had). Every case above drove the store by hand — the last one even
  // said so in a comment, because `ensureSession` had NO component caller. These
  // three do not: they MOUNT the surface over a Space whose session is already
  // live and assert the transcript that is sitting in SQLite reaches the screen.
  // The re-attach has no trigger until `ScratchpadWorkspace` calls
  // `ensureSession` on entry, so each of these reddens on that missing call and
  // passes once it exists. ──────────────────────────────────────────────────

  /** A `user` row the REAL `rowToMessages` hydrates (`hydrateRow` needs
   *  `payloadJson.text`), stamped `createdAt` so the case can reason about the
   *  clock direction Finding 2 is about. */
  function storedUserRow(
    id: number,
    text: string,
    createdAt: number,
  ): MessageRow {
    return {
      id,
      sessionId: "sp-1",
      kind: "user",
      messageKey: null,
      payloadJson: JSON.stringify({ text }),
      createdAt,
    } as MessageRow;
  }

  /** The two Spaces the round trip walks between. `selectSpace` is a no-op for
   *  a path that is not in `spaces`, so both have to be registered. */
  function registerTwoSpaces() {
    useSessions.setState({
      spaces: [
        { path: "/tmp/my-space", createdAt: 1, lastOpenedAt: 1, trusted: true },
        { path: "/tmp/other-space", createdAt: 1, lastOpenedAt: 1, trusted: true },
      ],
    });
  }

  // ── THE TRIGGER, pinned on a COLD Space: entering one attaches its session.
  // This is the finding-1 pin, and it reddens on the absent `useEffect` alone —
  // before this change nothing in the component ever called `ensureSession`, so a
  // first mount left the Space with no session at all until something was typed.
  it("attaches the Space's session on entry, before anything is typed (the re-attach has a trigger)", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [],
      hasMore: false,
      todos: null,
    });

    render(<ScratchpadWorkspace />);

    // THE TRIGGER, observed through the WIRE verb rather than through
    // `ensureSession`: the entry effect is what calls it, and a missing effect
    // reddens here as "never called" rather than as an empty pane. Asserting the
    // component's call directly would prove nothing extra — the store is what
    // reaches the wire — and would redden for a refactor instead of for the bug.
    await waitFor(() => {
      expect(mockEnsure).toHaveBeenCalledWith("/tmp/my-space");
    });
    // `scratchpad_ensure_session` resumes a persisted Scratchpad if one exists
    // in SQLite, so cold entry also reads `loadHistory` once to hydrate any
    // stored transcript.
    await waitFor(() => {
      expect(loadHistory).toHaveBeenCalledTimes(1);
      expect(loadHistory).toHaveBeenCalledWith("sp-1");
    });
    expect(mockSendPrompt).not.toHaveBeenCalled();
  });

  it("shows a persisted transcript on cold mount after app restart (empty store, nothing typed)", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [storedUserRow(1, "persisted before restart", 1000)],
      hasMore: false,
      todos: null,
    });

    // Empty `useScratchpad` store — exact state after an app restart.
    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]).toBeUndefined();

    render(<ScratchpadWorkspace />);

    await waitFor(() => {
      expect(screen.getByText("persisted before restart")).toBeTruthy();
    });
    expect(mockEnsure).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledTimes(1);
    expect(
      (screen.getByTestId("scratchpad-promote") as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  // THE LOAD-BEARING CASE FINDING 4 ASKED FOR, and the one the branch never had:
  // the surface MOUNTED over an existing session shows the transcript that is
  // already in SQLite — nothing typed, nothing in the store poked, the re-attach
  // reached through the component. The session is pre-seeded because that is the
  // state a Space click lands in: the session is live, its rows are in SQLite, and
  // the pane has rendered nothing yet. (It cannot be reached from a COLD mount —
  // the first mount establishes the session AND stamps the entry marker, so the
  // second mount correctly re-reads nothing. That the marker is what makes the
  // guard correct is pinned separately, below.)
  it("shows the stored transcript on entry, before anything is typed (the re-attach has a trigger)", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [storedUserRow(1, "the prototype from last time", 1000)],
      hasMore: false,
      todos: null,
    });
    // The session is live; the transcript is NOT on screen. Exactly the state a
    // Space click lands in, and the state the branch shipped broken.
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });
    useSessions.setState({ activeSpacePath: "/tmp/my-space" });

    render(<ScratchpadWorkspace />);

    // THE READ. A re-attach re-reads the stored rows; without it the session is
    // attached and the pane is still blank.
    await waitFor(() => {
      expect(loadHistory).toHaveBeenCalledWith("sp-1");
    });
    // THE POINT OF THE FEATURE: the stored turn is on screen with the user having
    // typed NOTHING. No `sendPrompt`, no store poke.
    await waitFor(() => {
      expect(screen.getByText("the prototype from last time")).toBeTruthy();
    });
    expect(mockSendPrompt).not.toHaveBeenCalled();
    // …and it enables "Save Session" off the merged length alone, unchanged.
    expect(
      (screen.getByTestId("scratchpad-promote") as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  // THE GUARD'S TWO HALVES, because they are two different mistakes: a missing
  // read is the bug this branch shipped, and a redundant read on every mount is
  // the bug a naive fix ships. Entering a Space whose transcript was ALREADY
  // re-read this app run must not re-read it.
  it("re-reads the stored transcript at most once per Space per app run", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [storedUserRow(1, "read once", 1000)],
      hasMore: false,
      todos: null,
    });

    const first = render(<ScratchpadWorkspace />);
    await waitFor(() => {
      expect(mockEnsure).toHaveBeenCalledTimes(1);
      expect(loadHistory).toHaveBeenCalledTimes(1);
    });
    first.unmount();

    // Re-enter. The session is live and the marker says its rows were already
    // re-read, so the effect must stay out and NOT re-read a second time.
    render(<ScratchpadWorkspace />);
    await waitFor(() => {
      expect(useScratchpad.getState().resumedForSpace["/tmp/my-space"]).toBe(
        "sp-1",
      );
    });
    await new Promise((r) => setTimeout(r, 30));
    expect(mockEnsure).toHaveBeenCalledTimes(1);
    expect(loadHistory).toHaveBeenCalledTimes(1);
  });

  it("the Space round trip keeps the transcript on screen (send in A, leave for B, come back to A)", async () => {
    mockEnsure.mockResolvedValue(stubSession);
    mockSendPrompt.mockResolvedValue("end_turn");
    mockClear.mockResolvedValue(undefined);
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [],
      hasMore: false,
      todos: null,
    });
    registerTwoSpaces();

    render(<ScratchpadWorkspace />);

    // TURN 1 IN SPACE A, through the composer — the ordinary way a Scratchpad
    // gains a message. Notice we do NOT seed `useSessions.sessions`: a real
    // Scratchpad stays out of `useSessions.sessions` (ADR 0138) and must STILL
    // survive `selectSpace` -> `releaseUnseenTranscripts`.
    fireEvent.change(screen.getByLabelText("Scratchpad message"), {
      target: { value: "prototype the widget" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => {
      expect(mockSendPrompt).toHaveBeenCalledWith("sp-1", "prototype the widget");
    });
    await waitFor(() => {
      expect(screen.getByText("prototype the widget")).toBeTruthy();
    });

    // LEAVE FOR B and COME BACK, through `selectSpace` — the real navigation,
    // not `setState({ activeSpacePath })`, so the tab click's own release and
    // landing logic runs.
    await act(async () => {
      useSessions.getState().selectSpace("/tmp/other-space");
    });
    await waitFor(() => {
      expect(useSessions.getState().activeSpacePath).toBe("/tmp/other-space");
    });
    // Space B gets its OWN session on entry — the re-attach now fires for every
    // Space it is entered into, so a Space with no stored session cold-starts one
    // rather than waiting for a first message. Space A's session is untouched by
    // the trip, which is the part that matters.
    expect(
      useScratchpad.getState().sessionsBySpace["/tmp/other-space"]?.sessionId,
    ).toBe("sp-1");
    expect(
      useScratchpad.getState().sessionsBySpace["/tmp/my-space"]?.sessionId,
    ).toBe("sp-1");

    await act(async () => {
      useSessions.getState().selectSpace("/tmp/my-space");
    });

    // THE STORY THE CARD ASKED FOR. The transcript is still on screen: the
    // session survived the round trip and was never re-read over.
    await waitFor(() => {
      expect(screen.getByText("prototype the widget")).toBeTruthy();
    });
    expect(useScratchpad.getState().sessionsBySpace["/tmp/my-space"]?.sessionId).toBe(
      "sp-1",
    );
    // ONE wire call for Space A across the whole trip: the round trip must not
    // start a second session (and must not re-read a session it already read).
    expect(
      mockEnsure.mock.calls.filter(([p]) => p === "/tmp/my-space"),
    ).toHaveLength(1);
  });

  // THE IDENTITY PASS IN `loadResumedHistory`, pinned at the component — the layer
  // where a duplicate is visible. `mergeTranscript` cannot be blamed for this
  // and was not touched: it is shared by three tenants whose live windows ARE
  // reconciled upstream, and it does the one thing it is documented to do.
  //
  // THE DIRECTION IS THE WHOLE DEFECT, so it is measured rather than assumed.
  // Against the real helper, for one stored row and one live row of the same text:
  //
  //     stored NEWER than the live echo  -> 1 message   (the merge DEDUPES)
  //     stored OLDER  than the live echo  -> 2 messages  (the merge KEEPS BOTH)
  //
  // The guard is `msg.at <= maxHistoryAtByKey`, so a live row NEWER than the
  // newest stored row is appended — correctly, because on the coding surface that
  // shape means "a new message arrived during the load window". Here it means the
  // opposite: the live echo is the newer copy of a message that is ALREADY stored,
  // so the merge keeps both and the turn renders twice. The store's identity pass
  // is what removes the stored twin before the merge ever sees it.
  //
  // NOTE the clock the review described is the OTHER way round and does NOT
  // reproduce: a stored row stamped after the local echo's `Date.now()` is the
  // newer one, which is precisely the pair the merge already dedupes. What
  // reproduces is the reverse — and it is reachable, because `loadHistory` is a
  // separate IPC round trip from the turn's own commit and nothing orders the two
  // against the local clock.
  it("a re-attach landing on a Space with a live window does not render the committed turn twice", async () => {
    const storedAt = 5_000;
    vi.mocked(loadHistory).mockResolvedValue({
      rows: [storedUserRow(1, "the prompt I just sent", storedAt)],
      hasMore: false,
      todos: null,
    });
    mockSendPrompt.mockResolvedValue("end_turn");
    useScratchpad.setState({ sessionsBySpace: { "/tmp/my-space": stubSession } });
    useSessions.setState({
      messages: {
        "sp-1": [
          {
            kind: "user",
            text: "the prompt I just sent",
            // NEWER than the stored row — the pair the merge keeps both of.
            at: storedAt + 250,
          },
        ],
      },
    });

    render(<ScratchpadWorkspace />);

    await waitFor(() => {
      expect(loadHistory).toHaveBeenCalledWith("sp-1");
    });
    await waitFor(() => {
      expect(screen.getByText("the prompt I just sent")).toBeTruthy();
    });
    // THE STORE'S HALF FIRST, so a red here names the pass and not the renderer:
    // the stored twin of a message the live window already holds is dropped.
    expect(useScratchpad.getState().resumedHistory["sp-1"]).toHaveLength(0);
    // ONE bubble, not two. The count is the assertion; the text is the locator.
    expect(
      screen.getAllByText("the prompt I just sent"),
    ).toHaveLength(1);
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
    expect(useScratchpad.getState().loadingHistoryFor).toBeNull();
  });

  it("shows the Scratchpad explanation copy (not generic 'Send a prompt to start') when a fresh session is attached with zero messages", () => {
    // Entry-time `ensureSession` attaches a live session immediately on mount,
    // leaving `sessionId !== null` while `messages.length === 0`. The pane must
    // still explain what the Scratchpad is for instead of falling through to
    // `MessageList`'s generic "Send a prompt to start" hint.
    useScratchpad.setState({
      sessionsBySpace: { "/tmp/my-space": stubSession },
      resumedForSpace: { "/tmp/my-space": "sp-1" },
    });

    render(<ScratchpadWorkspace />);

    expect(
      screen.getByText(
        "Chat inside this Space — explore, ask questions, or prototype freely.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "Nothing here is saved to your session list unless you click Save Session.",
      ),
    ).toBeTruthy();
    expect(screen.queryByText("Send a prompt to start")).toBeNull();
  });
});
