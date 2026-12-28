use super::{
    AttentionError, ClipboardError, HistoryError, OpenError, SessionError, SettingsError,
    UpdateError,
};

/// One wire-contract case: the error, its expected `kind`, and the
/// expected extra field (key + value). A type alias because clippy's
/// `type_complexity` lint objects to the bare tuple type.
type Case = (
    SessionError,
    &'static str,
    Option<(&'static str, &'static str)>,
);

/// Every rejection a session command can send must arrive as an OBJECT
/// carrying `kind` + a non-empty `message` (+ the variant's own field),
/// because the frontend renders `message` and has nothing else to render.
///
/// The `Io` assertion is the bug this conversion exists for: as a derived
/// internally-tagged serde impl, `Io(String)` is a *newtype variant
/// containing a string*, which serde refuses to encode, so Tauri's blanket
/// `From` impl for serde-encodable errors
/// (`tauri-2.12.2/src/ipc/mod.rs:240-247`) fell back to
/// `Self::from_error` and the user was shown
/// `"cannot serialize tagged newtype variant SessionError::Io containing a
/// string"` instead of the real reason — for 13 call sites in
/// `agent/session/mod.rs`.
#[test]
fn every_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message() {
    let cases: &[Case] = &[
        (
            SessionError::Io("disk went away".into()),
            "io",
            // The newtype payload lives in `message`, so no extra key.
            None,
        ),
        (
            SessionError::Command {
                error: "boom".into(),
            },
            "command",
            Some(("error", "boom")),
        ),
        (
            SessionError::UnknownSession { id: "s-1".into() },
            "unknown_session",
            Some(("id", "s-1")),
        ),
        (
            SessionError::NotResumable { id: "s-2".into() },
            "not_resumable",
            Some(("id", "s-2")),
        ),
        (
            SessionError::FolderMissing {
                path: "C:\\work".into(),
            },
            "folder_missing",
            Some(("path", "C:\\work")),
        ),
        (
            SessionError::InvalidPrompt {
                reason: "bad mime".into(),
            },
            "invalid_prompt",
            Some(("reason", "bad mime")),
        ),
        (
            SessionError::SettleTimeout {
                detail: "no turn in 90s".into(),
            },
            "settle_timeout",
            Some(("detail", "no turn in 90s")),
        ),
        (
            SessionError::ApprovalRequired {
                reason: "execution directory is outside the session Space; approval is required"
                    .into(),
            },
            "approval_required",
            Some((
                "reason",
                "execution directory is outside the session Space; approval is required",
            )),
        ),
    ];

    for (err, expected_kind, extra) in cases {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;

        assert!(
            wire.is_object(),
            "{err:?} must reach the wire as an object, got {wire}"
        );
        assert_eq!(
            wire["kind"].as_str(),
            Some(*expected_kind),
            "kind for {err:?}"
        );

        let message = wire["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{} must carry a string `message`: {wire}", err));
        assert!(
            !message.is_empty(),
            "`message` must be non-empty for {err:?}: {wire}"
        );
        assert_eq!(
            message,
            err.to_string(),
            "message must be the Display string of {err:?}"
        );

        match extra {
            Some((key, value)) => assert_eq!(
                wire[*key].as_str(),
                Some(*value),
                "field `{key}` for {err:?}: {wire}"
            ),
            None => assert_eq!(
                wire.as_object().map(|m| m.len()),
                Some(2),
                "{err:?} contributes no field beyond kind + message: {wire}"
            ),
        }
    }
}

/// The exact `Io` sentence the plan's diagnosis recorded, end to end.
#[test]
fn io_reaches_the_wire_as_its_own_sentence_not_a_serde_complaint() {
    let err = SessionError::Io("the session's WorkerManager is not attached".into());
    let wire = tauri::ipc::InvokeError::from(err.clone()).0;
    let rendered = wire.to_string();

    assert_eq!(
        wire["message"].as_str(),
        Some("i/o error: the session's WorkerManager is not attached")
    );
    assert_eq!(wire["kind"].as_str(), Some("io"));
    assert_eq!(
        err.to_string().as_str(),
        "i/o error: the session's WorkerManager is not attached"
    );
    assert!(
        !rendered.contains("cannot serialize"),
        "the serde complaint leaked to the wire instead of the real reason: {rendered}"
    );
}

