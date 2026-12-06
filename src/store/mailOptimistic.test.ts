import { describe, expect, it } from "vitest";
import type { MailThreadDetail, MailThreadSummary, Mailbox } from "../lib/tauri";
import {
  applyOptimisticMutation,
  normalizeDomain,
  senderDomainOf,
} from "./mailOptimistic";

const INBOX: Mailbox = {
  id: "mb_inbox",
  accountId: "acc_1",
  name: "Inbox",
  parentId: null,
  role: "inbox",
  sortOrder: 0,
  totalEmails: 2,
  unreadEmails: 1,
  totalThreads: 2,
  unreadThreads: 1,
};

const ARCHIVE: Mailbox = {
  id: "mb_archive",
  accountId: "acc_1",
  name: "Archive",
  parentId: null,
  role: "archive",
  sortOrder: 1,
  totalEmails: 0,
  unreadEmails: 0,
  totalThreads: 0,
  unreadThreads: 0,
};

function thread(
  id: string,
  overrides: Partial<MailThreadSummary> = {},
): MailThreadSummary {
  return {
    id,
    accountId: "acc_1",
    subject: `Subject ${id}`,
    snippet: "Snippet",
    participants: [{ name: "Alice", email: "alice@example.com" }],
    lastReceivedAt: 1_700_000_000_000,
    messageCount: 1,
    unreadCount: 1,
    isFlagged: false,
    hasAttachments: false,
    smartCategory: "people",
    mailboxIds: ["mb_inbox"],
    spaceLinks: [],
    ...overrides,
  };
}

describe("mailOptimistic", () => {
  it("extracts and normalizes sender domains", () => {
    expect(senderDomainOf("NoReply@GitHub.COM")).toBe("github.com");
    expect(senderDomainOf("invalid")).toBeNull();
    expect(normalizeDomain(" @Example.ORG ")).toBe("example.org");
  });

  it("removes archived thread immediately from Inbox, decrements unread count, and advances selection", () => {
    const t1 = thread("t1", { unreadCount: 1 });
    const t2 = thread("t2", { unreadCount: 0 });
    const detail1: MailThreadDetail = { summary: t1, messages: [] };

    const patch = applyOptimisticMutation(
      {
        threads: [t1, t2],
        searchResults: null,
        mailboxes: [INBOX, ARCHIVE],
        activeMailboxId: "mb_inbox",
        activeThreadId: "t1",
        activeThread: detail1,
      },
      "t1",
      { kind: "archive" },
    );

    expect(patch.threads.map((t) => t.id)).toEqual(["t2"]);
    expect(patch.activeThreadId).toBe("t2");
    expect(patch.activeThread).toBeNull();
    expect(patch.mailboxes[0]!.unreadThreads).toBe(0);
    expect(patch.noticeMessage).toBe("Archived conversation");
  });

  it("keeps archived thread visible when already viewing the Archive mailbox", () => {
    const t1 = thread("t1", { mailboxIds: ["mb_archive"], unreadCount: 0 });
    const patch = applyOptimisticMutation(
      {
        threads: [t1],
        searchResults: null,
        mailboxes: [INBOX, ARCHIVE],
        activeMailboxId: "mb_archive",
        activeThreadId: "t1",
        activeThread: { summary: t1, messages: [] },
      },
      "t1",
      { kind: "archive" },
    );

    expect(patch.threads.map((t) => t.id)).toEqual(["t1"]);
    expect(patch.activeThreadId).toBe("t1");
  });

  it("updates starred and read state optimistically in place", () => {
    const t1 = thread("t1", { unreadCount: 1, isFlagged: false });

    const starred = applyOptimisticMutation(
      {
        threads: [t1],
        searchResults: null,
        mailboxes: [INBOX],
        activeMailboxId: "mb_inbox",
        activeThreadId: "t1",
        activeThread: { summary: t1, messages: [] },
      },
      "t1",
      { kind: "setFlagged", flagged: true },
    );
    expect(starred.threads[0]!.isFlagged).toBe(true);
    expect(starred.noticeMessage).toBe("Starred");

    const read = applyOptimisticMutation(
      {
        threads: [t1],
        searchResults: null,
        mailboxes: [INBOX],
        activeMailboxId: "mb_inbox",
        activeThreadId: "t1",
        activeThread: { summary: t1, messages: [] },
      },
      "t1",
      { kind: "markSeen", seen: true },
    );
    expect(read.threads[0]!.unreadCount).toBe(0);
    expect(read.mailboxes[0]!.unreadThreads).toBe(0);
    expect(read.noticeMessage).toBe("Marked as read");
  });
});
