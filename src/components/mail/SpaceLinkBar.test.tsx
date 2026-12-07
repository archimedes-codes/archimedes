import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type {
  MailSpaceLink,
  MailThreadDetail,
  MailThreadSummary,
  SpaceRow,
  TaskRow,
} from "../../lib/tauri";
import { useAppMode } from "../../store/appMode";
import { useMail } from "../../store/mail";
import { useMailAi } from "../../store/mailAi";
import { useMailLinks } from "../../store/mailLinks";
import { useSessions } from "../../store/sessions";
import { resetStores } from "../../test/resetStores";
import MailThreadList from "./MailThreadList";
import SpaceLinkBar from "./SpaceLinkBar";

const SPACES: SpaceRow[] = [
  {
    path: "/spaces/alpha",
    createdAt: 1_700_000_000_000,
    lastOpenedAt: 1_700_000_000_000,
    trusted: true,
  },
  {
    path: "/spaces/beta",
    createdAt: 1_700_000_000_000,
    lastOpenedAt: 1_700_000_000_000,
    trusted: false,
  },
];

const SUGGESTED_LINK: MailSpaceLink = {
  id: "lnk_1",
  accountId: "acc_1",
  threadId: "t1",
  spacePath: "/spaces/alpha",
  taskId: null,
  state: "suggested",
  source: "heuristic",
  reason: "Sender domain matches alpha.dev",
  confidence: 0.85,
  updatedAtMs: 1_700_000_000_000,
};

const CONFIRMED_LINK: MailSpaceLink = {
  ...SUGGESTED_LINK,
  id: "lnk_2",
  spacePath: "/spaces/beta",
  state: "confirmed",
  source: "manual",
  reason: "Confirmed by user",
  confidence: 1.0,
};

const DISMISSED_LINK: MailSpaceLink = {
  ...SUGGESTED_LINK,
  id: "lnk_dismissed",
  spacePath: "/spaces/gamma",
  state: "dismissed",
  reason: "Not related",
};

function makeSummary(
  overrides: Partial<MailThreadSummary> = {},
): MailThreadSummary {
  return {
    id: "t1",
    accountId: "acc_1",
    subject: "Fix parser crash on empty input",
    snippet: "Stack trace points to lexer.rs line 42",
    participants: [{ name: "Bob", email: "bob@alpha.dev" }],
    lastReceivedAt: 1_700_000_000_000,
    messageCount: 1,
    unreadCount: 1,
    isFlagged: false,
    hasAttachments: false,
    smartCategory: "people",
    mailboxIds: ["mb_inbox"],
    spaceLinks: [SUGGESTED_LINK, DISMISSED_LINK],
    ...overrides,
  };
}

function makeThreadDetail(
  overrides: Partial<MailThreadSummary> = {},
): MailThreadDetail {
  return {
    summary: makeSummary(overrides),
    messages: [],
  };
}

const CREATED_TASK: TaskRow = {
  id: "tsk_42",
  spacePath: "/spaces/alpha",
  number: 42,
  title: "Fix parser crash on empty input",
  body: "Stack trace points to lexer.rs line 42",
  stageSlug: "todo",
  sortOrder: 0,
  specPath: null,
  archived: false,
  tags: "",
  createdAt: 1_700_000_000_000,
  updatedAt: 1_700_000_000_000,
};