#[test]
fn files_error_serializes_to_adr_0063_envelope() {
    let err = super::FilesError::ImageTooLarge {
        size: 15_000_000,
        max: 10_485_760,
    };
    let wire = tauri::ipc::InvokeError::from(err).0;
    assert!(wire.is_object());
    assert_eq!(wire["kind"].as_str(), Some("image_too_large"));
    assert_eq!(
        wire["message"].as_str(),
        Some("the file is 15000000 bytes, which exceeds the 10 MiB limit")
    );
    assert_eq!(wire["size"].as_u64(), Some(15_000_000));
    assert_eq!(wire["max"].as_u64(), Some(10_485_760));

    let io_err = super::FilesError::Io("permission denied".into());
    let wire_io = tauri::ipc::InvokeError::from(io_err).0;
    assert!(wire_io.is_object());
    assert_eq!(wire_io["kind"].as_str(), Some("io"));
    assert_eq!(
        wire_io["message"].as_str(),
        Some("i/o error: permission denied")
    );
    assert_eq!(wire_io.as_object().map(|m| m.len()), Some(2));
}

#[test]
fn settings_error_serializes_to_adr_0063_envelope() {
    let err = SettingsError::SaveFailed("disk full".into());
    let wire = tauri::ipc::InvokeError::from(err.clone()).0;
    assert!(wire.is_object());
    assert_eq!(wire["kind"].as_str(), Some("save_failed"));
    assert_eq!(wire["message"].as_str(), Some(err.to_string().as_str()));
}

#[test]
fn mcp_needs_auth_and_sso_session_expired_serialize_with_structured_kinds() {
    let needs_auth = SettingsError::McpNeedsAuth("needs-auth".into());
    let wire = tauri::ipc::InvokeError::from(needs_auth.clone()).0;
    assert_eq!(wire["kind"].as_str(), Some("mcp_needs_auth"));
    assert_eq!(
        wire["message"].as_str(),
        Some("MCP server test failed: needs-auth")
    );
    assert_eq!(wire.as_object().map(|m| m.len()), Some(2));

    let expired = SettingsError::SsoSessionExpired(
        "the CLI SSO session has expired or does not exist (HTTP 400) — restart the login".into(),
    );
    let wire = tauri::ipc::InvokeError::from(expired.clone()).0;
    assert_eq!(wire["kind"].as_str(), Some("sso_session_expired"));
    assert_eq!(wire["message"].as_str(), Some(expired.to_string().as_str()));
    assert_eq!(wire.as_object().map(|m| m.len()), Some(2));
}

#[test]
fn the_three_oidc_settings_error_kinds_are_on_the_wire() {
    // (issue #127) The three ADDITIVE variants' discriminators are the contract
    // T8's `describeIpcError` switches on — pinned so a rename reddens here
    // rather than silently breaking the UI's error branch.
    for (err, kind) in [
        (
            SettingsError::InvalidOidcConfig("no issuer".into()),
            "invalid_oidc_config",
        ),
        (
            SettingsError::OidcAuthFailed("authorize manually at: https://x".into()),
            "oidc_auth_failed",
        ),
        (
            SettingsError::OidcStoreFailed("read-only disk".into()),
            "oidc_store_failed",
        ),
    ] {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;
        assert_eq!(wire["kind"].as_str(), Some(kind), "{err}");
        assert_eq!(wire["message"].as_str(), Some(err.to_string().as_str()));
        assert_eq!(wire.as_object().map(|m| m.len()), Some(2));
    }
}

#[test]
fn spaces_error_serializes_to_adr_0063_envelope() {
    let err = super::SpacesError::FolderNotFound("/missing".into());
    let wire = tauri::ipc::InvokeError::from(err.clone()).0;
    assert!(wire.is_object());
    assert_eq!(wire["kind"].as_str(), Some("folder_not_found"));
    assert_eq!(wire["message"].as_str(), Some(err.to_string().as_str()));
}

