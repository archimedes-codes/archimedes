import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Message } from "../../lib/sessionTypes";
import { rewindTranscriptToUserMessage } from "../../store/transcriptRewind";
import { useSessions } from "../../store/sessions";
import { usePermissions } from "../../store/permissions";
import { useTaskAssistant } from "../../store/taskAssistant";
import { useTasks } from "../../store/tasks";
import { resetStores } from "../../test/resetStores";
import TasksBoard from "../TasksBoard";
import TaskAssistantSidecar from "./TaskAssistantSidecar";

// The rewind is parked per test; this mocks the store helper, not the `lib/tauri`
// barrel, so the barrel mocker census is unaffected.
vi.mock("../../store/transcriptRewind", () => ({
  rewindTranscriptToUserMessage: vi.fn(),
}));

describe("TaskAssistantSidecar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders bg-chat island, loads per-Space sessions on mount, switches/starts sessions, and closes sidecar", () => {
    const loadSessions = vi.fn().mockResolvedValue(undefined);

    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions,
      activeSessionBySpace: { "/repo": "ta_sess_1" },
      sessionsBySpace: {
        "/repo": [
          {
            sessionId: "ta_sess_1",
            spacePath: "/repo",
            createdAt: 1_700_000_000_000,
            title: "Plan auth epic",
          },
          {
            sessionId: "ta_sess_2",
            spacePath: "/repo",
            createdAt: 1_700_000_050_000,
            title: null,
          },
        ],
      },
    });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    const island = screen.getByTestId("task-assistant-sidecar");
    // M3 Expressive: the island is the co-planar Standard Side Sheet — opaque
    // popover surface, `rounded-[20px]`, and co-planar with the board at xl
    // Floating M3 Expressive popup anchored to bottom-right so the board stays full width.
    expect(island.className).toContain("bg-popover");
    expect(island.className).toContain("rounded-[28px]");
    expect(island.className).toContain("fixed");
    // QUERIED BY ROLE, NOT BY TEXT: the header no longer PRINTS the name (the
    // leading slot is a status slot now), but the region still carries it — an
    // `<aside>` is implicitly `complementary` and keeps
    // `aria-label="Task Assistant"`. Precedent for asking an `<aside>` this way:
    // `App.workflows.test.tsx:322` on `NodeSettingsPanel`'s `<aside>`.
    expect(
      screen.getByRole("complementary", { name: "Task Assistant" }),
    ).toBeTruthy();
    expect(loadSessions).toHaveBeenCalledWith("/repo");
    expect(
      screen.getByTestId("task-assistant-session-title").textContent,
    ).toBe("Plan auth epic");

    fireEvent.click(
      screen.getByRole("button", { name: /Minimize Task Assistant/i }),
    );
    expect(useTaskAssistant.getState().sidecarOpen).toBe(false);
  });

  it("sends prompt on Enter and renders live messages + error banner", () => {
    const loadSessions = vi.fn().mockResolvedValue(undefined);
    const sendPrompt = vi.fn().mockResolvedValue(undefined);

    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions,
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_1" },
      errorBySpace: { "/repo": "provider unreachable" },
    });
    useSessions.setState({
      messages: {
        ta_1: [
          {
            kind: "user",
            text: "List our backlog",
            at: 1000,
          },
        ],
      },
    });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    expect(screen.getByText("List our backlog")).toBeTruthy();
    expect(screen.getByText("provider unreachable")).toBeTruthy();

    const textarea = screen.getByPlaceholderText(/Ask anything/);
    fireEvent.change(textarea, {
      target: { value: "Draft a ticket for caching" },
    });
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: false });

    expect(sendPrompt).toHaveBeenCalledWith(
      "/repo",
      "Draft a ticket for caching",
    );
  });

  // THE LEAK GUARD. THE SUBAGENT VIEW IS THE ONE SURFACE THAT DELIBERATELY DOES
  // NOT GROUP: `SubagentTranscript` uses the normal `groupConsecutiveFileWrites` grouping
  // (Task 1) because it is the only place a child's tool calls are visible at
  // all. THE TASK SIDECAR IS THE NEGATIVE CONTROL that proves that opt-out did
  // not leak here. Do NOT "simplify" this pin into the subagent view's own: it
  // asserts the collapsed row IS here on purpose. The sidecar calls the grouper
  // with NO argument, so a default that flipped to opt-out would silently ungroup
  // this transcript and nothing else in the suite would notice.
  it("still folds a run of two consecutive tool calls into one collapsed group row", () => {
    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta_1" },
    });
    useSessions.setState({
      messages: {
        ta_1: [
          { kind: "user", text: "what changed in the board?", at: 1000 },
          {
            kind: "tool-call",
            id: "tc-group-1",
            title: "list_board",
            status: "completed",
            at: 1001,
          },
          {
            kind: "tool-call",
            id: "tc-group-2",
            title: "get_task",
            status: "completed",
            at: 1002,
          },
        ],
      },
    });

    render(<TaskAssistantSidecar spacePath="/repo" />);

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

  it("toggles TaskAssistantSidecar from the floating FAB and ⌘J / Ctrl+J", () => {
    const loadSessions = vi.fn().mockResolvedValue(undefined);
    useSessions.setState({ activeSpacePath: "/repo" });
    useTasks.setState({
      load: vi.fn().mockResolvedValue(undefined),
      boardsBySpace: { "/repo": [] },
    });
    useTaskAssistant.setState({ loadSessions });

    render(<TasksBoard />);
    expect(screen.queryByTestId("task-assistant-sidecar")).toBeNull();
    expect(screen.getByTestId("task-assistant-fab")).toBeTruthy();

    fireEvent.click(screen.getByTestId("task-assistant-fab"));
    expect(screen.getByTestId("task-assistant-sidecar")).toBeTruthy();
    expect(screen.queryByTestId("task-assistant-fab")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /Minimize Task Assistant/i }));
    expect(screen.queryByTestId("task-assistant-sidecar")).toBeNull();
    expect(screen.getByTestId("task-assistant-fab")).toBeTruthy();

    fireEvent.keyDown(window, { key: "j", metaKey: true });
    expect(screen.getByTestId("task-assistant-sidecar")).toBeTruthy();

    fireEvent.keyDown(window, { key: "j", ctrlKey: true });
    expect(screen.queryByTestId("task-assistant-sidecar")).toBeNull();
  });
});

