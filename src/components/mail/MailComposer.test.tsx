import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { MailAccount, MailIdentity, SavedDraft } from "../../lib/tauri";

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
    mailSaveDraft: vi.fn(),
    mailQueueSend: vi.fn(),
    mailCancelSend: vi.fn(),
    mailListOutbox: vi.fn(),
    mailDownloadAttachment: vi.fn(),
    mailSyncNow: vi.fn(),
  };
});

import { mailSaveDraft } from "@/lib/tauri";
import { useMail } from "../../store/mail";
import { resetStores } from "../../test/resetStores";
import MailComposer from "./MailComposer";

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

const IDENTITY_1: MailIdentity = {
  id: "id_1",
  accountId: "acc_1",
  name: "Alice",
  email: "alice@fastmail.com",
  replyTo: [],
  textSignature: "",
  htmlSignature: "",
  mayDelete: false,
};

function fieldValue(label: string): string {
  const el = screen.getByLabelText(label);
  expect(el).toBeInstanceOf(HTMLInputElement);
  return (el as HTMLInputElement).value;
}

function bodyValue(): string {
  const el = screen.getByLabelText("Message");
  expect(el).toBeInstanceOf(HTMLTextAreaElement);
  return (el as HTMLTextAreaElement).value;
}

/**
 * REGRESSION: composer autosave used to destroy what the user had just typed.
 *
 * `saveDraft` wrote only `{ draftId, threadId }` onto the store's
 * `composerDraft` copy, whose `to`/`subject`/`textBody` were still the pre-edit
 * values `openComposer` seeded. `draftKey` embedded that freshly minted
 * `draftId`, so the key flipped `new:` → `M_saved:`, the re-sync effect fired,
 * and it re-seeded To/Subject/body from the stale store copy and cleared
 * `dirtyRef`. Net effect: ~1.2s after the first keystroke in a NEW composer the
 * typed recipient, subject and body were replaced by empty strings.
 *
 * The two halves of the fix this pins:
 *  1. `saveDraft` writes the FULL draft argument back, so the store copy is
 *     never staler than what was just persisted;
 *  2. `draftKey` no longer depends on the volatile minted id, so an id mint can
 *     never re-seed the fields — while a genuine draft switch (an agent
 *     draft-ready, or wave 6's `editDraft`) still changes the key and re-seeds.
 */
describe("MailComposer autosave", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    vi.useFakeTimers();

    useMail.setState({
      accounts: [ACCOUNT_1],
      activeAccountId: "acc_1",
      identities: [IDENTITY_1],
    });
    vi.mocked(mailSaveDraft).mockResolvedValue({
      draftEmailId: "M_saved",
      threadId: "T_saved",
    } satisfies SavedDraft);
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  /** Fire the 1200 ms autosave timer and flush the promise chain it resolves. */
  async function flushAutosave() {
    await act(async () => {
      vi.advanceTimersByTime(1500);
    });
    for (let turn = 0; turn < 3; turn += 1) {
      await act(async () => {
        await Promise.resolve();
      });
    }
  }

  it("keeps typed recipients, subject and body after the autosave resolves and records the minted draft id", async () => {
    useMail.getState().openComposer();
    render(<MailComposer />);

    fireEvent.change(screen.getByLabelText("To"), {
      target: { value: "carol@example.com" },
    });
    fireEvent.change(screen.getByLabelText("Subject"), {
      target: { value: "Quarterly roadmap" },
    });
    fireEvent.change(screen.getByLabelText("Message"), {
      target: { value: "Let us review Q4." },
    });

    await flushAutosave();

    expect(mailSaveDraft).toHaveBeenCalledTimes(1);
    expect(fieldValue("To")).toBe("carol@example.com");
    expect(fieldValue("Subject")).toBe("Quarterly roadmap");
    expect(bodyValue()).toBe("Let us review Q4.");

    // The minted id still lands in the store, so Send reuses the saved draft.
    const stored = useMail.getState().composerDraft;
    expect(stored?.draftId).toBe("M_saved");
    expect(stored?.to).toEqual([{ name: null, email: "carol@example.com" }]);
    expect(stored?.subject).toBe("Quarterly roadmap");
    expect(stored?.textBody).toBe("Let us review Q4.");
  });

  /**
   * Wave 6's `editDraft` path opens a DIFFERENT draft in the same composer and
   * must re-seed. It does so through `openComposer`, which bumps `composerSeed`,
   * so this pins the property the key must keep: a real draft switch changes it.
   */
  it("re-seeds when openComposer installs a different draft (the editDraft path)", async () => {
    useMail.getState().openComposer();
    render(<MailComposer />);

    fireEvent.change(screen.getByLabelText("To"), {
      target: { value: "typist@example.com" },
    });
    await flushAutosave();
    expect(fieldValue("To")).toBe("typist@example.com");
    expect(useMail.getState().composerDraft?.draftId).toBe("M_saved");

    act(() => {
      useMail.getState().openComposer({
        draftId: "M_existing",
        threadId: "T_existing",
        to: [{ name: "Dan", email: "dan@example.com" }],
        subject: "Existing draft",
        textBody: "Saved earlier",
      });
    });

    expect(fieldValue("To")).toBe("Dan <dan@example.com>");
    expect(fieldValue("Subject")).toBe("Existing draft");
    expect(bodyValue()).toBe("Saved earlier");
  });

  it("re-seeds the fields when a genuinely different draft arrives from the agent", async () => {    useMail.getState().openComposer();
    render(<MailComposer />);

    fireEvent.change(screen.getByLabelText("To"), {
      target: { value: "typist@example.com" },
    });
    await flushAutosave();
    expect(fieldValue("To")).toBe("typist@example.com");

    act(() => {
      useMail.getState().applyDraftReadyEvent({
        accountId: "acc_1",
        draftEmailId: "M_agent",
        threadId: "T_agent",
        subject: "Re: Roadmap",
        to: [{ name: "Carol", email: "carol@example.com" }],
        cc: [],
        bcc: [],
        textBody: "Sounds good!",
        htmlBody: null,
        identityId: "id_1",
      });
    });

    expect(fieldValue("To")).toBe("Carol <carol@example.com>");
    expect(fieldValue("Subject")).toBe("Re: Roadmap");
    expect(bodyValue()).toBe("Sounds good!");
    expect(screen.getByTestId("mail-composer-agent-notice")).toBeTruthy();
  });
});