#[test]
fn mcp_error_serializes_to_adr_0063_envelope() {
    let err = super::McpError::LoadFailed("corrupt config".into());
    let wire = tauri::ipc::InvokeError::from(err.clone()).0;
    assert!(wire.is_object());
    assert_eq!(wire["kind"].as_str(), Some("load_failed"));
    assert_eq!(wire["message"].as_str(), Some(err.to_string().as_str()));
}

#[test]
fn agents_error_serializes_to_adr_0063_envelope() {
    let err = super::AgentsError::DiscoveryFailed("io error".into());
    let wire = tauri::ipc::InvokeError::from(err.clone()).0;
    assert!(wire.is_object());
    assert_eq!(wire["kind"].as_str(), Some("discovery_failed"));
    assert_eq!(wire["message"].as_str(), Some(err.to_string().as_str()));
}

// -------------------------------------------------------------------
// HistoryError (Finding 20): the five `DbError`-backed history commands.
// -------------------------------------------------------------------

/// `From<DbError>` maps EACH `DbError` variant to its OWN `HistoryError`
/// kind — Finding 20's lost discrimination ("history won't load" must say
/// whether SQLite, the disk or a JSON payload failed). The `message` half is
/// the inner error's `Display`, so the sentence the user reads stays
/// byte-identical to the `.map_err(|e| e.to_string())` the commands did
/// before this enum existed.
#[test]
fn history_error_from_db_error_maps_each_variant_to_its_kind() {
    use crate::storage::DbError;

    let cases: Vec<(DbError, &str, String)> = vec![
        (
            DbError::Sqlite(rusqlite::Error::QueryReturnedNoRows),
            "sqlite",
            "sqlite error: ".to_string(),
        ),
        (
            DbError::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "permission denied",
            )),
            "io",
            "io error: permission denied".to_string(),
        ),
        (
            DbError::Json(
                serde_json::from_str::<serde_json::Value>("{")
                    .expect_err("a lone brace is not JSON"),
            ),
            "json",
            "json error: ".to_string(),
        ),
    ];

    for (db_err, expected_kind, message_prefix) in cases {
        let display = db_err.to_string();
        let err = HistoryError::from(db_err);

        assert_eq!(err.kind(), expected_kind, "kind for {err:?}");
        assert!(
            !err.to_string().is_empty(),
            "`message` must be non-empty for {err:?}"
        );
        // The Display sentence is `DbError`'s own, character for character:
        // the variant prefix plus the inner error's Display, which is what
        // the commands flattened to a `String` before this enum existed.
        assert_eq!(
            err.to_string(),
            display,
            "the HistoryError sentence must be the DbError sentence verbatim"
        );
        assert!(
            err.to_string().starts_with(&message_prefix),
            "expected the sentence to start with {message_prefix:?}, got {:?}",
            err.to_string()
        );
    }
}

/// The DRIFT PIN for the history wire vocabulary. These three spellings are
/// the frozen list the frontend mirror lands as
/// `export type HistoryErrorKind = "sqlite" | "io" | "json";`
/// (`src/lib/tauri/types.ts`, task14b) — so a spelling drift, or a fourth
/// variant nobody told the frontend about, fails HERE before CI sees it.
/// The shape is `protocol.rs`'s `compaction_reason_serde_spellings_are_frozen`,
/// applied to the hand-built envelope (no serde is involved to drift).
#[test]
fn history_error_kind_spellings_are_frozen() {
    let frozen: &[(&str, HistoryError)] = &[
        ("sqlite", HistoryError::Sqlite("no such table".into())),
        ("io", HistoryError::Io("disk went away".into())),
        ("json", HistoryError::Json("bad payload".into())),
    ];

    let spelled: Vec<&'static str> = frozen.iter().map(|(_, e)| e.kind()).collect();
    assert_eq!(
        spelled,
        vec!["sqlite", "io", "json"],
        "the HistoryError `kind` vocabulary is frozen (see the TS union above)"
    );
    for (expected, err) in frozen {
        assert_eq!(&err.kind(), expected, "frozen spelling for {err:?}");
    }
}

