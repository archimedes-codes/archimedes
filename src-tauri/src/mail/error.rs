//! Mail IPC error family (ADR 0063 `{ kind, message }` wire contract).
//!
//! Lives in `mail/error.rs` rather than `agent/errors.rs` (which is baselined at
//! 1086/1086 code lines under `scripts/file-size-baseline.txt`) while matching
//! ADR 0063's exact hand-written `From<MailError> for tauri::ipc::InvokeError`
//! contract: no `Serialize` derive, exhaustive `snake_case` `kind()` strings,
//! and a guaranteed non-empty Display `message`.

/// Errors surfaced by the mail subsystem and mail IPC commands.
///
/// Carries NO `Serialize` derive on purpose (ADR 0063): the only route to the
/// IPC wire is the hand-written `From<MailError> for tauri::ipc::InvokeError`
/// below.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MailError {
    /// Stored credentials are missing, expired, or permanently rejected.
    #[error("authentication required: {0}")]
    AuthRequired(String),

    /// Provider reported a temporary account/token lock (e.g. Fastmail
    /// `invalid_grant` with `"temporary": true`); keep tokens and retry later.
    #[error("account temporarily locked: {0}")]
    TemporaryAuthLocked(String),

    /// Transport or HTTP-layer failure talking to the mail provider.
    #[error("network error: {0}")]
    Network(String),

    /// Provider protocol error (malformed JMAP response, methodError, etc.).
    #[error("mail protocol error: {0}")]
    Protocol(String),

    /// Requested account, mailbox, thread, message, draft, or outbox item does
    /// not exist.
    #[error("not found: {0}")]
    NotFound(String),

    /// Caller supplied invalid input (malformed email address, empty recipients,
    /// unsupported mutation, etc.).
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Error reading or writing the dedicated `mail.db` SQLite store.
    #[error("mail database error: {0}")]
    Db(String),

    /// Credential store failure (OS keyring or `0600` file fallback).
    #[error("credential storage error: {0}")]
    Storage(String),

    /// The operation was cancelled (e.g. OAuth flow or background sync shutdown).
    #[error("operation cancelled")]
    Cancelled,

    /// Local filesystem I/O error (blob cache, temp files, etc.).
    #[error("i/o error: {0}")]
    Io(String),
}

impl MailError {
    /// Machine-readable `snake_case` discriminator (ADR 0063 wire contract).
    pub fn kind(&self) -> &'static str {
        match self {
            MailError::AuthRequired(_) => "auth_required",
            MailError::TemporaryAuthLocked(_) => "temporary_auth_locked",
            MailError::Network(_) => "network",
            MailError::Protocol(_) => "protocol",
            MailError::NotFound(_) => "not_found",
            MailError::InvalidInput(_) => "invalid_input",
            MailError::Db(_) => "db",
            MailError::Storage(_) => "storage",
            MailError::Cancelled => "cancelled",
            MailError::Io(_) => "io",
        }
    }
}

impl From<MailError> for tauri::ipc::InvokeError {
    fn from(err: MailError) -> Self {
        tauri::ipc::InvokeError(serde_json::json!({
            "kind": err.kind(),
            "message": err.to_string(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mail_error_variant_serializes_to_adr_0063_snake_case_envelope() {
        let cases: Vec<(MailError, &str)> = vec![
            (
                MailError::AuthRequired("token expired".into()),
                "auth_required",
            ),
            (
                MailError::TemporaryAuthLocked("fastmail temporary lock".into()),
                "temporary_auth_locked",
            ),
            (MailError::Network("dns failed".into()), "network"),
            (MailError::Protocol("bad jmap response".into()), "protocol"),
            (MailError::NotFound("thread missing".into()), "not_found"),
            (
                MailError::InvalidInput("empty recipient".into()),
                "invalid_input",
            ),
            (MailError::Db("sqlite busy".into()), "db"),
            (MailError::Storage("keyring unavailable".into()), "storage"),
            (MailError::Cancelled, "cancelled"),
            (MailError::Io("disk full".into()), "io"),
        ];

        assert_eq!(cases.len(), 10, "all 10 MailError variants covered");

        for (err, expected_kind) in cases {
            // Exhaustive match guarantees any newly added variant fails to
            // compile here until its wire spelling is pinned.
            let pinned_kind = match &err {
                MailError::AuthRequired(_) => "auth_required",
                MailError::TemporaryAuthLocked(_) => "temporary_auth_locked",
                MailError::Network(_) => "network",
                MailError::Protocol(_) => "protocol",
                MailError::NotFound(_) => "not_found",
                MailError::InvalidInput(_) => "invalid_input",
                MailError::Db(_) => "db",
                MailError::Storage(_) => "storage",
                MailError::Cancelled => "cancelled",
                MailError::Io(_) => "io",
            };
            assert_eq!(pinned_kind, expected_kind);
            assert_eq!(err.kind(), expected_kind, "kind() mismatch for {err:?}");

            let expected_msg = err.to_string();
            assert!(
                !expected_msg.is_empty(),
                "Display message must be non-empty for {err:?}"
            );

            let invoke_err = tauri::ipc::InvokeError::from(err);
            let wire = invoke_err.0;
            let obj = wire
                .as_object()
                .expect("InvokeError payload must be a JSON object");
            assert_eq!(obj.len(), 2, "envelope has exactly kind and message keys");
            assert_eq!(wire["kind"].as_str(), Some(expected_kind));
            assert_eq!(wire["message"].as_str(), Some(expected_msg.as_str()));
        }
    }
}
