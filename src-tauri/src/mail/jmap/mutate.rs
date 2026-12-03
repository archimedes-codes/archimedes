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

    /// Drafts are immutable bodies in JMAP, so an update creates the new draft
    /// first and only best-effort destroys the superseded draft after creation
    /// succeeds (preventing draft data loss if creation fails).
    pub async fn save_draft(&self, draft: &DraftInput) -> Result<SavedDraft, MailError> {
        let acc = self.account_id()?;
        let drafts = Self::role_id(&self.roles().await?, "drafts")?;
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
            let _ = self
                .mail_call(vec![method("Email/set", destroy_args, "c0")])
                .await;
        }
        Ok(saved)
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
}
