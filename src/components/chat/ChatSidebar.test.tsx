import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ChatSessionRecord } from "../../lib/tauri";
import { useChat } from "../../store/chat";
import { usePermissions } from "../../store/permissions";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import ChatSidebar from "./ChatSidebar";

/**
 * NO `vi.mock("../../lib/tauri")` here, on purpose. `ChatSidebar` is the rail: it
 * reads its list from `useChat` and dispatches two store actions, so every case
 * below is a prop/store assertion, not an IPC one — the shape the barrel seam
 * prefers (the reading `TaskCard.test.tsx` and `workflowGraph.test.ts` carry in
 * `src/lib/tauriBarrel.test.ts`'s census notes). The actions are replaced with
 * `vi.fn()`s on the store instead, which is how the session-sidecar tests
 * pins the same shape.
 */

function record(
  sessionId: string,
  title: string | null,
  createdAt = 1000,
  archived = false,
): ChatSessionRecord {
  return { sessionId, createdAt, title, archived };
}

function rowOf(title: string): HTMLElement {
  const row = screen.getByText(title).closest('[role="button"]');
  if (!row) throw new Error(`No row button found for "${title}"`);
  return row as HTMLElement;
}

describe("ChatSidebar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("lists the sessions by title", () => {
    useChat.setState({
      sessions: [
        record("chat_1", "Refactor notes"),
        record("chat_2", "Explain CAP theorem"),
      ],
    });

    render(<ChatSidebar />);

    expect(screen.getByTestId("chat-sidebar")).toBeTruthy();
    expect(screen.getByText("Refactor notes")).toBeTruthy();
    expect(screen.getByText("Explain CAP theorem")).toBeTruthy();
  });

  it("falls back to Untitled when a record carries no title", () => {
    // `chat_list_sessions` LEFT JOINs `sessions` for the title, so a session
    // whose title was never written answers `null` — the row still has to read
    // as something.
    useChat.setState({
      sessions: [record("chat_1", null), record("chat_2", "Titled")],
    });

    render(<ChatSidebar />);

    expect(screen.getAllByText("Untitled")).toHaveLength(1);
    expect(screen.getByText("Titled")).toBeTruthy();
  });

  it("clicking a row resumes that session", () => {
    const resumeSession = vi.fn().mockResolvedValue(undefined);
    useChat.setState({
      sessions: [record("chat_1", "Refactor notes")],
      resumeSession,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByText("Refactor notes"));

    expect(resumeSession).toHaveBeenCalledWith("chat_1");
  });

  it("marks the active row with M3 secondary-container pill (matching Spaces)", () => {
    useChat.setState({
      activeSessionId: "chat_1",
      sessions: [record("chat_1", "Refactor notes"), record("chat_2", "Other")],
    });

    render(<ChatSidebar />);

    expect(rowOf("Refactor notes").className).toContain("bg-m3-secondary-container");
    expect(rowOf("Other").className).not.toContain("bg-m3-secondary-container");
  });

  it("New Session opens the scratchpad-backed New Session view WITHOUT starting a regular chat", () => {
    const startSession = vi.fn().mockResolvedValue("chat_should_not_exist");
    useChat.setState({
      activeSessionId: "chat_live",
      sessions: [record("chat_live", "Live")],
      startSession,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByRole("button", { name: "New Session" }));

    expect(useChat.getState().scratchpadOpen).toBe(true);
    expect(startSession).not.toHaveBeenCalled();
  });

  it("New Session goes through the store's setScratchpadOpen verb", () => {
    const setScratchpadOpen = vi.fn();
    useChat.setState({
      activeSessionId: "chat_live",
      sessions: [record("chat_live", "Live")],
      setScratchpadOpen,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByRole("button", { name: "New Session" }));

    expect(setScratchpadOpen).toHaveBeenCalledWith(true);
  });

  it("New Session keeps the LEFT chat attached, so clicking back into it issues resume cleanly", () => {
    const resumeSession = vi.fn().mockResolvedValue(undefined);
    useChat.setState({
      activeSessionId: "chat_live",
      attachedSessionIds: ["chat_live"],
      sessions: [record("chat_live", "Live")],
      resumeSession,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByRole("button", { name: "New Session" }));

    expect(useChat.getState().scratchpadOpen).toBe(true);
    expect(useChat.getState().attachedSessionIds).toContain("chat_live");

    fireEvent.click(screen.getByText("Live"));
    expect(resumeSession).toHaveBeenCalledWith("chat_live");
  });

  it("says so when there is no history yet", () => {
    render(<ChatSidebar />);

    expect(screen.getByTestId("chat-sidebar")).toBeTruthy();
    expect(screen.getByText(/No chats yet/i)).toBeTruthy();
    expect(screen.getByRole("button", { name: "New Session" })).toBeTruthy();
  });

  it("renders as a flex-fill body div (not a nested fixed-width aside) so it fits LeftSidebarShell", () => {
    render(<ChatSidebar />);

    const root = screen.getByTestId("chat-sidebar");
    expect(root.tagName).toBe("DIV");
    expect(root.style.width).toBe("");
    expect(root.className).toContain("flex-1");
  });

  it("calls onReturnToWorkspace when clicking New Session or a session row", () => {
    const onReturnToWorkspace = vi.fn();
    const resumeSession = vi.fn().mockResolvedValue(undefined);
    useChat.setState({
      sessions: [record("chat_1", "Refactor notes")],
      resumeSession,
    });

    render(<ChatSidebar onReturnToWorkspace={onReturnToWorkspace} />);

    fireEvent.click(screen.getByRole("button", { name: "New Session" }));
    expect(onReturnToWorkspace).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByText("Refactor notes"));
    expect(onReturnToWorkspace).toHaveBeenCalledTimes(2);
    expect(resumeSession).toHaveBeenCalledWith("chat_1");
  });

  it("places traffic-light dots on the RIGHT and keeps idle timestamps with a muted dot", () => {
    useChat.setState({
      activeSessionId: "chat_run",
      attachedSessionIds: ["chat_run", "chat_wait", "chat_live"],
      sessions: [
        record("chat_run", "Working chat", 4000),
        record("chat_wait", "Waiting chat", 3000),
        record("chat_live", "Idle live chat", 2000),
        record("chat_stored", "Stored chat", 1000),
      ],
    });
    useSessions.setState({
      inTurn: { chat_run: true, chat_wait: true },
    });
    usePermissions.setState({
      prompts: {
        chat_wait: [
          {
            requestId: "p1",
            toolTitle: "Read file",
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          },
        ],
      },
    });

    render(<ChatSidebar />);

    const runRow = rowOf("Working chat");
    const waitRow = rowOf("Waiting chat");
    const liveRow = rowOf("Idle live chat");
    const storedRow = rowOf("Stored chat");

    const workingDot = runRow.querySelector(
      '[data-testid="sidebar-session-indicator"]',
    )!;
    const attentionDot = waitRow.querySelector(
      '[data-testid="sidebar-session-indicator"]',
    )!;
    expect(workingDot.getAttribute("data-indicator")).toBe("working");
    expect(workingDot.className).toContain("bg-success");
    expect(attentionDot.getAttribute("data-indicator")).toBe("attention");
    expect(attentionDot.className).toContain("bg-attention");
    expect(runRow.querySelector("[data-braille-spinner]")).toBeNull();
    expect(waitRow.querySelector('[data-dot="waiting"]')).toBeNull();

    // Title is the FIRST child (no leading dot); status dot sits AFTER the title.
    expect(runRow.firstElementChild?.textContent).toBe("Working chat");
    expect(
      runRow.firstElementChild!.compareDocumentPosition(workingDot) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      waitRow.firstElementChild!.compareDocumentPosition(attentionDot) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(runRow.textContent).toBe("Working chat");
    expect(waitRow.textContent).toBe("Waiting chat");

    // Idle rows keep their recency stamp beside one muted dot in the same
    // trailing cluster; neither the old ring nor a spinner returns.
    for (const row of [liveRow, storedRow] as const) {
      const dot = row.querySelector(
        '[data-testid="sidebar-session-indicator"]',
      )!;
      expect(dot.getAttribute("data-indicator")).toBe("idle");
      expect(dot.className).toContain("bg-current/30");
      // These fixtures use epoch timestamps, so the existing relative-time
      // formatter deliberately renders a date rather than "now".
      expect(dot.parentElement!.textContent).toBe("Jan 1, 1970");
      expect(row.querySelectorAll("[data-dot]")).toHaveLength(0);
      expect(row.querySelector('[role="status"]')).toBeNull();
    }
  });

  it("keeps the archived row DOM unchanged and adds no sidebar traffic light", () => {
    useChat.setState({
      sessions: [record("chat_arch", "Old chat", 1000, true)],
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByText("Archived"));

    const row = rowOf("Old chat");
    expect(
      row.querySelector('[data-testid="sidebar-session-indicator"]'),
    ).toBeNull();
    expect(row.children).toHaveLength(4);
    expect(row.textContent).toBe("Old chatJan 1, 1970");
    expect(row.children[1].className).toBe("group-hover:hidden");
    expect(row.children[1].textContent).toBe("Jan 1, 1970");
    expect(row.lastElementChild!.getAttribute("aria-label")).toBe(
      "Delete Old chat",
    );
  });

  it("supports stopping a live chat, archiving, unarchiving, and confirmed deletion", () => {
    const stopSession = vi.fn().mockResolvedValue(undefined);
    const archiveSession = vi.fn().mockResolvedValue(undefined);
    const unarchiveSession = vi.fn().mockResolvedValue(undefined);
    const deleteSession = vi.fn().mockResolvedValue(undefined);

    useChat.setState({
      attachedSessionIds: ["chat_live"],
      sessions: [
        record("chat_live", "Active chat", 2000, false),
        record("chat_arch", "Old chat", 1000, true),
      ],
      stopSession,
      archiveSession,
      unarchiveSession,
      deleteSession,
    });

    render(<ChatSidebar />);

    // Stop and Archive hover actions on active row.
    fireEvent.click(screen.getByRole("button", { name: "Stop Active chat" }));
    expect(stopSession).toHaveBeenCalledWith("chat_live");

    fireEvent.click(screen.getByRole("button", { name: "Archive Active chat" }));
    expect(archiveSession).toHaveBeenCalledWith("chat_live");

    // Expand Archived section to reveal Old chat with Unarchive + Delete.
    fireEvent.click(screen.getByText("Archived"));
    expect(screen.getByText("Old chat")).toBeTruthy();
    const archivedRow = rowOf("Old chat");
    expect(
      archivedRow.querySelector('[data-testid="sidebar-session-indicator"]'),
    ).toBeNull();
    expect(archivedRow.children).toHaveLength(4);
    expect(archivedRow.children[1].className).toBe("group-hover:hidden");
    expect(archivedRow.children[1].textContent).toBe("Jan 1, 1970");

    fireEvent.click(screen.getByRole("button", { name: "Unarchive Old chat" }));
    expect(unarchiveSession).toHaveBeenCalledWith("chat_arch");

    // Delete opens confirm dialog before calling deleteSession.
    fireEvent.click(screen.getByRole("button", { name: "Delete Old chat" }));
    expect(deleteSession).not.toHaveBeenCalled();
    expect(screen.getByText("Delete session?")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    expect(deleteSession).toHaveBeenCalledWith("chat_arch");
  });

  it("deletes all archived chats via the Archived header hover button after confirmation", () => {
    const deleteSession = vi.fn().mockResolvedValue(undefined);
    useChat.setState({
      sessions: [
        record("chat_live", "Keep me", 3000, false),
        record("chat_a1", "Old 1", 2000, true),
        record("chat_a2", "Old 2", 1000, true),
      ],
      deleteSession,
    });

    render(<ChatSidebar />);

    fireEvent.click(
      screen.getByRole("button", { name: "Delete all archived chats" }),
    );
    expect(screen.getByText("Delete 2 archived chats?")).toBeTruthy();
    expect(deleteSession).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Delete all" }));
    expect(deleteSession).toHaveBeenCalledTimes(2);
    expect(deleteSession).toHaveBeenCalledWith("chat_a1");
    expect(deleteSession).toHaveBeenCalledWith("chat_a2");
  });

  it("renders New Session at the top with no + icon button on the Chats header", () => {
    const onReturnToWorkspace = vi.fn();
    useChat.setState({
      activeSessionId: "chat_1",
      sessions: [record("chat_1", "Saved chat")],
    });

    render(<ChatSidebar onReturnToWorkspace={onReturnToWorkspace} />);

    const newSessionBtn = screen.getByRole("button", { name: "New Session" });
    expect(newSessionBtn.getAttribute("aria-pressed")).toBe("false");
    expect(newSessionBtn.getAttribute("title")).toBe("New Session  ⌘N");
    expect(rowOf("Saved chat").className).toContain("bg-m3-secondary-container");

    // No + button next to the Chats heading.
    const chatsHeader = screen.getByText("Chats").parentElement!;
    expect(chatsHeader.querySelector("button")).toBeNull();
    expect(screen.queryByRole("button", { name: "Scratchpad" })).toBeNull();

    // Clicking New Session opens the New Session view and dims the selected chat row.
    fireEvent.click(newSessionBtn);
    expect(useChat.getState().scratchpadOpen).toBe(true);
    expect(newSessionBtn.getAttribute("aria-pressed")).toBe("true");
    expect(rowOf("Saved chat").className).not.toContain("bg-m3-secondary-container");
    expect(onReturnToWorkspace).toHaveBeenCalledTimes(1);

    // Clicking New Session again keeps the New Session view open (does not toggle off).
    fireEvent.click(newSessionBtn);
    expect(useChat.getState().scratchpadOpen).toBe(true);
  });
});
