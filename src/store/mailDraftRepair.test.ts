/**
 * Draft REPAIR — opening a stored draft without destroying it.
 *
 * A separate file from `mail.test.ts` because that one sits 56 code lines under the
 * 1,000-line test ratchet and this is its own subject: what has to happen BEFORE a
 * stored draft becomes editable.
 *
 * THE BUG (round 2, the highest-damage finding in the PR). The outbox's "Edit draft"
 * recovery seeded the composer from an `OutboxEntry` — a queue row with `subject`,
 * `toSummary`, `identityId` and `draftEmailId`, and NO body. Opening it was safe on
 * its own (autosave fires only once the user has typed), but ONE keystroke autosaved
 * an empty body against the real `draftId`, and the supersede path legitimately
 * destroys the draft it replaces. So the user's message was destroyed on the very
 * recovery path offered after a failed send.
 *
 * The rule these tests hold: the saved draft is loaded IN FULL before the composer
 * is editable, and a draft that cannot be loaded is never opened for editing.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DraftInput, SavedDraft } from "@/lib/tauri";

vi.mock("@/lib/tauri", async () => {
  const actual = await vi.importActual<typeof import("@/lib/tauri")>("@/lib/tauri");
  return {
    ...actual,
    mailGetDraft: vi.fn(),
    mailSaveDraft: vi.fn(),
    mailQueueSend: vi.fn(),
    mailListAccounts: vi.fn(),
    mailGetSettings: vi.fn(),
    mailListOutbox: vi.fn(),
  };
});

import { mailGetDraft, mailSaveDraft } from "@/lib/tauri";
import { resetStores } from "../test/resetStores";
import { draftSeedFromOutboxEntry, useMail } from "./mail";
import type { OutboxEntry } from "@/lib/tauri";

/** The failed send the user is recovering from: a queue row, no body. */
function makeFailedEntry(): OutboxEntry {
  return {
    id: "outbox_1",
    accountId: "acc_1",
    draftEmailId: "draft_77",
    identityId: "id_1",
    subject: "Quarterly roadmap (unfinished)",
    toSummary: "carol@example.com",
    sendAtMs: 2000,
    status: "failed",
    attempts: 1,
    lastError: "503 unavailable",
    createdAtMs: 1000,
  };
}

/** What the provider holds for that draft — everything the row does not carry. */
function makeServerDraft(overrides: Partial<DraftInput> = {}): DraftInput {
  return {
    draftId: "draft_77",
    accountId: "acc_1",
    identityId: "id_1",
    inReplyTo: "<root@example.com>",
    references: ["<root@example.com>"],
    threadId: "t1",
    to: [{ name: "Carol", email: "carol@example.com" }],
    cc: [{ name: "Dan", email: "dan@example.com" }],
    bcc: [{ name: "Eve", email: "eve@example.com" }],
    subject: "Quarterly roadmap (unfinished)",
    textBody: "the real body, with the numbers in it",
    htmlBody: "<p>the real body</p>",
    attachmentBlobIds: ["blob_roadmap_pdf"],
    ...overrides,
  };
}

const OK_SAVED: SavedDraft = {
  draftEmailId: "draft_77",
  threadId: "t1",
  cleanupWarning: null,
};

describe("useMail draft repair", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    vi.mocked(mailSaveDraft).mockResolvedValue(OK_SAVED);
  });

  it("loads the FULL saved draft before the composer is editable", async () => {
    useMail.setState({ activeAccountId: "acc_1" });
    vi.mocked(mailGetDraft).mockResolvedValue(makeServerDraft());

    await useMail
      .getState()
      .editDraft(draftSeedFromOutboxEntry(makeFailedEntry()));

    expect(mailGetDraft).toHaveBeenCalledWith("acc_1", "draft_77");
    const composer = useMail.getState().composerDraft;
    expect(composer).not.toBeNull();
    expect(composer?.textBody).toBe("the real body, with the numbers in it");
    expect(composer?.htmlBody).toBe("<p>the real body</p>");
    expect(composer?.cc).toEqual([{ name: "Dan", email: "dan@example.com" }]);
    expect(composer?.bcc).toEqual([{ name: "Eve", email: "eve@example.com" }]);
    expect(composer?.attachmentBlobIds).toEqual(["blob_roadmap_pdf"]);
    expect(composer?.inReplyTo).toBe("<root@example.com>");
    expect(composer?.references).toEqual(["<root@example.com>"]);
    expect(composer?.threadId).toBe("t1");
    expect(composer?.draftId).toBe("draft_77");
  });

  it("does NOT open an empty composer over a real draft when the load fails", async () => {
    // This is the destructive case. An empty composer carrying `draftId: draft_77`
    // autosaves an empty body on the first keystroke and the supersede destroys the
    // real message, so a failed read-back must leave the editor CLOSED.
    useMail.setState({ activeAccountId: "acc_1" });
    vi.mocked(mailGetDraft).mockRejectedValue(new Error("provider offline"));

    await useMail
      .getState()
      .editDraft(draftSeedFromOutboxEntry(makeFailedEntry()));

    expect(useMail.getState().composerDraft).toBeNull();
    expect(useMail.getState().error).toContain("provider offline");
    expect(mailSaveDraft).not.toHaveBeenCalled();
  });

  it("does not autosave the seed it was handed before the server copy arrives", async () => {
    // Guards the ordering the fix depends on: nothing is installed — and so nothing
    // can be saved — until the complete draft is in hand.
    useMail.setState({ activeAccountId: "acc_1" });
    let resolveLoad: (draft: DraftInput) => void = () => {};
    vi.mocked(mailGetDraft).mockReturnValue(
      new Promise<DraftInput>((resolve) => {
        resolveLoad = resolve;
      }),
    );

    const editing = useMail
      .getState()
      .editDraft(draftSeedFromOutboxEntry(makeFailedEntry()));

    expect(useMail.getState().composerDraft).toBeNull();
    resolveLoad(makeServerDraft());
    await editing;
    expect(useMail.getState().composerDraft?.textBody).toBe(
      "the real body, with the numbers in it",
    );
  });

  it("keeps the outbox seed's identity when the server draft names none", async () => {
    // `OutboxEntry` carries `identityId` and the JMAP draft may carry only a From
    // address; losing the identity would silently resend from the default address.
    useMail.setState({ activeAccountId: "acc_1" });
    vi.mocked(mailGetDraft).mockResolvedValue(
      makeServerDraft({ identityId: null }),
    );

    await useMail
      .getState()
      .editDraft(draftSeedFromOutboxEntry(makeFailedEntry()));

    expect(useMail.getState().composerDraft?.identityId).toBe("id_1");
  });

  it("surfaces a partial save as a warning without losing the new draft id", async () => {
    // FIX-5's frontend half: the replacement exists and must be adopted, while the
    // un-cleaned-up supersede is reported rather than swallowed.
    useMail.setState({ activeAccountId: "acc_1" });
    // `saveDraft` only rewrites an OPEN composer, so open the one being saved over.
    useMail.getState().openComposer(makeServerDraft());
    vi.mocked(mailSaveDraft).mockResolvedValueOnce({
      draftEmailId: "draft_new",
      threadId: "t1",
      cleanupWarning: "the superseded draft `draft_77` may still be in Drafts",
    });

    const saved = await useMail.getState().saveDraft(makeServerDraft());

    expect(saved?.draftEmailId).toBe("draft_new");
    expect(useMail.getState().composerDraft?.draftId).toBe("draft_new");
    expect(useMail.getState().error).toContain("draft_77");
  });
});