/**
 * Greptile #255 P1: a Task Assistant Resend or Edit that straddles a session switch
 * (or a Space switch — sessions are keyed per Space) must not write into the session
 * the user moved to, and a send must not overlap a rewind.
 */
describe("TaskAssistantSidecar — the rewind race (Greptile #255 P1)", () => {
  const rewind = vi.mocked(rewindTranscriptToUserMessage);

  function parkRewind(result: unknown): { settle: () => void } {
    let settle!: () => void;
    rewind.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          settle = () => resolve(result as never);
        }),
    );
    return { settle: () => settle() };
  }

  function seedUserTurn(sessionId: string, text: string) {
    const user: Message = { kind: "user", text, at: 900 };
    useSessions.setState({
      messages: {
        [sessionId]: [user, { kind: "agent-text", messageId: "m", text: "ok", at: 901 }],
      },
      inTurn: {},
    });
    return user;
  }

  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("does not resend chat A's prompt into the session the user switched to mid-rewind", async () => {
    seedUserTurn("ta_A", "resend me");
    const sendPrompt = vi.fn().mockResolvedValue(undefined);
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_A" },
    });
    const parked = parkRewind({ rawText: "resend me", editableText: "resend me", resendText: "resend me", taskBlockRaw: null, images: undefined });

    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("resend-user-message"));
    await act(async () => {
      useTaskAssistant.setState({ activeSessionBySpace: { "/repo": "ta_B" } });
    });
    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });

    expect(sendPrompt).not.toHaveBeenCalled();
  });

  it("does not put chat A's edited prose into the composer after the user switched sessions", async () => {
    seedUserTurn("ta_A", "edit me");
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta_A" },
    });
    const parked = parkRewind({ rawText: "edit me", editableText: "edit me", resendText: "edit me", taskBlockRaw: null, images: undefined });

    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("edit-user-message"));
    await act(async () => {
      useTaskAssistant.setState({ activeSessionBySpace: { "/repo": "ta_B" } });
    });
    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });

    const textarea = screen.getByPlaceholderText(/Ask anything/) as HTMLTextAreaElement;
    expect(textarea.value).toBe("");
  });

  it("does not put the edit into the composer after the user switched to another SPACE mid-rewind", async () => {
    seedUserTurn("ta_A", "edit me");
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta_A", "/other": "ta_X" },
    });
    const parked = parkRewind({ rawText: "edit me", editableText: "edit me", resendText: "edit me", taskBlockRaw: null, images: undefined });

    const { rerender } = render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("edit-user-message"));
    rerender(<TaskAssistantSidecar spacePath="/other" />);
    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });

    const textarea = screen.getByPlaceholderText(/Ask anything/) as HTMLTextAreaElement;
    expect(textarea.value).toBe("");
  });

  it("refuses a submit and disables Send while a rewind is in flight", async () => {
    seedUserTurn("ta_A", "resend me");
    const sendPrompt = vi.fn().mockResolvedValue(undefined);
    useTaskAssistant.setState({
      loadSessions: vi.fn().mockResolvedValue(undefined),
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_A" },
    });
    const parked = parkRewind({ rawText: "resend me", editableText: "resend me", resendText: "resend me", taskBlockRaw: null, images: undefined });

    render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.click(screen.getByTestId("resend-user-message"));
    const textarea = screen.getByPlaceholderText(/Ask anything/);
    fireEvent.change(textarea, { target: { value: "follow-up" } });
    const send = screen.getByRole("button", { name: "Send message" }) as HTMLButtonElement;
    expect(send.disabled).toBe(true);
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: false });
    expect(sendPrompt).not.toHaveBeenCalled();

    await act(async () => {
      parked.settle();
      await Promise.resolve();
    });
  });
});

