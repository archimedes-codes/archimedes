import type {
  DraftInput,
  MailDraftReadyPayload,
  MailMessage,
  OutboxEntry,
} from "./tauri";

/**
 * The composer seed for a stored draft — the `MailMessage` → `DraftInput` mapping.
 *
 * Lives beside the store rather than in a component because three surfaces need
 * it (the reading pane's Reply-on-a-draft, the thread list's `r` shortcut, and the
 * outbox's Edit-draft recovery) and the field mapping is the part that must not
 * drift: a wrong name here does not fail loudly, it silently seeds an empty
 * composer.
 *
 * Four mappings are worth reading twice, because `MailMessage` and `DraftInput`
 * are shaped differently on purpose (one is a fetched record, the other is a write
 * payload):
 *
 *  - `draftId` ← `id`. `MailMessage.id` IS the JMAP `Email` id of the draft, and
 *    it is the whole point of this function: passing it makes the next save
 *    supersede this draft instead of minting a second one.
 *  - `htmlBody` ← `htmlBodySanitized`. There is no raw HTML column — the sanitizer
 *    runs at ingest and only its output is stored — so an edited draft re-saves the
 *    sanitized body. That is the right direction for a round trip (it cannot
 *    re-introduce what was stripped), and it is why this is a mapping and not a
 *    copy. READ THAT AS WHAT IT IS SAFE TO SEND, NOT AS WHAT IS SAFE TO KEEP: the
 *    argument is about SANITIZATION, and it says nothing about STALENESS. A
 *    sanitized copy of the PRE-edit wording is still the pre-edit wording, and the
 *    composer edits plaintext only — so the part this line carries is dropped the
 *    moment the user changes the body (`MailComposer.buildDraftPayload`). This
 *    mapping hands it over intact because a draft nobody has touched yet has an HTML
 *    part that still matches; keeping it here is not a claim it survives an edit.
 *  - `inReplyTo` ← `inReplyTo[0]`. The record stores the header as a list (RFC 5322
 *    allows several); the write payload takes one, matching the JMAP
 *    `inReplyTo: [r]` the provider sends.
 *  - `textBody` ← `textBody ?? ""`. `DraftInput.textBody` is a plain `string` and
 *    the provider writes it straight into `bodyValues.t`, so a message with no text
 *    part has to arrive as the empty string.
 */
export function draftSeedFromMessage(
  message: MailMessage,
): Partial<DraftInput> & { draftId: string } {
  return {
    draftId: message.id,
    accountId: message.accountId,
    threadId: message.threadId,
    inReplyTo: message.inReplyTo[0] ?? null,
    references: [...message.references],
    to: [...message.to],
    cc: [...message.cc],
    bcc: [...message.bcc],
    subject: message.subject,
    textBody: message.textBody ?? "",
    htmlBody: message.htmlBodySanitized,
    attachmentBlobIds: message.attachments.map((att) => att.blobId),
  };
}

/**
 * The composer seed for the draft behind an OUTBOX row — the recovery path for a
 * send that failed.
 *
 * An `OutboxEntry` is a queue row, not a message: it carries `subject`,
 * `toSummary`, `identityId` and `draftEmailId` and no body at all. That is enough
 * to recover the message, because the body was never lost — it is sitting in the
 * draft the entry names. `draftEmailId` is the id `save_draft` returned before the
 * send was queued, so `editDraft` re-opens exactly that draft and the user edits
 * and re-sends the real message.
 *
 * `toSummary` is the one lossy field. It is a display string (`MailComposer` builds
 * it by joining the addresses' emails with ", ", or writes the literal "recipients"
 * when there were none), so the split recovers the addresses but not the display
 * names. The "recipients" placeholder is filtered out rather than split: it is not
 * an address, and seeding the To field with it would hand the user an undeliverable
 * recipient on the retry they were just offered.
 */
export function draftSeedFromOutboxEntry(
  entry: OutboxEntry,
): Partial<DraftInput> & { draftId: string } {
  const to = entry.toSummary
    .split(",")
    .map((raw) => raw.trim())
    .filter((raw) => raw.length > 0 && raw !== "recipients")
    .map((email) => ({ name: null, email }));
  return {
    draftId: entry.draftEmailId,
    accountId: entry.accountId,
    identityId: entry.identityId,
    subject: entry.subject,
    to,
  };
}

/**
 * The composer draft for a draft the AGENT prepared — the `MailDraftReadyEvent` →
 * `DraftInput` mapping.
 *
 * Lives with the other two mappers because it is the third and last producer of a
 * composer draft, and for the same reason: the field mapping is the part that fails
 * silently. It came out of `applyDraftReadyEvent` when `store/mail.ts` reached the
 * 700-line seed threshold, and it stays a pure mapper — the event handler owns the
 * `draftAgentNotice` flag and the `composerSeed` bump, because those are store
 * transitions and this module owns no state.
 *
 * `inReplyTo`/`references` are empty and `attachmentBlobIds` is empty on purpose:
 * the event is emitted by `save_draft` with `emit_ready` after the draft is already
 * on the server, and its payload is whatever the agent's own `DraftInput` held —
 * threading and attachments live on the stored draft, not in this event. An agent
 * draft that needs them is re-read through `editDraft`, which does fetch them.
 *
 * `htmlBody` is carried straight through, and unlike the two SEED mappers above it
 * is not a staleness risk: this is not an edited copy, it is the exact body the
 * agent just wrote, arriving with the plaintext it accompanies. The staleness rule
 * (see `MailComposer.buildDraftPayload`) is that an HTML part may not survive a
 * change to the text it describes; here the two agree by construction.
 */
export function draftFromDraftReadyEvent(
  payload: MailDraftReadyPayload,
): DraftInput {
  return {
    draftId: payload.draftEmailId,
    accountId: payload.accountId,
    identityId: payload.identityId,
    inReplyTo: null,
    references: [],
    threadId: payload.threadId,
    to: payload.to,
    cc: payload.cc,
    bcc: payload.bcc,
    subject: payload.subject,
    textBody: payload.textBody,
    htmlBody: payload.htmlBody,
    attachmentBlobIds: [],
  };
}

