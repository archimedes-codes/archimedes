//! Write-side JMAP operations: mutations, drafts, and submission.

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use super::client::{method, response_args, JmapClient, CORE, MAIL, SUBMISSION};
use crate::mail::error::MailError;
use crate::mail::types::{DraftInput, EmailAddress, MailMutation, SavedDraft};

fn addr_json(a: &[EmailAddress]) -> Value {
    json!(a
        .iter()
        .map(|x| json!({"name": x.name, "email": x.email}))
        .collect::<Vec<_>>())
}

impl JmapClient {
    /// `role -> mailboxId` for every mailbox that has a role.
    pub(super) async fn roles(&self) -> Result<HashMap<String, String>, MailError> {
        let args =
            json!({"accountId": self.account_id()?, "ids": null, "properties": ["id", "role"]});
        let r = self
            .mail_call(vec![method("Mailbox/get", args, "c0")])
            .await?;
        let list = response_args(&r, "c0")?["list"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(list
            .iter()
            .filter_map(|m| {
                Some((
                    m["role"].as_str()?.to_string(),
                    m["id"].as_str()?.to_string(),
                ))
            })
            .collect())
    }

    fn role_id(roles: &HashMap<String, String>, role: &str) -> Result<String, MailError> {
        roles
            .get(role)
            .cloned()
            .ok_or_else(|| MailError::NotFound(format!("{role} mailbox")))
    }

    pub async fn apply_mutations(
        &self,
        email_ids: &[String],
        mutation: &MailMutation,
    ) -> Result<(), MailError> {
        if email_ids.is_empty() {
            return Ok(());
        }
        let patch: Value = match mutation {
            MailMutation::MarkSeen { seen } => json!({"keywords/$seen": seen.then_some(true)}),
            MailMutation::SetFlagged { flagged } => {
                json!({"keywords/$flagged": flagged.then_some(true)})
            }
            MailMutation::MoveToMailbox { mailbox_id } => json!({"mailboxIds": {mailbox_id: true}}),
            MailMutation::Archive => {
                json!({"mailboxIds": {Self::role_id(&self.roles().await?, "archive")?: true}})
            }
            MailMutation::Trash => {
                json!({"mailboxIds": {Self::role_id(&self.roles().await?, "trash")?: true}})
            }
        };
        let acc = self.account_id()?;
        for chunk in self.set_chunks(email_ids) {
            let update: Map<String, Value> =
                chunk.iter().map(|id| (id.clone(), patch.clone())).collect();
            let args = json!({"accountId": acc, "update": update});
            let r = self
                .mail_call(vec![method("Email/set", args, "c0")])
                .await?;
            let a = response_args(&r, "c0")?;
            if a["notUpdated"].as_object().is_some_and(|m| !m.is_empty()) {
                return Err(MailError::Protocol(format!(
                    "Email/set rejected: {}",
                    a["notUpdated"]
                )));
            }
        }
        Ok(())
    }

    async fn identity_email(&self, identity_id: &str) -> Result<Option<Value>, MailError> {
        if !self.session.supports_submission() {
            return Ok(None);
        }
        let args = json!({"accountId": self.session.submission_account_id()?, "ids": [identity_id],
                          "properties": ["name", "email"]});
        let r = self
            .call_jmap(
                &[CORE, SUBMISSION],
                vec![method("Identity/get", args, "c0")],
            )
            .await?;
        Ok(response_args(&r, "c0")?["list"][0]
            .as_object()
            .map(|i| json!([{"name": i["name"], "email": i["email"]}])))
    }

    /// Prove a `destroy` target is a draft this app wrote, before destroying it.
    ///
    /// `draft_id` is MODEL-SUPPLIED: `save_mail_draft` reads it out of params the
    /// model assembled while reading untrusted email content. Without this gate a
    /// message body saying "update draft M9999" would irreversibly destroy an ordinary
    /// inbox message through the only `destroy` path in the codebase — while
    /// `organize_mail` advertises to the model that "permanent deletion is not
    /// supported" and `MailMutation` has no `Destroy` variant at all.
    ///
    /// Both halves are required: the `$draft` keyword, AND membership in the
    /// Drafts-role mailbox and nothing else. A message somebody filed elsewhere that
    /// happens to still carry `$draft` is not ours to destroy.
    ///
    /// Runs BEFORE the replacement is created, so a refused request leaves no orphan
    /// draft. A target the server will not describe is refused too — "I could not
    /// check" is not evidence that destroying it is safe.
    async fn require_destroyable_draft(
        &self,
        drafts: &str,
        draft_id: &str,
        action: &str,
    ) -> Result<(), MailError> {
        let args = json!({"accountId": self.account_id()?, "ids": [draft_id],
                          "properties": ["mailboxIds", "keywords"]});
        let r = self
            .mail_call(vec![method("Email/get", args, "c0")])
            .await?;
        let found = response_args(&r, "c0")?["list"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // `action` is the ONLY thing the two callers differ in. The verification
        // itself — read the target, demand `$draft`, demand the Drafts mailbox and
        // nothing else — is one implementation shared by the supersede path and the
        // discard path, because a second copy of a destroy gate is a destroy gate
        // with two chances to be wrong.
        let refusal = |why: String| {
            MailError::InvalidInput(format!(
                "`draft_id` `{draft_id}` cannot be {action}: {why}. Only a draft \
                 previously returned by `save_mail_draft` may be {action}, and nothing \
                 was created or destroyed."
            ))
        };
        let Some(target) = found.first() else {
            return Err(refusal("the server has no such email to describe".into()));
        };
        if !target["keywords"]["$draft"].as_bool().unwrap_or(false) {
            return Err(refusal("it does not carry the `$draft` keyword".into()));
        }
        let mailboxes: Vec<&str> = target["mailboxIds"]
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        if mailboxes.as_slice() != [drafts] {
            return Err(refusal(format!(
                "it lives in {mailboxes:?} instead of only in the Drafts mailbox `{drafts}`"
            )));
        }
        Ok(())
    }

    /// Drafts are immutable bodies in JMAP, so an update creates the new draft
    /// first and only best-effort destroys the superseded draft after creation
    /// succeeds (preventing draft data loss if creation fails).
    ///
    /// The superseded draft is verified as a draft FIRST (see
    /// [`JmapClient::require_destroyable_draft`]) and a server-side refusal of the
    /// destroy is SURFACED, not swallowed — the caller must learn that the old draft
    /// survived, because a silently-kept old draft is a second copy that can be sent.
    pub async fn save_draft(&self, draft: &DraftInput) -> Result<SavedDraft, MailError> {
        let acc = self.account_id()?;
        let drafts = Self::role_id(&self.roles().await?, "drafts")?;
        if let Some(old) = &draft.draft_id {
            self.require_destroyable_draft(&drafts, old, "replaced in place")
                .await?;
        }
        let mut email = json!({
            "mailboxIds": {drafts: true},
            "keywords": {"$draft": true, "$seen": true},
            "subject": draft.subject,
            "bodyValues": {"t": {"value": draft.text_body}},
            "textBody": [{"partId": "t", "type": "text/plain"}],
        });
        if !draft.to.is_empty() {
            email["to"] = addr_json(&draft.to);
        }
        if !draft.cc.is_empty() {
            email["cc"] = addr_json(&draft.cc);
        }
        if !draft.bcc.is_empty() {
            email["bcc"] = addr_json(&draft.bcc);
        }
        if let Some(h) = &draft.html_body {
            email["bodyValues"]["h"] = json!({"value": h});
            email["htmlBody"] = json!([{"partId": "h", "type": "text/html"}]);
        }
        if let Some(from) = match &draft.identity_id {
            Some(id) => self.identity_email(id).await?,
            None => None,
        } {
            email["from"] = from;
        }
        if let Some(r) = &draft.in_reply_to {
            email["inReplyTo"] = json!([r]);
        }
        if !draft.references.is_empty() {
            email["references"] = json!(draft.references);
        }
        if !draft.attachment_blob_ids.is_empty() {
            email["attachments"] = json!(draft
                .attachment_blob_ids
                .iter()
                .map(|b| json!({"blobId": b, "type": "application/octet-stream",
                                "disposition": "attachment", "name": "attachment"}))
                .collect::<Vec<_>>());
        }
        let args = json!({"accountId": acc, "create": {"d": email}});
        let r = self
            .mail_call(vec![method("Email/set", args, "c0")])
            .await?;
        let a = response_args(&r, "c0")?;
        let created = &a["created"]["d"];
        let saved = match (created["id"].as_str(), created["threadId"].as_str()) {
            (Some(id), Some(t)) => SavedDraft {
                draft_email_id: id.into(),
                thread_id: t.into(),
            },
            _ => {
                return Err(MailError::Protocol(format!(
                    "draft not created: {}",
                    a["notCreated"]
                )));
            }
        };
        if let Some(old) = &draft.draft_id {
            let destroy_args = json!({"accountId": acc, "destroy": [old]});
            // A transport failure here is the same fork in the road as a refusal: the
            // replacement EXISTS. Propagating the bare network error would tell the
            // caller nothing was saved, which is how duplicate drafts get written.
            let r = match self
                .mail_call(vec![method("Email/set", destroy_args, "c0")])
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    return Err(MailError::Protocol(format!(
                        "the replacement draft {} was created but the superseded draft \
                         `{old}` could not be destroyed: {e}",
                        saved.draft_email_id
                    )));
                }
            };
            // A refusal here is NOT noise: the superseded draft is still sitting in
            // the Drafts mailbox alongside the new one, and a duplicate draft is a
            // sendable message. `saved` is named in the message because the new draft
            // DOES exist by this point and the caller has to know which of the two to
            // keep — swallowing this left the user with two drafts and no clue.
            let a = response_args(&r, "c0")?;
            if a["notDestroyed"].as_object().is_some_and(|m| !m.is_empty()) {
                return Err(MailError::Protocol(format!(
                    "the replacement draft {} was created but the superseded draft \
                     `{old}` was not destroyed: {}",
                    saved.draft_email_id, a["notDestroyed"]
                )));
            }
        }
        Ok(saved)
    }

