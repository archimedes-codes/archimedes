import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { OutboxEntry } from "../../lib/tauri";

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
    mailQueueSend: vi.fn(),
    mailCancelSend: vi.fn(),
    mailGetDraft: vi.fn(),
    mailListOutbox: vi.fn(),
  };
});

import { mailCancelSend } from "../../lib/tauri";
import { useMail } from "../../store/mail";
import { resetStores } from "../../test/resetStores";
import UndoSendToast from "./UndoSendToast";

/**
 * REGRESSION: a failed send looked exactly like a successful one.
 *
 * The store KEEPS a failed row — `applyOutboxEvent` removes only sent/cancelled,
 * and `list_active_outbox` selects `status IN ('queued','sending','failed')` — but
 * this component was the only outbox consumer in the entire frontend and it
 * filtered to `status === "queued"`. So the row the backend had marked failed
 * arrived, matched nothing, and disappeared. The user saw the undo toast vanish —
 * the same visual as a delivered message — and `lastError`, which the backend
 * writes and the wire carries all the way into `OutboxEntry`, was rendered nowhere.
 * Crash recovery (`recover_stuck_sending_outbox`) lands in the same hole: after a
 * crash the message is silently not sent.
 *
 * `sending` was invisible too, for the same reason: it is not `queued`. A message
 * being submitted right now had no on-screen trace at all.
 */

function makeEntry(over: Partial<OutboxEntry> = {}): OutboxEntry {
  return {
    id: "outbox_1",
    accountId: "acc_1",
    draftEmailId: "draft_1",
    identityId: "id_1",
    subject: "Quarterly roadmap",
    toSummary: "carol@example.com",
    sendAtMs: Date.now() + 8_000,
    status: "queued",
    attempts: 0,
    lastError: null,
    createdAtMs: Date.now() - 2_000,
    ...over,
  };
}

describe("UndoSendToast surfaces every outbox state", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useMail.setState({ activeAccountId: "acc_1" });
  });

  afterEach(() => {
    cleanup();
  });

  it("renders a failed send with its error instead of dropping it", () => {
    useMail.setState({
      outbox: [
        makeEntry({
          status: "failed",
          attempts: 3,
          lastError: "provider rejected the submission: from address mismatch",
        }),
      ],
    });

    render(<UndoSendToast />);

    // Before the fix this rendered NOTHING: the toast was filtered to `queued` and
    // returned null, so a failure was indistinguishable from a success.
    expect(screen.getByTestId("undo-send-toast")).toBeTruthy();
    expect(screen.getByText("Quarterly roadmap")).toBeTruthy();
    expect(screen.getByText("carol@example.com")).toBeTruthy();
    expect(
      screen.getByText("provider rejected the submission: from address mismatch"),
    ).toBeTruthy();
  });

  it("falls back to a named error and a named subject when the row has neither", () => {
    useMail.setState({
      outbox: [makeEntry({ status: "failed", subject: "", lastError: null })],
    });

    render(<UndoSendToast />);

    expect(screen.getByText("(no subject)")).toBeTruthy();
    expect(screen.getByText("Send failed")).toBeTruthy();
  });

  it("Retry re-queues the entry's own draft, identity, subject and recipients", async () => {
    const queueSend = vi
      .fn()
      .mockResolvedValue(makeEntry({ status: "queued" }));
    useMail.setState({
      queueSend,
      outbox: [
        makeEntry({
          id: "outbox_failed",
          draftEmailId: "draft_77",
          identityId: "id_9",
          subject: "Quarterly roadmap",
          toSummary: "carol@example.com",
          status: "failed",
          lastError: "boom",
        }),
      ],
    });

    render(<UndoSendToast />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Retry/ }));
    });

    // The entry's OWN fields, not the composer's (which is closed by now) and not
    // the active account's. `draftEmailId` is what makes this a re-send of the same
    // message rather than a freshly composed one, and `keepComposerOpen` stops the
    // retry from discarding an unrelated draft the user has open.
    expect(queueSend).toHaveBeenCalledWith({
      accountId: "acc_1",
      draftEmailId: "draft_77",
      identityId: "id_9",
      subject: "Quarterly roadmap",
      toSummary: "carol@example.com",
      keepComposerOpen: true,
    });
  });

  it("Edit draft opens the failed message's own draft for repair", () => {
    const editDraft = vi.fn();
    useMail.setState({
      editDraft,
      outbox: [
        makeEntry({ draftEmailId: "draft_77", status: "failed", lastError: "boom" }),
      ],
    });

    render(<UndoSendToast />);
    fireEvent.click(screen.getByRole("button", { name: /Edit draft/ }));

    // The recovery path for a failure the user cannot fix by retrying (a wrong
    // recipient, a rejected from-address): the body is not lost, it is in the draft
    // the entry names, so the message is repairable rather than thrown away.
    expect(editDraft).toHaveBeenCalledTimes(1);
    expect(editDraft.mock.calls[0]![0]).toMatchObject({
      draftId: "draft_77",
      accountId: "acc_1",
      subject: "Quarterly roadmap",
    });
  });

  it("renders a sending entry WITHOUT an Undo affordance", () => {
    // Undo is a cancel, and `cancel_outbox` only fires `WHERE status = 'queued'`.
    // Offering it mid-submission would promise something the backend cannot do.
    const cancelSend = vi.fn();
    useMail.setState({
      cancelSend,
      outbox: [makeEntry({ status: "sending" })],
    });

    render(<UndoSendToast />);

    expect(screen.getByTestId("undo-send-toast")).toBeTruthy();
    expect(screen.getByText(/Sending/i)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Undo$/ })).toBeNull();
    expect(cancelSend).not.toHaveBeenCalled();
  });

  it("still offers Undo for a queued send (regression guard)", async () => {
    const cancelSend = vi.fn().mockResolvedValue(true);
    useMail.setState({ cancelSend, outbox: [makeEntry({ id: "outbox_q" })] });

    render(<UndoSendToast />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /^Undo$/ }));
    });

    expect(cancelSend).toHaveBeenCalledWith("outbox_q");
  });

  it("renders nothing when the outbox is empty", () => {
    useMail.setState({ outbox: [] });

    render(<UndoSendToast />);

    expect(screen.queryByTestId("undo-send-toast")).toBeNull();
  });

  it("shows a queued and a failed row at the same time", () => {
    // The restructure that makes failures visible must not cost the undo window its
    // own card: the old `queued.length === 0` early return is what swallowed them.
    useMail.setState({
      outbox: [
        makeEntry({ id: "outbox_q", status: "queued" }),
        makeEntry({ id: "outbox_f", status: "failed", lastError: "boom" }),
      ],
    });

    render(<UndoSendToast />);

    expect(screen.getByRole("button", { name: /^Undo$/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Retry/ })).toBeTruthy();
  });
});