/// The mirror of `every_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message`
/// for `HistoryError`: every variant reaches the wire as an OBJECT with a
/// `kind`, a non-empty `message` equal to `Display`, and NO field beyond
/// those two — the newtype payload already IS the whole `message`, exactly
/// the `SessionError::Io` precedent ADR 0063 records.
#[test]
fn every_history_error_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message() {
    let cases: &[(&str, HistoryError)] = &[
        ("sqlite", HistoryError::Sqlite("no such table".into())),
        ("io", HistoryError::Io("disk went away".into())),
        ("json", HistoryError::Json("bad payload".into())),
    ];

    for (expected_kind, err) in cases {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;
        assert!(
            wire.is_object(),
            "{err:?} must reach the wire as an object, got {wire}"
        );
        assert_eq!(
            wire["kind"].as_str(),
            Some(*expected_kind),
            "kind for {err:?}"
        );
        let message = wire["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{} must carry a string `message`: {wire}", err));
        assert!(
            !message.is_empty(),
            "`message` must be non-empty for {err:?}: {wire}"
        );
        assert_eq!(
            message,
            err.to_string(),
            "message must be the Display of {err:?}"
        );
        assert_eq!(
            wire.as_object().map(|m| m.len()),
            Some(2),
            "{err:?} contributes no field beyond kind + message: {wire}"
        );
    }
}

// -------------------------------------------------------------------
// AttentionError / ClipboardError (Finding 20): the small families whose
// enums land here so their command files (task14c's) have a wire error to
// return. The kind vocabularies below are FROZEN by these pins — the
// frontend mirrors copy these lists, never guess.
// -------------------------------------------------------------------

/// The mirror pin for `AttentionError`: object + `kind` + non-empty
/// `message` == `Display` + exactly 2 keys (both variants are field-less —
/// the `#[error(…)]` sentence IS the payload).
#[test]
fn every_attention_error_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message() {
    let cases: &[(&str, AttentionError)] = &[
        ("attention_empty_body", AttentionError::EmptyBody),
        ("attention_no_runtime", AttentionError::NoRuntime),
    ];

    for (expected_kind, err) in cases {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;
        assert!(
            wire.is_object(),
            "{err:?} must reach the wire as an object: {wire}"
        );
        assert_eq!(
            wire["kind"].as_str(),
            Some(*expected_kind),
            "kind for {err:?}"
        );
        let message = wire["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{} must carry a string `message`: {wire}", err));
        assert!(
            !message.is_empty(),
            "`message` must be non-empty for {err:?}"
        );
        assert_eq!(
            message,
            err.to_string(),
            "message must be the Display of {err:?}"
        );
        assert_eq!(
            wire.as_object().map(|m| m.len()),
            Some(2),
            "{err:?} contributes no field beyond kind + message: {wire}"
        );
    }
}

/// The DRIFT PIN for the attention wire vocabulary. Both sentences are
/// quoted because they are the byte-identity contract with the pre-migration
/// `Err(String)`s of `commands/attention.rs` — the wire `message` the
/// renderer's `logFailure` line carries must not change character.
/// The frontend mirror lands
/// `export type AttentionErrorKind = "attention_empty_body" | "attention_no_runtime";`
/// (`src/lib/tauri/types.ts`, task14b) by copying THIS list.
#[test]
fn attention_error_kind_spellings_are_frozen() {
    let frozen: &[(&str, AttentionError, &str)] = &[
        (
            "attention_empty_body",
            AttentionError::EmptyBody,
            "attention_arm: empty alert body (the renderer composed nothing)",
        ),
        (
            "attention_no_runtime",
            AttentionError::NoRuntime,
            "attention_arm: no tokio runtime to hold the countdown",
        ),
    ];

    let spelled: Vec<&'static str> = frozen.iter().map(|(_, e, _)| e.kind()).collect();
    assert_eq!(
        spelled,
        vec!["attention_empty_body", "attention_no_runtime"],
        "the AttentionError `kind` vocabulary is frozen (the family-prefixed \
         candidate pair, chosen once; see AttentionError::kind)"
    );
    for (expected_kind, err, expected_message) in frozen {
        assert_eq!(&err.kind(), expected_kind, "frozen spelling for {err:?}");
        assert_eq!(
            &err.to_string(),
            expected_message,
            "the sentence the pre-migration Err(String) carried is byte-identical on the wire"
        );
    }
}

