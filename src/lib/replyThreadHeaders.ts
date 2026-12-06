import type { MailMessage } from "./tauri";

/**
 * The RFC 5322 / RFC 5256 threading headers for a reply to `message`.
 *
 * `In-Reply-To` names the Message-ID of the article being answered (RFC 5322
 * §3.6.4) and `References` is that article's chain with its own Message-ID
 * appended (RFC 5256 §3). Neither is the provider's handle for the record:
 * `MailMessage.id` is a JMAP `Email` id like `M1234`, and seeding a reply with
 * that produced a header no client could correlate, so every reply this app sent
 * appeared as a brand-new conversation in the recipient's mailbox.
 *
 * Three call sites need the identical pair — the reading pane's Reply/Reply All,
 * the thread list's `r` shortcut, and the agent's quick-draft — and they had
 * already drifted apart once while duplicating the neighbouring subject logic, so
 * the pair lives here once.
 *
 * The `?? message.id` fallback is deliberate, not a leftover: rows ingested
 * before `mail_messages.message_id` existed have `messageId: null`, and for those
 * the JMAP id is the only handle there is. Keeping it preserves the old
 * behaviour for that one row instead of dropping the header outright.
 */
export function replyThreadHeaders(message: MailMessage): {
  inReplyTo: string;
  references: string[];
} {
  return {
    inReplyTo: message.messageId ?? message.id,
    references: message.references.concat(
      message.messageId ? [message.messageId] : [],
    ),
  };
}
