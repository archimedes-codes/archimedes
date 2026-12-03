import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { MailAccount, MailThreadSummary } from "../../lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailListThreads: vi.fn(),
    mailGetThread: vi.fn(),
    mailSearch: vi.fn(),
    mailMutateMessages: vi.fn(),
    mailListSpaceLinks: vi.fn(),
  };
});

import { mailListThreads } from "@/lib/tauri";
import { useMail } from "../../store/mail";
import { resetStores } from "../../test/resetStores";
import MailThreadList from "./MailThreadList";

const ACCOUNT_1: MailAccount = {
  id: "acc_1",
  provider: "fastmailJmap",
  authKind: "oauth",
  email: "alice@fastmail.com",
  displayName: "Alice",
  jmapAccountId: "u1",
  status: "idle",
  lastError: null,
  lastSyncedAt: 1_700_000_000_000,
  credentialBackend: "keyring",
};

function makeThread(id: string): MailThreadSummary {
  return {
    id,
    accountId: "acc_1",
    subject: `Thread ${id}`,
    snippet: `Snippet for ${id}`,
    participants: [{ name: "Carol", email: "carol@example.com" }],
    lastReceivedAt: 1_700_000_000_000,
    messageCount: 1,
    unreadCount: 0,
    isFlagged: false,
    hasAttachments: false,
    smartCategory: "people",
    mailboxIds: ["mb_inbox"],
    spaceLinks: [],
  };
}

/**
 * The paging affordance. `mailListThreads` returns one 50-thread page and the
 * list used to render that array with no way forward, so thread 51 of an
 * 800-thread mailbox was unreachable except by guessing search terms.
 */
describe("MailThreadList paging", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useMail.setState({
      accounts: [ACCOUNT_1],
      activeAccountId: "acc_1",
      activeMailboxId: "mb_inbox",
      threads: [makeThread("t1")],
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("shows Load more while more pages remain and nothing is loading", () => {
    useMail.setState({ threadsHasMore: true, loading: false });
    render(<MailThreadList />);

    fireEvent.click(screen.getByTestId("mail-load-more"));
    expect(mailListThreads).toHaveBeenCalledTimes(1);
  });

  it("hides Load more while a page is in flight", () => {
    useMail.setState({ threadsHasMore: true, loading: true });
    render(<MailThreadList />);
    expect(screen.queryByTestId("mail-load-more")).toBeNull();
  });

  it("hides Load more once the last page has arrived", () => {
    useMail.setState({ threadsHasMore: false, loading: false });
    render(<MailThreadList />);
    expect(screen.queryByTestId("mail-load-more")).toBeNull();
  });

  it("hides Load more in search mode, where the list is not a paged mailbox", () => {
    useMail.setState({
      threadsHasMore: true,
      loading: false,
      searchResults: [makeThread("t_search")],
    });
    render(<MailThreadList />);
    expect(screen.queryByTestId("mail-load-more")).toBeNull();
  });

  it("appends the fetched page to the rows already on screen", async () => {
    vi.mocked(mailListThreads).mockResolvedValue([
      makeThread("t51"),
      makeThread("t52"),
    ]);
    useMail.setState({
      threads: Array.from({ length: 50 }, (_, i) => makeThread(`t${i}`)),
      threadOffset: 50,
      threadsHasMore: true,
      loading: false,
    });
    render(<MailThreadList />);

    await act(async () => {
      fireEvent.click(screen.getByTestId("mail-load-more"));
    });

    expect(mailListThreads).toHaveBeenCalledWith({
      accountId: "acc_1",
      mailboxId: "mb_inbox",
      smartCategory: null,
      linkedOnly: false,
      limit: 50,
      offset: 50,
    });
    expect(screen.getByTestId("mail-thread-row-t51")).toBeTruthy();
    expect(useMail.getState().threads).toHaveLength(52);
  });
});