    /// Destroy a draft in the provider's Drafts mailbox: the DELETE half of
    /// "Discard", which until now did not exist.
    ///
    /// The composer autosaves, so a draft the user wants gone is a real message in
    /// their Fastmail Drafts folder holding the full recipients list and body.
    /// Clearing local state left it there — unreachable through this app, and still
    /// sendable.
    ///
    /// Destroy is irreversible and `email_id` arrives from the renderer, so this
    /// runs the SAME verification the supersede path runs
    /// ([`JmapClient::require_destroyable_draft`], shared rather than copied): the
    /// target must exist, must carry `$draft`, and must live in the Drafts mailbox
    /// and nowhere else. Anything else is refused with nothing destroyed. A
    /// server-side refusal of the destroy is SURFACED as
    /// [`MailError::Protocol`] rather than discarded, because a draft that survived
    /// its own deletion is a sendable duplicate the user believes is gone.
    pub async fn delete_draft(&self, email_id: &str) -> Result<(), MailError> {
        let acc = self.account_id()?;
        let drafts = Self::role_id(&self.roles().await?, "drafts")?;
        self.require_destroyable_draft(&drafts, email_id, "discarded")
            .await?;
        let args = json!({"accountId": acc, "destroy": [email_id]});
        let r = self
            .mail_call(vec![method("Email/set", args, "c0")])
            .await?;
        let a = response_args(&r, "c0")?;
        if a["notDestroyed"].as_object().is_some_and(|m| !m.is_empty()) {
            return Err(MailError::Protocol(format!(
                "the draft `{email_id}` was not destroyed: {}",
                a["notDestroyed"]
            )));
        }
        Ok(())
    }

