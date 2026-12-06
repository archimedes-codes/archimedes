import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import {
  externalOpen,
  type MailMessage,
  type MailThreadDetail,
} from "../../lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual =
    await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    externalOpen: vi.fn().mockResolvedValue(undefined),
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

/**
 * REGRESSION: a saved draft could not be continued.
 *
 * `MailMessage.isDraft` existed on the wire and was referenced NOWHERE in `src/`,
 * so the Drafts mailbox rendered exactly like the Inbox and the reading pane had no
 * idea the message under the cursor was a draft the user had written. Pressing
 * Reply on it took the ordinary reply path: `inReplyTo: draft.id`, no `draftId`. The
 * composer then autosaved a BRAND-NEW draft — a second message in Drafts, with the
 * original still sitting there. Close the composer or restart the app and the draft
 * was unreachable: no surface in the app could open an existing draft.
 *
 * A draft row is now recognised, offered as "Edit draft", and Reply delegates to
 * `editDraft` so the existing draft is re-opened under its own id and the next save
 * supersedes it in place.
 */
describe("MailReadingPane drafts are editable", () => {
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
      identities: [
        {
          id: "id_1",
          accountId: "acc_1",
          name: "Alice",
          email: "alice@fastmail.com",
          replyTo: [],
          textSignature: "",
          htmlSignature: "",
          mayDelete: false,
        },
      ],
    });
  });

  afterEach(() => {
    cleanup();
  });

  /** A Drafts-mailbox row: the user's own unfinished message. */
  function makeDraft(over: Partial<MailMessage> = {}): MailMessage {
    return makeMessage({
      id: "M_DRAFT",
      isDraft: true,
      subject: "Quarterly roadmap (unfinished)",
      textBody: "still writing this",
      htmlBodySanitized: "<p>still writing this</p>",
      to: [{ name: "Carol", email: "carol@example.com" }],
      cc: [{ name: "Dan", email: "dan@example.com" }],
      bcc: [],
      references: [],
      inReplyTo: ["<root@example.com>"],
      attachments: [
        {
          blobId: "blob_1",
          partId: "a1",
          name: "roadmap.pdf",
          mimeType: "application/pdf",
          size: 1200,
          cid: null,
          isInline: false,
        },
      ],
      ...over,
    });
  }

  it("offers an Edit draft action for a draft", () => {
    useMail.setState({ activeThread: makeThread([makeDraft()]) });

    render(<MailReadingPane />);

    expect(screen.getByRole("button", { name: /Edit draft/ })).toBeTruthy();
  });

  it("does NOT offer Edit draft for an ordinary received message", () => {
    useMail.setState({ activeThread: makeThread([makeMessage()]) });

    render(<MailReadingPane />);

    expect(screen.queryByRole("button", { name: /Edit draft/ })).toBeNull();
  });

  it("clicking Edit draft re-opens the stored draft under its own id", () => {
    const editDraft = vi.fn();
    useMail.setState({ editDraft, activeThread: makeThread([makeDraft()]) });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /Edit draft/ }));

    expect(editDraft).toHaveBeenCalledTimes(1);
    expect(editDraft.mock.calls[0]![0]).toMatchObject({
      draftId: "M_DRAFT",
      accountId: "acc_1",
      threadId: "t_1",
      subject: "Quarterly roadmap (unfinished)",
      textBody: "still writing this",
      htmlBody: "<p>still writing this</p>",
      to: [{ name: "Carol", email: "carol@example.com" }],
      cc: [{ name: "Dan", email: "dan@example.com" }],
      attachmentBlobIds: ["blob_1"],
    });
  });

  it("Reply on a draft EDITS it instead of composing a duplicate", () => {
    // The heart of the finding. `openComposer` with no `draftId` is a NEW message:
    // autosave mints a second draft and the original is orphaned in Drafts.
    const openComposer = vi.fn();
    const editDraft = vi.fn();
    useMail.setState({
      openComposer,
      editDraft,
      activeThread: makeThread([makeDraft()]),
    });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /^Reply$/ }));

    expect(editDraft).toHaveBeenCalledTimes(1);
    expect(editDraft.mock.calls[0]![0]).toMatchObject({ draftId: "M_DRAFT" });
    expect(openComposer).not.toHaveBeenCalled();
  });

  it("Reply All on a draft edits it too", () => {
    const openComposer = vi.fn();
    const editDraft = vi.fn();
    useMail.setState({
      openComposer,
      editDraft,
      activeThread: makeThread([makeDraft()]),
    });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /Reply All/ }));

    expect(editDraft).toHaveBeenCalledTimes(1);
    expect(openComposer).not.toHaveBeenCalled();
  });

  it("Reply on a NON-draft still composes a fresh reply (regression guard)", () => {
    // The other half of the fix: `isDraft` must not become a blanket switch that
    // breaks replying to real incoming mail. A received message has no draft to
    // edit, and routing it through `editDraft` would need a `draftId` that does
    // not exist.
    const openComposer = vi.fn();
    const editDraft = vi.fn();
    useMail.setState({
      openComposer,
      editDraft,
      activeThread: makeThread([makeMessage({ isDraft: false })]),
    });

    render(<MailReadingPane />);
    fireEvent.click(screen.getByRole("button", { name: /^Reply$/ }));

    expect(openComposer).toHaveBeenCalledTimes(1);
    expect(editDraft).not.toHaveBeenCalled();
    expect(openComposer.mock.calls[0]![0]).not.toHaveProperty("draftId");
  });

  it("linkifies plain-text email URLs with hover safety preview and opens them via externalOpen", () => {
    vi.mocked(externalOpen).mockClear();
    useMail.setState({
      activeThread: makeThread([
        makeMessage({
          htmlBodySanitized: null,
          textBody: "Review https://github.com/org/repo/pull/99 before merging.",
          from: [{ name: "GitHub", email: "noreply@github.com" }],
        }),
      ]),
    });

    render(<MailReadingPane />);

    expect(screen.getByTestId("mail-plain-text-body").className).toContain(
      "bg-white",
    );

    const linkBtn = screen.getByRole("button", {
      name: "https://github.com/org/repo/pull/99",
    });
    fireEvent.mouseEnter(linkBtn);
    const preview = screen.getByTestId("email-link-hover-preview");
    expect(preview.textContent).toContain("github.com");
    expect(preview.textContent).toContain("Matches sender");

    fireEvent.click(linkBtn);
    expect(externalOpen).toHaveBeenCalledWith(
      "https://github.com/org/repo/pull/99",
    );
  });
});