/// The mirror pin for `ClipboardError` (the `SessionError::Io` shape: the
/// newtype payload lives inside `message`, so no extra key).
#[test]
fn every_clipboard_error_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message() {
    let cases: &[(&str, ClipboardError)] = &[
        (
            "clipboard",
            ClipboardError::Clipboard("clipboard init failed".into()),
        ),
        ("encode", ClipboardError::Encode("png encode failed".into())),
    ];

    for (expected_kind, err) in cases {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;
        assert!(
            wire.is_object(),
            "{err:?} must reach the wire as an object: {wire}"
        );
        assert_eq!(
            wire["kind"].as_str(),
            Some(*expected_kind),
            "kind for {err:?}"
        );
        let message = wire["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{} must carry a string `message`: {wire}", err));
        assert!(
            !message.is_empty(),
            "`message` must be non-empty for {err:?}"
        );
        assert_eq!(
            message,
            err.to_string(),
            "message must be the Display of {err:?}"
        );
        assert_eq!(
            wire.as_object().map(|m| m.len()),
            Some(2),
            "{err:?} contributes no field beyond kind + message: {wire}"
        );
    }
}

/// The DRIFT PIN for the clipboard wire vocabulary. The frontend mirror
/// lands `export type ClipboardErrorKind = "clipboard" | "encode";`
/// (`src/lib/tauri/types.ts`, task14b) by copying THIS list.
#[test]
fn clipboard_error_kind_spellings_are_frozen() {
    let frozen: &[(&str, ClipboardError)] = &[
        ("clipboard", ClipboardError::Clipboard("x".into())),
        ("encode", ClipboardError::Encode("x".into())),
    ];

    let spelled: Vec<&'static str> = frozen.iter().map(|(_, e)| e.kind()).collect();
    assert_eq!(
        spelled,
        vec!["clipboard", "encode"],
        "the ClipboardError `kind` vocabulary is frozen"
    );
    for (expected, err) in frozen {
        assert_eq!(&err.kind(), expected, "frozen spelling for {err:?}");
    }
}

/// The mirror pin for `OpenError`: object + `kind` + non-empty `message` ==
/// `Display`, and the `message` is the refusal code VERBATIM (the whole
/// point: the envelope adds `kind` without editing the code by a character).
#[test]
fn every_open_error_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message() {
    let cases: &[(&str, &str, OpenError)] = &[
        ("invalid_href", "empty", OpenError::Code("empty".into())),
        (
            "denied_scheme",
            "denied-scheme:javascript",
            OpenError::Code("denied-scheme:javascript".into()),
        ),
        (
            "relative_without_cwd",
            "relative-without-cwd",
            OpenError::Code("relative-without-cwd".into()),
        ),
        (
            "os_error",
            "os-error:xdg-open not found",
            OpenError::Code("os-error:xdg-open not found".into()),
        ),
        (
            "other",
            "some-future-code",
            OpenError::Code("some-future-code".into()),
        ),
    ];

    for (expected_kind, expected_message, err) in cases {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;
        assert!(
            wire.is_object(),
            "{err:?} must reach the wire as an object: {wire}"
        );
        assert_eq!(
            wire["kind"].as_str(),
            Some(*expected_kind),
            "kind for {err:?}"
        );
        let message = wire["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{} must carry a string `message`: {wire}", err));
        assert!(
            !message.is_empty(),
            "`message` must be non-empty for {err:?}"
        );
        assert_eq!(
            message,
            err.to_string(),
            "message must be the Display of {err:?}"
        );
        assert_eq!(
            message, *expected_message,
            "the refusal code reaches the wire verbatim for {err:?}"
        );
        assert_eq!(
            wire.as_object().map(|m| m.len()),
            Some(2),
            "{err:?} contributes no field beyond kind + message: {wire}"
        );
    }
}