/**
 * The header's leading slot is a STATUS slot. It used to print the name of a
 * surface the user opened themselves; it now says whether the session is WORKING,
 * is BLOCKED ON YOU, or is idle — and the arm that makes this more than a two-line
 * change is the middle one, because `sessionStatusOf`'s FIRST rule is that
 * `waiting` outranks `running`: a session holding a pending gate is blocked on the
 * user while its turn is still open, so a spinner bolted onto the raw `isInTurn`
 * flag would run at full speed while the assistant waits for a button press.
 */
describe("TaskAssistantSidecar — the working cue", () => {
  /**
   * Seed the one fact these cases are about. NO `useSessions.sessions` row on
   * purpose: the sidecar never reads one, because `list_sessions` retains its
   * session out through a `TenantFilter` whose `session_ids` is
   * `hidden_space_session_ids()` (Task Assistant + Scratchpad) and that
   * invisibility is exactly why the derivation passes `isLive: true` by hand
   * rather than calling `useSessionStatus`. A fixture that added a row would be
   * lying about the production shape.
   */
  function seedTurn(overrides: { inTurn?: boolean; prompt?: boolean } = {}) {
    useTaskAssistant.setState({
      sidecarOpen: true,
      // Stubbed on purpose: the REAL `loadSessions` calls the un-mocked
      // `list_sessions` IPC. Every other case in this file does the same.
      loadSessions: vi.fn().mockResolvedValue(undefined),
      activeSessionBySpace: { "/repo": "ta_1" },
    });
    useSessions.setState({
      inTurn: overrides.inTurn === false ? {} : { ta_1: true },
    });
    if (overrides.prompt) {
      // The REAL action, not a `setState` of its shape: `addPrompt` is what the
      // app's listener calls, so seeding through it pins the same field path the
      // status derivation reads (`prompts[sessionId]`).
      // Precedent: `TasksBoard.test.tsx:1353`.
      usePermissions.getState().addPrompt("ta_1", "req_1", {
        options: [],
        toolCall: { title: "Read src/a.ts" },
      });
    }
  }

  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("spins the house braille spinner while the session is in a turn", () => {
    seedTurn();

    render(<TaskAssistantSidecar spacePath="/repo" />);

    // STRUCTURAL, never a frame glyph: `BrailleSpinner` writes its frame into
    // `textContent` on an interval, so pinning a character would pin whichever
    // frame the interval happened to land on. `getByRole("status", { name })`
    // also pins decision D-3's announced label — the spinner must say "Working",
    // not ship the `"Loading..."` default.
    const el = screen.getByRole("status", { name: "Working" });
    expect(el.hasAttribute("data-braille-spinner")).toBe(true);
    // And the spinner is THE mark: one per sidecar, so no second live region
    // sneaks in beside it. Precedent for the structural query:
    // `SessionStatusMark.test.tsx:48`, `TasksBoard.test.tsx:1380`.
    expect(
      document.querySelectorAll("[data-braille-spinner]"),
    ).toHaveLength(1);
  });

  it("shows the waiting affordance instead of spinning when a gate is pending", () => {
    // The case that proves the spinner does not lie: `inTurn` is TRUE *and* the
    // session holds a permission prompt, so the two candidate answers disagree.
    // A regression that swaps `status` back to the raw `isInTurn` fails HERE and
    // only here — which is the whole reason this case exists.
    seedTurn({ prompt: true });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    expect(screen.queryByRole("status", { name: "Working" })).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
    const waiting = screen.getByRole("img", { name: "Waiting for you" });
    expect(waiting.classList.contains("text-warning")).toBe(true);
  });

  it("shows the Bot icon when idle", () => {
    seedTurn({ inTurn: false });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    // No spinner, no `?`: idle is neither working nor blocked.
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.queryByRole("img", { name: "Waiting for you" })).toBeNull();
    // …and the region it replaced still names itself, so dropping the printed
    // label cost the surface nothing a screen reader could tell.
    expect(
      screen.getByRole("complementary", { name: "Task Assistant" }),
    ).toBeTruthy();
  });

  it("reaches a fourth conversation through the history panel, not the three-item FAB menu", () => {
    // The FAB's quick-resume is capped at three ON PURPOSE (`FloatingAssistantShell`
    // slices to 3), so with four sessions the fourth had NO route back from the UI at
    // all. This is that route: one toggle, the whole per-Space list, newest first.
    //
    // FIVE sessions, so the assertion is about the list being COMPLETE and not about
    // the cap — a regression that rendered three here would pass a three-item pin.
    const resumeSession = vi.fn().mockResolvedValue(undefined);
    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions: vi.fn().mockResolvedValue(undefined),
      resumeSession,
      activeSessionBySpace: { "/repo": "ta_1" },
      sessionsBySpace: {
        "/repo": [4, 3, 2, 1, 0].map((n) => ({
          sessionId: `ta_${n}`,
          spacePath: "/repo",
          createdAt: 1_700_000_000_000 + n * 1000,
          title: `Conversation ${n}`,
        })),
      },
    });

    render(<TaskAssistantSidecar spacePath="/repo" />);

    // Closed by default: the header stays a header until somebody asks for history.
    expect(screen.queryByTestId("task-assistant-history")).toBeNull();

    fireEvent.click(screen.getByTestId("task-assistant-history-toggle"));
    const items = screen.getAllByTestId("task-assistant-history-item");
    expect(items).toHaveLength(5);
    // Newest first, matching the order the FAB menu shows them in.
    expect(items.map((el) => el.getAttribute("data-session-id"))).toEqual([
      "ta_4",
      "ta_3",
      "ta_2",
      "ta_1",
      "ta_0",
    ]);
    // The active conversation is MARKED, so the panel answers "where am I" and not
    // merely "here is a list". `data-active` and not `aria-current`: `aria-current`
    // has a fixed enumeration of PAGE semantics ("page", "step", "location", …) and
    // "true" is not one of them, so the valid spelling for a list row is the plain
    // attribute and `getByRole` queries stay unaffected.
    const active = items.find((el) => el.getAttribute("data-active") === "true");
    expect(active?.getAttribute("data-session-id")).toBe("ta_1");

    // The LAST item is the one the FAB menu cannot show.
    fireEvent.click(items[4]!);
    expect(resumeSession).toHaveBeenCalledWith("/repo", "ta_0");
    expect(screen.queryByTestId("task-assistant-history")).toBeNull();
  });

  it("drops a send whose Space changed while it was awaiting", async () => {
    // THE STALE-TARGET GUARD. `submit` awaits the image reads and the mention
    // expansion; a Space switch inside that window must cancel the send rather than
    // deliver Space A's text to Space B — `sendPrompt` resolves its session from the
    // LIVE per-Space selection, so an unguarded send lands wherever the user went.
    //
    // The mention-expansion path is taken (the text carries a `$`), which is the
    // arm with a real await and no image I/O to stub.
    const sendPrompt = vi.fn().mockResolvedValue(undefined);
    useTaskAssistant.setState({
      sidecarOpen: true,
      loadSessions: vi.fn().mockResolvedValue(undefined),
      sendPrompt,
      activeSessionBySpace: { "/repo": "ta_1", "/other": "ta_2" },
    });

    const { rerender } = render(<TaskAssistantSidecar spacePath="/repo" />);
    fireEvent.change(screen.getByPlaceholderText(/Ask anything/), {
      target: { value: "$review the plan" },
    });

    // Fire the send, then move the Space BEFORE its awaits settle.
    fireEvent.keyDown(screen.getByPlaceholderText(/Ask anything/), {
      key: "Enter",
      shiftKey: false,
    });
    rerender(<TaskAssistantSidecar spacePath="/other" />);
    await act(async () => {
      await Promise.resolve();
    });

    expect(sendPrompt).not.toHaveBeenCalled();
  });
});