describe("SpaceLinkBar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useSessions.setState({ spaces: SPACES });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    cleanup();
  });

  it("renders nothing when no thread is selected", () => {
    const { container } = render(<SpaceLinkBar />);
    expect(container.firstChild).toBeNull();
  });

  it("renders Check Spaces button even when 0 non-dismissed links exist and launches Tier-2 agent prompt", () => {
    useMail.setState({
      activeThread: makeThreadDetail({ spaceLinks: [DISMISSED_LINK] }),
    });
    const sendMailPrompt = vi
      .spyOn(useMailAi.getState(), "sendMailPrompt")
      .mockResolvedValue(undefined);

    render(<SpaceLinkBar />);

    expect(screen.getByTestId("space-link-bar")).toBeTruthy();
    expect(screen.queryByText("gamma")).toBeNull();
    expect(useAppMode.getState().mailSidecarOpen).toBe(false);

    fireEvent.click(screen.getByRole("button", { name: /Check Spaces/i }));

    expect(useAppMode.getState().mailSidecarOpen).toBe(true);
    expect(sendMailPrompt).toHaveBeenCalledWith(
      expect.stringMatching(/list_spaces_context.*link_mail_to_space/s),
      { accountId: "acc_1", threadId: "t1" },
    );
  });

  it("renders suggested link with reason tooltip, Confirm/Dismiss actions, and Change Space dropdown", () => {
    useMail.setState({ activeThread: makeThreadDetail() });
    const setLinkState = vi
      .spyOn(useMailLinks.getState(), "setLinkState")
      .mockResolvedValue(null);

    render(<SpaceLinkBar />);

    const item = screen.getByTestId("space-link-item-lnk_1");
    const badge = within(item).getByTitle("Sender domain matches alpha.dev");
    expect(badge.textContent).toContain("alpha");
    expect(badge.textContent).toContain("Suggested");
    expect(screen.queryByText("gamma")).toBeNull();

    fireEvent.click(within(item).getByRole("button", { name: /^Confirm$/i }));
    expect(setLinkState).toHaveBeenCalledWith("acc_1", "t1", "lnk_1", "confirmed");

    fireEvent.click(within(item).getByRole("button", { name: /^Dismiss$/i }));
    expect(setLinkState).toHaveBeenCalledWith("acc_1", "t1", "lnk_1", "dismissed");

    const changeSelect = within(item).getByRole("combobox", {
      name: /Change Space/i,
    });
    fireEvent.click(changeSelect);
    fireEvent.click(screen.getByRole("option", { name: "beta" }));
    expect(setLinkState).toHaveBeenCalledWith(
      "acc_1",
      "t1",
      "lnk_1",
      "confirmed",
      "/spaces/beta",
    );
  });

  it("reads live updates from useMailLinks.linksByThread, shows Linked badge, and launches Open Session in <Space>", () => {
    useMail.setState({ activeThread: makeThreadDetail() });
    useMailLinks.setState({
      linksByThread: { t1: [CONFIRMED_LINK] },
    });
    const openSpaceSession = vi
      .spyOn(useMailLinks.getState(), "openSpaceSession")
      .mockResolvedValue(null);

    render(<SpaceLinkBar />);

    const item = screen.getByTestId("space-link-item-lnk_2");
    const badge = within(item).getByTitle("Confirmed by user");
    expect(badge.textContent).toContain("beta");
    expect(badge.textContent).toContain("Linked");
    expect(within(item).queryByRole("button", { name: /^Confirm$/i })).toBeNull();
    expect(within(item).queryByRole("button", { name: /^Dismiss$/i })).toBeNull();

    fireEvent.click(
      within(item).getByRole("button", { name: /Open Session in beta/i }),
    );
    expect(openSpaceSession).toHaveBeenCalledWith("acc_1", "t1", "/spaces/beta");
  });

  it("opens pre-filled inline Create Task form, calls createTaskInSpace, and shows #<number> confirmation badge", async () => {
    useMail.setState({ activeThread: makeThreadDetail() });
    const createTaskInSpace = vi
      .spyOn(useMailLinks.getState(), "createTaskInSpace")
      .mockResolvedValue(CREATED_TASK);

    render(<SpaceLinkBar />);

    const item = screen.getByTestId("space-link-item-lnk_1");
    fireEvent.click(
      within(item).getByRole("button", { name: /Create Task in alpha/i }),
    );

    const titleInput = screen.getByLabelText(/Task title/i) as HTMLInputElement;
    const bodyInput = screen.getByLabelText(/Task body/i) as HTMLTextAreaElement;
    expect(titleInput.value).toBe("Fix parser crash on empty input");
    expect(bodyInput.value).toBe("Stack trace points to lexer.rs line 42");

    fireEvent.change(titleInput, { target: { value: "Parser crash follow-up" } });
    fireEvent.click(screen.getByRole("button", { name: /^Create task$/i }));

    await waitFor(() => {
      expect(createTaskInSpace).toHaveBeenCalledWith(
        "acc_1",
        "t1",
        "/spaces/alpha",
        "Parser crash follow-up",
        "Stack trace points to lexer.rs line 42",
      );
    });

    await waitFor(() => {
      expect(screen.getByText(/#42/)).toBeTruthy();
    });
    expect(screen.queryByLabelText(/Task title/i)).toBeNull();
  });
});