/// `kind_of`'s ENTIRE code table, frozen — including the `other` fallback
/// that catches a code the policy has not grown yet (and `bad-file-url:…`,
/// `crate::open`'s fourth refusal, which no command-level test reaches).
/// A code that silently changed kind, or a code whose sentence a reword
/// would move between arms, fails HERE.
#[test]
fn open_error_kind_of_maps_the_refusal_codes() {
    let frozen: &[(&str, &str)] = &[
        ("empty", "invalid_href"),
        ("denied-scheme:javascript", "denied_scheme"),
        ("denied-scheme:data", "denied_scheme"),
        ("relative-without-cwd", "relative_without_cwd"),
        ("os-error:no such file or directory", "os_error"),
        // The documented fallback: an unknown code keeps its sentence and
        // answers `other`; `bad-file-url:{href}` is in this arm on purpose
        // (the frozen vocabulary is five values, not six).
        ("bad-file-url:file://otherhost/x", "other"),
        ("", "other"),
        ("anything-else", "other"),
    ];

    for (code, expected_kind) in frozen {
        assert_eq!(
            OpenError::kind_of(code),
            *expected_kind,
            "kind_of({code:?}) is frozen"
        );
        assert_eq!(
            OpenError::Code((*code).into()).kind(),
            *expected_kind,
            "OpenError::Code({code:?}).kind() agrees with kind_of"
        );
    }

    // The vocabulary itself, frozen for the frontend mirror.
    let spelled: Vec<&'static str> = frozen.iter().map(|(_, k)| *k).collect();
    let unique: std::collections::BTreeSet<&str> = spelled.iter().copied().collect();
    assert_eq!(
        unique.into_iter().collect::<Vec<_>>(),
        vec![
            "denied_scheme",
            "invalid_href",
            "os_error",
            "other",
            "relative_without_cwd"
        ],
        "the OpenError `kind` vocabulary is exactly these five spellings"
    );
}