/**
 * FIX-2 (round 2, P1 — Greptile labelled it P2). A `failed` row used to be an
 * UNDISMISSABLE duplicate-send button. `queue_send` minted a fresh UUID and nothing
 * retired the failed row, so every Retry added a live row pointing at the same
 * `draftEmailId` while `submit_draft` creates a new `EmailSubmission` per call — the
 * same message could be sent once per press — and `cancel_outbox` was
 * `WHERE status = 'queued'`, so a failed row had no cancel path at all and survived
 * every restart with its button on it.
 *
 * Backend half: a retry re-arms the failed row in place (one live row per draft,
 * structurally) and `cancel_outbox` also accepts `failed`. Frontend half, here: the
 * failure gets a Dismiss that calls it.
 */
describe("UndoSendToast failed row is retryable AND dismissible", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetStores();
    useMail.setState({ activeAccountId: "acc_1" });
  });

  afterEach(() => {
    cleanup();
  });

  it("offers a Dismiss that retires the failed row", async () => {
    vi.mocked(mailCancelSend).mockResolvedValue(true);
    useMail.setState({
      outbox: [makeEntry({ status: "failed", lastError: "boom" })],
    });
    render(<UndoSendToast />);

    const dismiss = screen.getByRole("button", { name: /dismiss/i });
    fireEvent.click(dismiss);
    await act(async () => {});

    expect(mailCancelSend).toHaveBeenCalledWith("outbox_1");
    expect(useMail.getState().outbox).toEqual([]);
  });

  it("renders Retry and Dismiss as distinct controls", () => {
    useMail.setState({
      outbox: [makeEntry({ status: "failed", lastError: "boom" })],
    });
    render(<UndoSendToast />);

    // One button re-sends, the other retires. Collapsing them into one, or wiring
    // Dismiss to the same call as Retry, is how a "dismiss" ends up sending.
    expect(screen.getAllByRole("button")).toHaveLength(3);
    expect(
      screen.getByRole("button", { name: /retry/i }),
    ).not.toBe(screen.getByRole("button", { name: /dismiss/i }));
  });
});