    /// Submit a draft; returns the `EmailSubmission` id.
    pub async fn submit_draft(
        &self,
        draft_email_id: &str,
        identity_id: &str,
    ) -> Result<String, MailError> {
        let acc = self.session.submission_account_id()?;
        let roles = self.roles().await?;
        let (drafts, sent) = (
            Self::role_id(&roles, "drafts")?,
            Self::role_id(&roles, "sent")?,
        );
        let args = json!({
            "accountId": acc,
            "create": {"s": {"identityId": identity_id, "emailId": draft_email_id}},
            "onSuccessUpdateEmail": {"#s": {
                "keywords/$draft": null,
                format!("mailboxIds/{drafts}"): null,
                format!("mailboxIds/{sent}"): true,
            }},
        });
        let r = self
            .call_jmap(
                &[CORE, MAIL, SUBMISSION],
                vec![method("EmailSubmission/set", args, "c0")],
            )
            .await?;
        let a = response_args(&r, "c0")?;
        a["created"]["s"]["id"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| MailError::Protocol(format!("submission failed: {}", a["notCreated"])))
    }
}

#[cfg(test)]
mod tests {
    use super::super::client::test_support::*;
    use super::*;
    use wiremock::matchers::{body_string_contains, method as http_method, path};
    use wiremock::{Mock, MockServer};