/// `kind_of`'s ENTIRE frozen code table, every arm named — the codes
/// `map_check_error` (in `commands/update.rs`) and
/// `update_install::install_failure_code` can produce, plus the `other`
/// fallback. The KIND count is what the frontend mirrors, and the two new
/// `install-failed:{manager}:…` rows do NOT move it: they are the same
/// `install_failed` kind with a reason attached, which is the whole point of
/// giving the Linux package path its own code builder instead of a new kind. `release-not-found` is
/// the row `UpdateSection.test.tsx` and `AGENTS.md`'s release ceremony both
/// quote, so it is asserted twice: as a `kind`, and as a `message` that is
/// the code byte-identical.
#[test]
fn update_error_kind_of_maps_the_frozen_code_table() {
    let frozen: &[(&str, &str)] = &[
        ("release-not-found", "release_not_found"),
        ("endpoints-not-configured", "endpoints_not_configured"),
        ("network:404 Not Found", "network"),
        ("invalid-target:linux-x86_64", "invalid_target"),
        (
            "invalid-target:linux-x86_64,linux-aarch64",
            "invalid_target",
        ),
        ("signature-mismatch", "signature_mismatch"),
        ("install-failed", "install_failed"),
        // The Linux package path's detailed form (update_install.rs): the
        // kind must not move just because the message gained a reason.
        (
            "install-failed:rpm:package archimedes does not verify: no signature (exit 1)",
            "install_failed",
        ),
        (
            "install-failed:dpkg:dependency problems prevent configuration (exit 1)",
            "install_failed",
        ),
        (
            "install-timeout:rpm:no answer after 600s",
            "install_timeout",
        ),
        ("install-in-progress", "install_in_progress"),
        ("no-update-available", "no_update_available"),
        ("unsupported-platform", "unsupported_platform"),
        ("invalid-update-format", "invalid_update_format"),
        ("authentication-failed", "authentication_failed"),
        ("io:permission denied", "io"),
        // map_check_error's own catch-all, mirrored as `other` here.
        ("update-error:semver parse failed", "other"),
        ("", "other"),
        ("a-code-nobody-named-yet", "other"),
    ];

    for (code, expected_kind) in frozen {
        assert_eq!(
            UpdateError::kind_of(code),
            *expected_kind,
            "kind_of({code:?}) is frozen"
        );
        // The newtype agrees with the pure fn, and its Display is the code
        // VERBATIM — the byte-identity half of the wire contract.
        let err = UpdateError((*code).into());
        assert_eq!(err.kind(), *expected_kind, "UpdateError({code:?}).kind()");
        assert_eq!(
            err.to_string(),
            *code,
            "the updater code must reach the wire as the message, unchanged"
        );
    }

    // The vocabulary itself, frozen for the frontend mirror.
    let unique: std::collections::BTreeSet<&'static str> = frozen
        .iter()
        .map(|(_, kind)| *kind)
        .filter(|kind| *kind != "other")
        .collect();
    assert_eq!(
        unique.into_iter().collect::<Vec<_>>(),
        vec![
            "authentication_failed",
            "endpoints_not_configured",
            "install_failed",
            "install_in_progress",
            "install_timeout",
            "invalid_target",
            "invalid_update_format",
            "io",
            "network",
            "no_update_available",
            "release_not_found",
            "signature_mismatch",
            "unsupported_platform",
        ],
        "the UpdateError `kind` vocabulary (besides `other`) is exactly these \
         thirteen spellings — `other` is the fourteenth and final value"
    );
}

/// The mirror pin for `UpdateError`: object + `kind` + non-empty `message`
/// == `Display`, exactly 2 keys, and for the SECURITY-relevant
/// `signature-mismatch` and the ceremony-pinned `release-not-found` the
/// sentence is asserted as a literal so a reword cannot slip through.
#[test]
fn every_update_error_variant_reaches_the_wire_with_a_kind_and_a_nonempty_message() {
    let cases: &[(&str, &str, UpdateError)] = &[
        (
            "release_not_found",
            "release-not-found",
            UpdateError("release-not-found".into()),
        ),
        (
            "signature_mismatch",
            "signature-mismatch",
            UpdateError("signature-mismatch".into()),
        ),
        (
            "install_in_progress",
            "install-in-progress",
            UpdateError("install-in-progress".into()),
        ),
        (
            "no_update_available",
            "no-update-available",
            UpdateError("no-update-available".into()),
        ),
        (
            "network",
            "network:boom",
            UpdateError("network:boom".into()),
        ),
        (
            "other",
            "update-error:x",
            UpdateError("update-error:x".into()),
        ),
    ];

    for (expected_kind, expected_message, err) in cases {
        let wire = tauri::ipc::InvokeError::from(err.clone()).0;
        assert!(
            wire.is_object(),
            "{err:?} must reach the wire as an object: {wire}"
        );
        assert_eq!(
            wire["kind"].as_str(),
            Some(*expected_kind),
            "kind for {err:?}"
        );
        let message = wire["message"]
            .as_str()
            .unwrap_or_else(|| panic!("{} must carry a string `message`: {wire}", err));
        assert!(
            !message.is_empty(),
            "`message` must be non-empty for {err:?}"
        );
        assert_eq!(
            message,
            err.to_string(),
            "message must be the Display of {err:?}"
        );
        assert_eq!(
            message, *expected_message,
            "the updater code reaches the wire verbatim for {err:?} — the \
             frontend renders this string and UpdateSection.test.tsx pins it"
        );
        assert_eq!(
            wire.as_object().map(|m| m.len()),
            Some(2),
            "{err:?} contributes no field beyond kind + message: {wire}"
        );
    }
}
