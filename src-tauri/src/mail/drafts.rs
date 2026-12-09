//! Draft READ-BACK: resolving a stored draft's full contents by id.
//!
//! A separate subject module rather than more of `service.rs` for the reason the
//! repo applies everywhere: `service.rs` is within reach of the 700-line seed
//! threshold, and a draft read-back is its own subject — the composer's write path
//! lives in `jmap/mutate.rs`, the queue in `sync.rs`, and until now nothing at all
//! could read a draft back. `impl MailService` in a sibling module is the established
//! shape for this (`mail/sync.rs` and `mail/space_index/mod.rs` both do it).

use crate::mail::error::MailError;
use crate::mail::service::MailService;
use crate::mail::sync::ingest_raw_message;
use crate::mail::types::{DraftAttachment, DraftInput};

impl MailService {
    /// Load a stored draft's COMPLETE contents, as the payload the composer edits.
    ///
    /// THE BUG THIS CLOSES (round 2, the highest-damage finding). The outbox's
    /// "Edit draft" recovery seeded the composer from an `OutboxEntry`, which is a
    /// queue row: `subject`, `toSummary`, `identityId`, `draftEmailId`, and NO body.
    /// Opening was safe on its own — autosave fires only once the user has typed —
    /// but ONE keystroke autosaved an empty body against the real `draftId`, and the
    /// supersede path legitimately destroys the draft it replaces. The message body
    /// was destroyed on the very recovery path offered after a failed send.
    ///
    /// So the composer must not become editable until the saved draft has been read
    /// back in full. Returning [`DraftInput`] rather than a new shape is deliberate:
    /// it is the exact payload `save_draft` accepts, so "load it, edit it, write it
    /// back" is one type end to end and a field that exists on the server cannot be
    /// forgotten by the mapping — which is the class of bug that caused this.
    ///
    /// Refuses anything that is not a draft. `require_destroyable_draft` will refuse
    /// to SAVE over a non-draft anyway, and doing it here means the user finds out
    /// before typing rather than after.
    pub async fn get_draft(
        &self,
        account_id: &str,
        draft_email_id: &str,
    ) -> Result<DraftInput, MailError> {
        let provider = self.provider_for(account_id).await?;
        // `fetch_emails` is the by-id read the provider already exposes (the delta
        // sync path uses it for exactly this reason), and it requests `bcc`,
        // `inReplyTo`, `references` and `attachments` — the fields a repair must not
        // lose. There was no by-id path ABOVE the provider, which is the gap.
        let wanted = draft_email_id.to_string();
        let found = provider.fetch_emails(std::slice::from_ref(&wanted)).await?;
        let raw = found.into_iter().find(|m| m.id == wanted).ok_or_else(|| {
            MailError::NotFound(format!(
                "draft `{draft_email_id}` is not on the server for account `{account_id}`"
            ))
        })?;
        if !raw.is_draft {
            return Err(MailError::InvalidInput(format!(
                "`{draft_email_id}` is not a draft, so it cannot be edited"
            )));
        }
        // Reuse the ingest mapping rather than inventing a second one: it is what
        // runs the HTML sanitizer, and an editor that round-trips UNSANITIZED html
        // back into a draft would put stripped markup back on the server.
        let message = ingest_raw_message(account_id, raw);
        // The from-address is stored on the draft; the identity id is this app's
        // local key for it. Resolving it back keeps a repaired draft going out from
        // the address the user chose rather than their default identity.
        let identity_id = message.from.first().and_then(|from| {
            self.db()
                .list_identities(account_id)
                .ok()
                .into_iter()
                .flatten()
                .find(|identity| identity.email == from.email)
                .map(|identity| identity.id)
        });
        Ok(DraftInput {
            draft_id: Some(message.id),
            account_id: account_id.to_string(),
            identity_id,
            in_reply_to: message.in_reply_to.first().cloned(),
            references: message.references,
            thread_id: Some(message.thread_id),
            to: message.to,
            cc: message.cc,
            bcc: message.bcc,
            subject: message.subject,
            text_body: message.text_body.unwrap_or_default(),
            html_body: message.html_body_sanitized,
            attachment_blob_ids: message
                .attachments
                .iter()
                .map(|attachment| attachment.blob_id.clone())
                .collect(),
            attachments: message
                .attachments
                .iter()
                .map(|attachment| DraftAttachment {
                    blob_id: attachment.blob_id.clone(),
                    name: attachment
                        .name
                        .clone()
                        .unwrap_or_else(|| "attachment".to_string()),
                    mime_type: attachment.mime_type.clone(),
                    size: attachment.size,
                })
                .collect(),
        })
    }
}