describe("MailThreadList — Space Link pills", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders suggested and confirmed pills with distinct tokens and reflects useMailLinks updates", () => {
    useMail.setState({
      accounts: [
        {
          id: "acc_1",
          provider: "fastmailJmap",
          authKind: "oauth",
          email: "alice@fastmail.com",
          displayName: "Alice",
          jmapAccountId: "u1",
          status: "idle",
          lastError: null,
          lastSyncedAt: Date.now(),
          credentialBackend: "keyring",
        },
      ],
      threads: [
        makeSummary({ id: "t1", spaceLinks: [SUGGESTED_LINK, DISMISSED_LINK] }),
        makeSummary({ id: "t2", subject: "Beta release", spaceLinks: [CONFIRMED_LINK] }),
      ],
    });

    const { rerender } = render(<MailThreadList />);

    const slot1 = screen.getByTestId("thread-space-links-slot-t1");
    const suggestedPill = within(slot1).getByText("alpha");
    expect(suggestedPill.className).toContain("bg-surface");
    expect(suggestedPill.className).toContain("text-foreground-subtle");
    expect(within(slot1).queryByText("gamma")).toBeNull();

    const slot2 = screen.getByTestId("thread-space-links-slot-t2");
    const confirmedPill = within(slot2).getByText("beta");
    expect(confirmedPill.className).toContain("bg-selected");
    expect(confirmedPill.className).toContain("text-foreground");

    // Live update from useMailLinks.linksByThread supersedes thread.spaceLinks
    act(() => {
      useMailLinks.setState({
        linksByThread: {
          t1: [{ ...SUGGESTED_LINK, state: "confirmed" }],
        },
      });
    });
    rerender(<MailThreadList />);

    const updatedPill = within(
      screen.getByTestId("thread-space-links-slot-t1"),
    ).getByText("alpha");
    expect(updatedPill.className).toContain("bg-selected");
    expect(updatedPill.className).toContain("text-foreground");
  });

  it("lets the user manually Link Space, Always link sender, and Unlink a confirmed Space", () => {
    useSessions.setState({ spaces: SPACES });
    useMail.setState({
      activeThread: makeThreadDetail({ spaceLinks: [CONFIRMED_LINK] }),
    });
    const linkThreadToSpace = vi
      .spyOn(useMailLinks.getState(), "linkThreadToSpace")
      .mockResolvedValue(null);
    const saveRule = vi
      .spyOn(useMailLinks.getState(), "saveRule")
      .mockResolvedValue(null);
    const setLinkState = vi
      .spyOn(useMailLinks.getState(), "setLinkState")
      .mockResolvedValue(null);

    render(<SpaceLinkBar />);

    // Link Space dropdown offers unlinked spaces ("alpha")
    fireEvent.click(screen.getByRole("combobox", { name: "Link Space" }));
    fireEvent.click(screen.getByRole("option", { name: "alpha" }));
    expect(linkThreadToSpace).toHaveBeenCalledWith(
      "acc_1",
      "t1",
      "/spaces/alpha",
      false,
    );

    // Always link sender saves an explicit sender_email rule
    fireEvent.click(screen.getByRole("button", { name: /Always link sender/i }));
    expect(saveRule).toHaveBeenCalledWith(
      "/spaces/beta",
      "sender_email",
      "bob@alpha.dev",
    );

    // Unlink dismisses the confirmed link
    fireEvent.click(screen.getByRole("button", { name: /Unlink beta/i }));
    expect(setLinkState).toHaveBeenCalledWith(
      "acc_1",
      "t1",
      "lnk_2",
      "dismissed",
    );
  });
});