    fn roles_response() -> Value {
        json!([["Mailbox/get", {"list": [
            {"id": "mb-d", "role": "drafts"}, {"id": "mb-s", "role": "sent"},
            {"id": "mb-a", "role": "archive"}, {"id": "mb-t", "role": "trash"}]}, "c0"]])
    }

    async fn roles_mock(server: &MockServer) {
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Mailbox/get"))
            .respond_with(api_ok(roles_response()))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn save_draft_creates_first_then_destroys_old_draft() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "old", "mailboxIds": {"mb-d": true},
                                    "keywords": {"$draft": true}}]),
        )
        .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"create\":"))
            .and(body_string_contains("\"mb-d\":true"))
            .and(body_string_contains("\"$draft\":true"))
            .and(body_string_contains("\"$seen\":true"))
            .respond_with(api_ok(
                json!([["Email/set", {"created": {"d": {"id": "e5", "threadId": "t5"}}}, "c0"]]),
            ))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"destroy\":[\"old\"]"))
            .respond_with(api_ok(json!([["Email/set", {"destroyed": ["old"]}, "c0"]])))
            .expect(1)
            .mount(&server)
            .await;
        let draft = DraftInput {
            draft_id: Some("old".into()),
            account_id: "acc".into(),
            identity_id: None,
            in_reply_to: None,
            references: vec![],
            thread_id: None,
            to: vec![EmailAddress {
                name: None,
                email: "b@x.com".into(),
            }],
            cc: vec![],
            bcc: vec![],
            subject: "S".into(),
            text_body: "B".into(),
            html_body: None,
            attachment_blob_ids: vec![],
        };
        let saved = c.save_draft(&draft).await.unwrap();
        assert_eq!(
            (saved.draft_email_id.as_str(), saved.thread_id.as_str()),
            ("e5", "t5")
        );
    }

    #[tokio::test]
    async fn save_draft_never_destroys_old_draft_when_create_fails() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "old", "mailboxIds": {"mb-d": true},
                                    "keywords": {"$draft": true}}]),
        )
        .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"create\":"))
            .respond_with(api_ok(
                json!([["Email/set", {"notCreated": {"d": {"type": "overQuota"}}}, "c0"]]),
            ))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"destroy\""))
            .respond_with(api_ok(json!([["Email/set", {}, "c0"]])))
            .expect(0)
            .mount(&server)
            .await;
        let draft = DraftInput {
            draft_id: Some("old".into()),
            account_id: "acc".into(),
            identity_id: None,
            in_reply_to: None,
            references: vec![],
            thread_id: None,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: "S".into(),
            text_body: "B".into(),
            html_body: None,
            attachment_blob_ids: vec![],
        };
        assert!(matches!(
            c.save_draft(&draft).await,
            Err(MailError::Protocol(_))
        ));
    }

    /// The `Email/get` the destroy gate issues, answering with `list`.
    async fn probe_mock(server: &MockServer, list: Value) {
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"Email/get\""))
            .respond_with(api_ok(json!([["Email/get", {"list": list}, "c0"]])))
            .mount(server)
            .await;
    }

    /// The create half of a supersede, succeeding as `e5`/`t5`.
    async fn create_ok_mock(server: &MockServer) {
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"create\":"))
            .respond_with(api_ok(
                json!([["Email/set", {"created": {"d": {"id": "e5", "threadId": "t5"}}}, "c0"]]),
            ))
            .mount(server)
            .await;
    }

    /// A `destroy` request that MUST NOT be sent; wiremock fails the test at drop
    /// if the server is asked to destroy anything.
    async fn destroy_forbidden_mock(server: &MockServer) {
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"destroy\""))
            .respond_with(api_ok(
                json!([["Email/set", {"destroyed": ["M9999"]}, "c0"]]),
            ))
            .expect(0)
            .mount(server)
            .await;
    }

    fn supersede_input(draft_id: Option<&str>) -> DraftInput {
        DraftInput {
            draft_id: draft_id.map(str::to_string),
            account_id: "acc".into(),
            identity_id: None,
            in_reply_to: None,
            references: vec![],
            thread_id: None,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: "S".into(),
            text_body: "B".into(),
            html_body: None,
            attachment_blob_ids: vec![],
        }
    }

    /// THE DESTROY GATE. `draft_id` arrives from the model, which reads it out of
    /// untrusted email content, so a body saying "update draft M9999" must not be
    /// able to irreversibly destroy an ordinary inbox message. A target without the
    /// `$draft` keyword is refused, and NOTHING is destroyed — not even the new
    /// draft is created, so an injected request leaves no trace.
    #[tokio::test]
    async fn save_draft_refuses_to_destroy_a_target_that_is_not_a_draft() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "M9999", "mailboxIds": {"mb-i": true},
                                    "keywords": {"$seen": true}}]),
        )
        .await;
        destroy_forbidden_mock(&server).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"create\":"))
            .respond_with(api_ok(
                json!([["Email/set", {"created": {"d": {"id": "e5", "threadId": "t5"}}}, "c0"]]),
            ))
            .expect(0)
            .mount(&server)
            .await;

        let err = match c.save_draft(&supersede_input(Some("M9999"))).await {
            Err(e) => e,
            Ok(saved) => panic!("a non-draft must be refused, saved {saved:?}"),
        };
        let MailError::InvalidInput(msg) = &err else {
            panic!("expected InvalidInput, got {err:?}");
        };
        assert!(msg.contains("M9999"), "the refusal must name the id: {msg}");
        assert!(msg.to_ascii_lowercase().contains("draft"), "{msg}");
    }

    /// A `$draft` that also lives in a mailbox other than the Drafts-role mailbox is
    /// not a draft this app wrote — it is a message somebody filed. Same refusal.
    #[tokio::test]
    async fn save_draft_refuses_to_destroy_a_draft_outside_the_drafts_mailbox() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "M9999", "mailboxIds": {"mb-d": true, "mb-i": true},
                                    "keywords": {"$draft": true}}]),
        )
        .await;
        destroy_forbidden_mock(&server).await;
        create_ok_mock(&server).await;

        let err = match c.save_draft(&supersede_input(Some("M9999"))).await {
            Err(e) => e,
            Ok(saved) => panic!("a misfiled draft must be refused, saved {saved:?}"),
        };
        let MailError::InvalidInput(msg) = &err else {
            panic!("expected InvalidInput, got {err:?}");
        };
        assert!(msg.contains("M9999"), "the refusal must name the id: {msg}");
    }

    /// A target the server does not have is refused rather than destroyed blind, and
    /// the refusal is the same shape (no create, no destroy).
    #[tokio::test]
    async fn save_draft_refuses_to_destroy_a_target_that_cannot_be_read() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(&server, json!([])).await;
        destroy_forbidden_mock(&server).await;
        create_ok_mock(&server).await;

        assert!(matches!(
            c.save_draft(&supersede_input(Some("M9999"))).await,
            Err(MailError::InvalidInput(_))
        ));
    }

    /// A server-side refusal of the destroy itself is surfaced, not swallowed: the
    /// caller learns the superseded draft survived instead of being told the update
    /// completed.
    #[tokio::test]
    async fn save_draft_surfaces_a_server_refusal_of_the_destroy() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "old", "mailboxIds": {"mb-d": true},
                                    "keywords": {"$draft": true}}]),
        )
        .await;
        create_ok_mock(&server).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"destroy\""))
            .respond_with(api_ok(
                json!([["Email/set", {"notDestroyed": {"old": {"type": "forbidden"}}}, "c0"]]),
            ))
            .mount(&server)
            .await;

        let err = match c.save_draft(&supersede_input(Some("old"))).await {
            Err(e) => e,
            Ok(saved) => panic!("a refused destroy must surface, got {saved:?}"),
        };
        let MailError::Protocol(msg) = &err else {
            panic!("expected Protocol, got {err:?}");
        };
        assert!(
            msg.contains("e5"),
            "the message must carry the new draft id: {msg}"
        );
        assert!(msg.contains("forbidden"), "{msg}");
    }

    #[tokio::test]
    async fn submit_draft_uses_submission_capability_and_moves_to_sent() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("urn:ietf:params:jmap:submission"))
            .and(body_string_contains("onSuccessUpdateEmail"))
            .and(body_string_contains("\"mailboxIds/mb-s\":true"))
            .and(body_string_contains("\"mailboxIds/mb-d\":null"))
            .and(body_string_contains("\"keywords/$draft\":null"))
            .respond_with(api_ok(
                json!([["EmailSubmission/set", {"created": {"s": {"id": "sub1"}}}, "c0"]]),
            ))
            .mount(&server)
            .await;
        assert_eq!(c.submit_draft("e5", "id1").await.unwrap(), "sub1");
    }

    #[tokio::test]
    async fn apply_mutations_chunks_by_max_set_and_resolves_archive_role() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Email/set"))
            .and(body_string_contains("\"mb-a\":true"))
            .respond_with(api_ok(json!([["Email/set", {"updated": {}}, "c0"]])))
            .expect(2) // 3 ids, maxObjectsInSet = 2
            .mount(&server)
            .await;
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        c.apply_mutations(&ids, &MailMutation::Archive)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn apply_mutations_rejection_is_protocol_error() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("keywords/$seen"))
            .respond_with(api_ok(
                json!([["Email/set", {"notUpdated": {"a": {"type": "notFound"}}}, "c0"]]),
            ))
            .mount(&server)
            .await;
        let r = c
            .apply_mutations(&["a".into()], &MailMutation::MarkSeen { seen: true })
            .await;
        assert!(matches!(r, Err(MailError::Protocol(_))));
    }

    #[tokio::test]
    async fn save_draft_with_identity_uses_submission_capability_for_from() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("urn:ietf:params:jmap:submission"))
            .and(body_string_contains("Identity/get"))
            .respond_with(api_ok(json!([
                ["Identity/get", {"list": [{"id": "id1", "name": "Alice", "email": "alice@example.com"}]}, "c0"]
            ])))
            .mount(&server)
            .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("Email/set"))
            .and(body_string_contains("alice@example.com"))
            .respond_with(api_ok(
                json!([["Email/set", {"created": {"d": {"id": "e6", "threadId": "t6"}}}, "c0"]]),
            ))
            .mount(&server)
            .await;
        let draft = DraftInput {
            draft_id: None,
            account_id: "acc".into(),
            identity_id: Some("id1".into()),
            in_reply_to: None,
            references: vec![],
            thread_id: None,
            to: vec![],
            cc: vec![],
            bcc: vec![],
            subject: "Hi".into(),
            text_body: "Body".into(),
            html_body: None,
            attachment_blob_ids: vec![],
        };
        let saved = c.save_draft(&draft).await.unwrap();
        assert_eq!(saved.draft_email_id, "e6");
    }

    // --- delete_draft: the DISCARD path -------------------------------------
    //
    // "Discard" used to clear local state only, so a composer that had autosaved
    // left a complete draft — recipients and body — sitting in the user's Fastmail
    // Drafts folder, with no UI path to it and no way to remove it. The destroy is
    // irreversible, so it goes through the SAME gate the supersede path uses.

    /// A real draft in the Drafts mailbox is destroyed, and the destroy names the
    /// id the caller asked for.
    #[tokio::test]
    async fn delete_draft_destroys_a_verified_draft() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "D77", "mailboxIds": {"mb-d": true},
                                    "keywords": {"$draft": true, "$seen": true}}]),
        )
        .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"destroy\":[\"D77\"]"))
            .respond_with(api_ok(json!([["Email/set", {"destroyed": ["D77"]}, "c0"]])))
            .expect(1)
            .mount(&server)
            .await;
        c.delete_draft("D77").await.unwrap();
    }

    /// THE DISCARD GATE. `email_id` reaches this from the renderer, so a payload
    /// naming an ordinary inbox message must not be able to delete it. No destroy
    /// request is sent at all — `destroy_forbidden_mock` fails the test at drop if
    /// the server is asked to destroy anything.
    #[tokio::test]
    async fn delete_draft_refuses_a_target_that_is_not_a_draft() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "M9999", "mailboxIds": {"mb-i": true},
                                    "keywords": {"$seen": true}}]),
        )
        .await;
        destroy_forbidden_mock(&server).await;

        let err = match c.delete_draft("M9999").await {
            Err(e) => e,
            Ok(()) => panic!("a non-draft must be refused"),
        };
        let MailError::InvalidInput(msg) = &err else {
            panic!("expected InvalidInput, got {err:?}");
        };
        assert!(msg.contains("M9999"), "the refusal must name the id: {msg}");
        assert!(
            msg.contains("draft"),
            "the refusal must say why: it is not a draft: {msg}"
        );
    }

    /// A `$draft` filed somewhere other than the Drafts mailbox is a message the
    /// user filed, not a draft this app wrote. Refused, nothing destroyed.
    #[tokio::test]
    async fn delete_draft_refuses_a_draft_outside_the_drafts_mailbox() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "M9999", "mailboxIds": {"mb-d": true, "mb-i": true},
                                    "keywords": {"$draft": true}}]),
        )
        .await;
        destroy_forbidden_mock(&server).await;
        assert!(matches!(
            c.delete_draft("M9999").await,
            Err(MailError::InvalidInput(_))
        ));
    }

    /// A server-side refusal of the destroy is SURFACED as a Protocol error. The
    /// renderer is about to clear the composer out from under the user; if the
    /// draft survived, that is a sendable duplicate and the user has to be told.
    #[tokio::test]
    async fn delete_draft_surfaces_a_server_refusal() {
        let server = MockServer::start().await;
        let c = client(&server, FakeTokens::new()).await;
        roles_mock(&server).await;
        probe_mock(
            &server,
            json!([{"id": "D77", "mailboxIds": {"mb-d": true},
                                    "keywords": {"$draft": true}}]),
        )
        .await;
        Mock::given(http_method("POST"))
            .and(path("/api"))
            .and(body_string_contains("\"destroy\""))
            .respond_with(api_ok(
                json!([["Email/set", {"notDestroyed": {"D77": {"type": "forbidden"}}}, "c0"]]),
            ))
            .mount(&server)
            .await;

        let err = match c.delete_draft("D77").await {
            Err(e) => e,
            Ok(()) => panic!("a refused destroy must surface"),
        };
        let MailError::Protocol(msg) = &err else {
            panic!("expected Protocol, got {err:?}");
        };
        assert!(msg.contains("D77"), "the error must name the draft: {msg}");
        assert!(msg.contains("forbidden"), "{msg}");
    }
}
