import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ChatSessionRecord } from "../../lib/tauri";
import { useChat } from "../../store/chat";
import { resetStores } from "../../test/resetStores";
import ChatSidebar from "./ChatSidebar";

/**
 * NO `vi.mock("../../lib/tauri")` here, on purpose. `ChatSidebar` is the rail: it
 * reads its list from `useChat` and dispatches two store actions, so every case
 * below is a prop/store assertion, not an IPC one — the shape the barrel seam
 * prefers (the reading `TaskCard.test.tsx` and `workflowGraph.test.ts` carry in
 * `src/lib/tauriBarrel.test.ts`'s census notes). The actions are replaced with
 * `vi.fn()`s on the store instead, which is how `MailSessionSidecar.test.tsx`
 * pins the same shape.
 */

function record(
  sessionId: string,
  title: string | null,
  createdAt = 1000,
): ChatSessionRecord {
  return { sessionId, createdAt, title };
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

  it("marks the active row", () => {
    useChat.setState({
      activeSessionId: "chat_1",
      sessions: [record("chat_1", "Refactor notes"), record("chat_2", "Other")],
    });

    render(<ChatSidebar />);

    // `getAttribute` rather than `toHaveAttribute`: this repo configures no
    // jest-dom matchers (`vitest.config`'s setup file stubs the environment only).
    expect(
      screen.getByRole("button", { name: /Refactor notes/ }).getAttribute(
        "aria-pressed",
      ),
    ).toBe("true");
    expect(
      screen.getByRole("button", { name: /Other/ }).getAttribute("aria-pressed"),
    ).toBe("false");
  });

  it("New chat clears the active id WITHOUT starting a session", () => {
    // Starting on click would write an empty `chat_sessions` row for every
    // mis-click, so the click only returns the surface to the no-session state
    // and the first prompt is what mints the session.
    const startSession = vi.fn().mockResolvedValue("chat_should_not_exist");
    useChat.setState({
      activeSessionId: "chat_live",
      sessions: [record("chat_live", "Live")],
      startSession,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByRole("button", { name: /New chat/i }));

    expect(useChat.getState().activeSessionId).toBeNull();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("New chat goes through the store's clearActiveSession verb", () => {
    // THE WIRING, pinned so nobody "simplifies" it back to a bare `setState`.
    // Clearing `activeSessionId` by hand leaves the resume token alone, and the
    // token is what a resume still in flight consults before rolling the selection
    // back — so a hand-written clear lets a resume that fails AFTER this click put
    // the dismissed chat straight back on screen. Only the store can bump its own
    // closure token, so the rail must call the verb. `store/chat.test.ts` pins the
    // consequence; this pins that the rail actually uses it.
    const clearActiveSession = vi.fn();
    useChat.setState({
      activeSessionId: "chat_live",
      sessions: [record("chat_live", "Live")],
      clearActiveSession,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByRole("button", { name: /New chat/i }));

    expect(clearActiveSession).toHaveBeenCalledTimes(1);
    // The spy replaced the verb, so the field it would have cleared is untouched
    // — the assertion below is what proves the click dispatched the VERB rather
    // than writing the field itself.
    expect(useChat.getState().activeSessionId).toBe("chat_live");
  });

  it("New chat keeps the LEFT chat attached, so clicking back into it issues no resume", () => {
    // Leaving a chat does not close its Worker — the rail has no close verb and
    // neither has the store — so the id stays ATTACHED. If the click cleared the
    // attached set along with the active id, clicking the row again would be the
    // one path that puts a SECOND Worker onto a live session (the engine's
    // `attach` has no already-attached check and drops the displaced handle
    // without `send_close`, whose exit fires `session-stalled`). The store owns
    // the refusal; the rail's job is to not erase the evidence for it.
    const resumeSession = vi.fn().mockResolvedValue(undefined);
    useChat.setState({
      activeSessionId: "chat_live",
      attachedSessionIds: ["chat_live"],
      sessions: [record("chat_live", "Live")],
      resumeSession,
    });

    render(<ChatSidebar />);
    fireEvent.click(screen.getByRole("button", { name: /New chat/i }));

    expect(useChat.getState().activeSessionId).toBeNull();
    expect(useChat.getState().attachedSessionIds).toContain("chat_live");

    // And back into the same row: the rail dispatches its one store action, and
    // the store is what turns it into a no-op (pinned in `store/chat.test.ts`).
    fireEvent.click(screen.getByText("Live"));
    expect(resumeSession).toHaveBeenCalledWith("chat_live");
  });

  it("says so when there is no history yet", () => {
    render(<ChatSidebar />);

    expect(screen.getByTestId("chat-sidebar")).toBeTruthy();
    expect(screen.getByText(/No chats yet/i)).toBeTruthy();
    // The button is still there — a first-time person needs the enabled
    // composer, and the rail must not imply the surface is broken.
    expect(screen.getByRole("button", { name: /New chat/i })).toBeTruthy();
  });
});
