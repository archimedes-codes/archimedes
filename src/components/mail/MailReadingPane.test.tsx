import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { MailMessage, MailThreadDetail } from "../../lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailListAccounts: vi.fn(),
    mailListIdentities: vi.fn(),
    mailGetSettings: vi.fn(),
    mailListMailboxes: vi.fn(),
    mailListThreads: vi.fn(),
    mailGetThread: vi.fn(),
    mailSearch: vi.fn(),
    mailMutateMessages: vi.fn(),
    mailListSpaceLinks: vi.fn(),
    mailDownloadAttachment: vi.fn(),
  };
});

import { useMail } from "../../store/mail";
import { resetStores } from "../../test/resetStores";
import MailReadingPane from "./MailReadingPane";

/**
 * REGRESSION: every reply this app sends mis-threads in the recipient's client.
 *
 * RFC 5322 §3.6.4 / RFC 5256 §3 say `In-Reply-To` names the Message-ID of the
 * article being answered — a `<...@host>` string from the headers — and not the
 * provider's local handle for the record. `handleReply` was seeding the composer
 * with `latest.id`, which is the JMAP `Email` id (`M1234`), so the recipient's
 * client had nothing to correlate and showed the reply as a brand-new
 * conversation.
 *
 * The composer seed now carries the real Message-ID, with ONE deliberate
 * fallback: rows ingested before the `mail_messages.message_id` column existed
 * have `messageId: null`, and for those the JMAP id is all there is. The fallback
 * keeps those rows replyable (the old behaviour) instead of dropping the header
 * altogether, which would be strictly worse than the status quo ante.
 */
function makeMessage(over: Partial<MailMessage> = {}): MailMessage {
  return {
    id: "M500",
    accountId: "acc_1",
    threadId: "t_1",
    mailboxIds: ["mb_inbox"],
    from: [{ name: "Carol", email: "carol@example.com" }],
    to: [{ name: "Alice", email: "alice@fastmail.com" }],
    cc: [],
    bcc: [],
    replyTo: [],
    subject: "Budget review",
    receivedAt: 1_700_000_000_000,
    sentAt: 1_700_000_000_000,
    preview: "preview",
    textBody: "the body",
    htmlBodySanitized: null,
    hasRemoteImages: false,
    isSeen: true,
    isFlagged: false,
    isDraft: false,
    smartCategory: "people",
    authResults: null,
    listUnsubscribe: null,
    attachments: [],
    messageId: "<c500@example.com>",
    inReplyTo: [],
    references: ["<root@example.com>"],
    ...over,
  };
}

function makeThread(messages: MailMessage[]): MailThreadDetail {
  return {
    summary: {
      id: "t_1",
      accountId: "acc_1",
      subject: "Budget review",
      snippet: "preview",
      participants: [{ name: "Carol", email: "carol@example.com" }],
      lastReceivedAt: 1_700_000_000_000,
      messageCount: messages.length,
      unreadCount: 0,
      isFlagged: false,
      hasAttachments: false,
      smartCategory: "people",
      mailboxIds: ["mb_inbox"],
      spaceLinks: [],
    },
    messages,
  };
}

describe("MailReadingPane reply threading", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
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
          lastSyncedAt: 1_700_000_000_000,
          credentialBackend: "keyring",
        },
      ],
      activeAccountId: "acc_1",
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("seeds In-Reply-To with the Message-ID, not the JMAP email id", () => {
    const openComposer = vi.fn();
    useMail.setState({ openComposer });
    useMail.setState({ activeThread: makeThread([makeMessage()]) });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /^Reply$/ }));

    expect(openComposer).toHaveBeenCalledTimes(1);
    const seed = openComposer.mock.calls[0]![0];
    expect(seed.inReplyTo).toBe("<c500@example.com>");
    expect(seed.inReplyTo).not.toBe("M500");
    expect(seed.references).toEqual(["<root@example.com>", "<c500@example.com>"]);
    expect(seed.threadId).toBe("t_1");
  });

  it("Reply All threads off the Message-ID too, and keeps the existing cc", () => {
    const openComposer = vi.fn();
    useMail.setState({ openComposer });
    useMail.setState({
      activeThread: makeThread([
        makeMessage({
          cc: [{ name: "Dan", email: "dan@example.com" }],
        }),
      ]),
    });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /Reply All/ }));

    const seed = openComposer.mock.calls[0]![0];
    expect(seed.inReplyTo).toBe("<c500@example.com>");
    expect(seed.references).toEqual(["<root@example.com>", "<c500@example.com>"]);
    // Reply All keeps everyone who is not the primary recipient: the original `to`
    // (Alice, who is not the sender) plus the original `cc` (Dan).
    expect(seed.cc).toEqual([
      { name: "Alice", email: "alice@fastmail.com" },
      { name: "Dan", email: "dan@example.com" },
    ]);
  });

  it("falls back to the JMAP id for a row ingested before message_id existed", () => {
    const openComposer = vi.fn();
    useMail.setState({ openComposer });
    useMail.setState({
      activeThread: makeThread([
        makeMessage({ messageId: null, references: [] }),
      ]),
    });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /^Reply$/ }));

    const seed = openComposer.mock.calls[0]![0];
    expect(seed.inReplyTo).toBe("M500");
    // No Message-ID means nothing to append: the chain is exactly what was stored.
    expect(seed.references).toEqual([]);
  });

  it("threads off the LATEST message, not the first one in the thread", () => {
    const openComposer = vi.fn();
    useMail.setState({ openComposer });
    useMail.setState({
      activeThread: makeThread([
        makeMessage({ id: "M1", messageId: "<first@example.com>" }),
        makeMessage({ id: "M2", messageId: "<last@example.com>" }),
      ]),
    });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /^Reply$/ }));

    const seed = openComposer.mock.calls[0]![0];
    expect(seed.inReplyTo).toBe("<last@example.com>");
    expect(seed.references).toEqual(["<root@example.com>", "<last@example.com>"]);
  });
});
