import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useAppMode } from "../../store/appMode";
import { useMail } from "../../store/mail";
import { useMailAi } from "../../store/mailAi";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import MailSessionSidecar from "./MailSessionSidecar";

describe("MailSessionSidecar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders ADR 0097 bg-chat island, loads sessions on mount, switches/starts sessions, and closes sidecar", () => {
    const loadMailSessions = vi.fn().mockResolvedValue(undefined);
    const startMailSession = vi.fn().mockResolvedValue("mail_sess_new");
    const resumeMailSession = vi.fn().mockResolvedValue(undefined);

    useAppMode.setState({ mailSidecarOpen: true });
    useMail.setState({ activeAccountId: "acc_1", activeThreadId: "t1" });
    useMailAi.setState({
      loadMailSessions,
      startMailSession,
      resumeMailSession,
      mailSessions: [
        {
          sessionId: "mail_sess_1",
          accountId: "acc_1",
          threadId: "t1",
          kind: "mail_sidecar",
          createdAtMs: 1_700_000_000_000,
        },
        {
          sessionId: "mail_sess_2",
          accountId: "acc_1",
          threadId: "t2",
          kind: "mail_sidecar",
          createdAtMs: 1_700_000_050_000,
        },
      ],
    });

    render(<MailSessionSidecar />);

    const island = screen.getByTestId("mail-session-sidecar");
    expect(island.className).toContain("bg-chat");
    expect(island.style.width).toBe("400px");
    expect(screen.getByText("Mail Assistant")).toBeTruthy();
    expect(loadMailSessions).toHaveBeenCalledTimes(1);

    // Switch session via switcher
    const switcher = screen.getByRole("combobox", { name: /Mail sessions/i });
    fireEvent.click(switcher);
    fireEvent.click(screen.getByRole("option", { name: /mail_sess_2/i }));
    expect(resumeMailSession).toHaveBeenCalledWith("mail_sess_2");

    // Start new session
    fireEvent.click(screen.getByRole("button", { name: /New Session/i }));
    expect(startMailSession).toHaveBeenCalledWith("acc_1", "t1");

    // Close sidecar
    fireEvent.click(screen.getByRole("button", { name: /Close Mail Assistant/i }));
    expect(useAppMode.getState().mailSidecarOpen).toBe(false);
  });

  it("offers ONLY resumable mail_sidecar sessions in the picker, and keeps the space_handoff rows on the store", () => {
    // `list_mail_sessions` returns BOTH kinds, but `resume_mail_session`'s
    // `assert_is_mail_session` guard accepts only ids in
    // `mail_sidecar_session_ids()` or rows whose cwd is the mail workspace — and a
    // `space_handoff` row's cwd is the user's Space directory. So an option for a
    // handoff row is an option that ALWAYS errors. The store keeps both, because
    // the handoff rows back the "open in Spaces" handoff and
    // `startMailSession`'s refresh deliberately lists all.
    const loadMailSessions = vi.fn().mockResolvedValue(undefined);
    const resumeMailSession = vi.fn().mockResolvedValue(undefined);

    useMailAi.setState({
      loadMailSessions,
      resumeMailSession,
      mailSessions: [
        {
          sessionId: "mail_sess_1",
          accountId: "acc_1",
          threadId: "t1",
          kind: "mail_sidecar",
          createdAtMs: 1_700_000_000_000,
        },
        {
          sessionId: "handoff_sess_9",
          accountId: "acc_1",
          threadId: "t1",
          kind: "space_handoff",
          createdAtMs: 1_700_000_050_000,
        },
      ],
    });

    render(<MailSessionSidecar />);

    const switcher = screen.getByRole("combobox", { name: /Mail sessions/i });
    fireEvent.click(switcher);
    const options = screen.getAllByRole("option");
    expect(options).toHaveLength(1);
    expect(options[0]!.textContent).toContain("mail_sess_1");
    expect(screen.queryByRole("option", { name: /handoff_sess_9/i })).toBeNull();

    // The store itself is NOT filtered — the picker is.
    expect(useMailAi.getState().mailSessions.map((s) => s.sessionId)).toEqual([
      "mail_sess_1",
      "handoff_sess_9",
    ]);
  });

  it("merges resumedHistory and live useSessions messages (deduped) and renders via MessageBubble", () => {
    const loadMailSessions = vi.fn().mockResolvedValue(undefined);
    useMailAi.setState({
      loadMailSessions,
      activeMailSessionId: "mail_sess_1",
      resumedHistory: {
        mail_sess_1: [
          { kind: "user", text: "Check thread history", at: 100 },
          {
            kind: "agent-text",
            messageId: "m_hist",
            text: "History reply text",
            at: 101,
          },
        ],
      },
    });
    useSessions.setState({
      activeSessionId: "space_sess_1",
      activeSpacePath: "/tmp/space",
      messages: {
        mail_sess_1: [
          // Duplicate of resumed history row
          { kind: "user", text: "Check thread history", at: 100 },
          // New live reasoning + tool call + response
          {
            kind: "agent-thought",
            messageId: "th_1",
            text: "Inspecting JMAP messages",
            at: 200,
          },
          {
            kind: "tool-call",
            id: "tc_1",
            title: "mail_get_thread",
            status: "completed",
            at: 201,
          },
          {
            kind: "agent-text",
            messageId: "m_live",
            text: "Live reply text",
            at: 202,
          },
        ],
      },
    });

    render(<MailSessionSidecar />);

    // Deduped user message appears only once
    expect(screen.getAllByText("Check thread history")).toHaveLength(1);
    expect(screen.getByText("History reply text")).toBeTruthy();
    expect(screen.getByText("Live reply text")).toBeTruthy();
    // ToolCallCard renders title
    expect(screen.getByText("mail_get_thread")).toBeTruthy();
    // Spaces state untouched
    expect(useSessions.getState().activeSessionId).toBe("space_sess_1");
    expect(useSessions.getState().activeSpacePath).toBe("/tmp/space");
  });

  it("submits composer prompt on Enter (and Send click) without mutating Spaces active session", () => {
    const loadMailSessions = vi.fn().mockResolvedValue(undefined);
    const sendMailPrompt = vi.fn().mockResolvedValue(undefined);

    useSessions.setState({
      activeSessionId: "space_sess_1",
      activeSpacePath: "/tmp/space",
    });
    useMail.setState({ activeAccountId: "acc_1", activeThreadId: "t1" });
    useMailAi.setState({
      loadMailSessions,
      sendMailPrompt,
      activeMailSessionId: "mail_sess_1",
    });

    render(<MailSessionSidecar />);

    const textarea = screen.getByPlaceholderText(
      /Ask Mail Assistant/i,
    ) as HTMLTextAreaElement;

    // Shift+Enter does NOT submit
    fireEvent.change(textarea, { target: { value: "Line 1" } });
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: true });
    expect(sendMailPrompt).not.toHaveBeenCalled();

    // Enter submits and clears draft
    fireEvent.keyDown(textarea, { key: "Enter", shiftKey: false });
    expect(sendMailPrompt).toHaveBeenCalledWith("Line 1", {
      accountId: "acc_1",
      threadId: "t1",
    });
    expect(textarea.value).toBe("");

    // Send button also submits
    fireEvent.change(textarea, { target: { value: "Find invoices from Q3" } });
    fireEvent.click(screen.getByRole("button", { name: /Send message/i }));
    expect(sendMailPrompt).toHaveBeenCalledWith("Find invoices from Q3", {
      accountId: "acc_1",
      threadId: "t1",
    });
    expect(useSessions.getState().activeSessionId).toBe("space_sess_1");
    expect(useSessions.getState().activeSpacePath).toBe("/tmp/space");
  });
});
