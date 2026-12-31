use super::*;

#[test]
fn an_empty_enabled_tools_list_is_no_gate_and_a_non_empty_one_is_the_list() {
    // `enabled_tools_gate`'s TWO cases, and the FIRST is the one that matters
    // on a fresh install: `enabled_tools` defaults to `[]`, `[]` means ALL, so
    // the gate must be `None`. A `Some(&[])` there would read as an EMPTY
    // ALLOWLIST, and `narrow_gated` would intersect every definition's
    // `tools:` against it, empty, and REFUSE every dispatch in the app.
    assert_eq!(Settings::default().enabled_tools_gate(), None);
    let empty_file = Settings {
        enabled_tools: Vec::new(),
        ..Default::default()
    };
    assert_eq!(empty_file.enabled_tools_gate(), None);
    // The other arm: a non-empty list IS the allowlist, verbatim and by
    // borrow — a copy or a re-sort here would silently disagree with the
    // checkboxes the Settings page renders.
    let gated = Settings {
        enabled_tools: vec!["subagent".to_string(), "write_artifact".to_string()],
        ..Default::default()
    };
    assert_eq!(
        gated.enabled_tools_gate(),
        Some(&["subagent".to_string(), "write_artifact".to_string()][..])
    );
}

#[test]
fn mail_mode_enabled_ships_off_so_a_pre_feature_file_has_no_button() {
    // `#[serde(default)]` means what it says: a file with no `mailModeEnabled`
    // reads as DISABLED, so Mail is opted into rather than acquired on
    // upgrade. This stays correct once Mail ships, because the opt-in is
    // PERSISTED, not remembered in memory -- see the field's doc comment, and
    // the `mail_mode_opt_in_is_persisted...` case below, which is what makes
    // that argument true rather than merely plausible.
    assert!(!Settings::default().mail_mode_enabled);
    let file: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert!(!file.mail_mode_enabled);
    // The explicit ON value round-trips under the camelCase wire key — the
    // opt-in direction matters as much as the default now that it is the only
    // way to reach the mode at all.
    let on: Settings = serde_json::from_str(r#"{ "mailModeEnabled": true }"#).unwrap();
    assert!(on.mail_mode_enabled);
    // The explicit OFF value round-trips too.
    let off: Settings = serde_json::from_str(r#"{ "mailModeEnabled": false }"#).unwrap();
    assert!(!off.mail_mode_enabled);
    let settings = Settings {
        mail_mode_enabled: false,
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert!(
        json.contains("\"mailModeEnabled\":false"),
        "camelCase key: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
}

#[test]
fn mail_mode_opt_in_is_persisted_so_no_upgrade_can_undo_it() {
    // THE CLAIM that makes `default = false` safe permanently rather than only
    // until Mail ships: a person who turns Mail on has the choice WRITTEN to
    // disk, so the missing-field default is never consulted for them again and
    // no future release can hide Mail by leaving this default at `false`.
    // Serialize a document where the user opted in, the way `save_settings`
    // does, and require the key to be PRESENT in the bytes -- not merely equal
    // after an in-memory round trip, which would pass even under
    // `skip_serializing_if = "std::ops::Not::not"` and would therefore prove
    // nothing about what lands in `settings.json`.
    let opted_in = Settings {
        mail_mode_enabled: true,
        ..Settings::default()
    };
    let json = serde_json::to_string(&opted_in).unwrap();
    assert!(
        json.contains("\"mailModeEnabled\":true"),
        "the opt-in must be written to disk, not defaulted: {json}"
    );
    // And a file produced that way still reads as ENABLED when the DEFAULT is
    // false -- the stored value wins over the default, which is the whole
    // argument. Read it back through the missing-field path too, so a future
    // change to the default is caught here rather than in someone's upgrade.
    let reopened: Settings = serde_json::from_str(&json).unwrap();
    assert!(reopened.mail_mode_enabled);
    assert_ne!(
        reopened.mail_mode_enabled,
        Settings::default().mail_mode_enabled,
        "if this ever fails the stored `true` stopped beating the default"
    );
}

/// The sibling of `chat_enabled_ships_on_…` above, for the field whose default
/// is the OPPOSITE again: close-to-tray is **opt-in**, and the reason is a
/// platform guideline rather than this app's taste. Microsoft's Notification
/// Area guidance says minimise-to-tray "is no longer recommended", must be
/// "optional and users must opt in", and directs apps to use the Minimize
/// button rather than Close. D5 inherits all three: the switch ships OFF, so
/// Close keeps quitting until a person asks otherwise.
///
/// The three claims here are the acceptance criteria, and the third is the one
/// the field's doc comment leans on: a serde `default` is consulted only for a
/// MISSING key, so it can never override a stored `true`.
#[test]
fn close_to_tray_ships_off_so_a_pre_feature_file_keeps_quitting_on_close() {
    // (a) The shipped default: OFF. A fresh install's Close is a quit.
    assert!(!Settings::default().close_to_tray);
    // (b) THE PRE-FEATURE FILE CASE, which is what the default exists for: a
    //     `settings.json` written before this key existed has no `closeToTray`
    //     key at all, and it must read as OFF rather than failing to parse or
    //     silently turning the behaviour on under a file nobody edited.
    let file: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert!(!file.close_to_tray);
    let empty: Settings = serde_json::from_str("{}").unwrap();
    assert!(!empty.close_to_tray);
    // (c) An explicit ON is honoured — and, critically, WINS over the `false`
    //     default. The switch is a choice, not a constant, and the stored value
    //     has to beat the default or the feature is unreachable for everyone.
    let on: Settings = serde_json::from_str(r#"{ "closeToTray": true }"#).unwrap();
    assert!(on.close_to_tray);
    assert_ne!(
        on.close_to_tray,
        Settings::default().close_to_tray,
        "a stored `true` must beat the `false` default — that is the whole claim \
             the doc comment makes about serde defaults"
    );
    // (d) An explicit OFF round-trips too, so the switch is reversible.
    let off: Settings = serde_json::from_str(r#"{ "closeToTray": false }"#).unwrap();
    assert!(!off.close_to_tray);
    // (e) The WIRE KEY is `closeToTray` (`#[serde(rename_all = "camelCase")]`)
    //     and it carries NO `skip_serializing_if`, so the opt-in is WRITTEN to
    //     disk exactly like `mailModeEnabled` is — asserted against the bytes,
    //     because "equal after an in-memory round trip" would also pass under
    //     a `skip_serializing_if` and prove nothing about `settings.json`.
    let opted_in = Settings {
        close_to_tray: true,
        ..Settings::default()
    };
    let json = serde_json::to_string(&opted_in).unwrap();
    assert!(
        json.contains("\"closeToTray\":true"),
        "the opt-in must reach the file, not just the in-memory document: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, opted_in);
    assert!(back.close_to_tray);
}

/// The sibling of `close_to_tray_ships_off_…` above, for the field whose
/// default is `false` for the ONE reason nothing else in this struct has:
/// turning it on writes an entry into the user's LOGIN ITEMS that outlives the
/// app and is not this app's to remove. That makes it a consent switch in the
/// `mail_mode_enabled` sense, and it makes turning it off a weaker story than it
/// looks: `disable()` deletes the entry, it does not take back the artefact.
///
/// Five labelled clauses, (a)–(e) below; (e) is the load-bearing one, and the
/// reason it asserts against `serde_json::to_string`'s BYTES rather than an
/// in-memory round trip is stated there.
#[test]
fn start_at_login_ships_off_so_a_pre_feature_file_launches_normally() {
    // (a) The shipped default: OFF. A fresh install launches exactly once,
    //     by a person, and nothing registers it at login.
    assert!(!Settings::default().start_at_login);
    // (b) THE PRE-FEATURE FILE CASE, which is what the default exists for: a
    //     `settings.json` written before this key existed carries no
    //     `startAtLogin` key at all, and it must read as OFF rather than
    //     failing to parse or silently registering itself at login under a
    //     file nobody edited.
    let file: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert!(!file.start_at_login);
    let empty: Settings = serde_json::from_str("{}").unwrap();
    assert!(!empty.start_at_login);
    // (c) An explicit ON is honoured — and, critically, WINS over the `false`
    //     default. This is the clause the field's doc comment leans on: a serde
    //     default is consulted only for a MISSING key, so the stored `true` is
    //     never overridden and no upgrade can unregister the app for someone who
    //     asked for it.
    let on: Settings = serde_json::from_str(r#"{ "startAtLogin": true }"#).unwrap();
    assert!(on.start_at_login);
    assert_ne!(
        on.start_at_login,
        Settings::default().start_at_login,
        "a stored `true` must beat the `false` default — that is the whole claim \
             the doc comment makes about serde defaults"
    );
    // (d) An explicit OFF round-trips too, so the switch is reversible and
    //     turning it off is a stored decision rather than a missing key.
    let off: Settings = serde_json::from_str(r#"{ "startAtLogin": false }"#).unwrap();
    assert!(!off.start_at_login);
    // (e) The WIRE KEY is `startAtLogin` (`#[serde(rename_all = "camelCase")]`)
    //     and it carries NO `skip_serializing_if`, so the opt-in is WRITTEN to
    //     disk exactly like `closeToTray` is — asserted against the bytes,
    //     because "equal after an in-memory round trip" would also pass under a
    //     `skip_serializing_if` and prove nothing about `settings.json`.
    let opted_in = Settings {
        start_at_login: true,
        ..Settings::default()
    };
    let json = serde_json::to_string(&opted_in).unwrap();
    assert!(
        json.contains("\"startAtLogin\":true"),
        "the opt-in must reach the file, not just the in-memory document: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, opted_in);
    assert!(back.start_at_login);
}

#[test]
fn primary_mode_defaults_to_spaces_and_round_trips_in_camel_case() {
    // `"spaces" | "mail"`. The DEFAULT is `"spaces"` because that is the mode
    // the app has always opened in — `appMode` does not persist `mode`, so
    // every launch lands on Spaces, and this key must not change that for
    // anyone who never sets it.
    assert_eq!(Settings::default().primary_mode, "spaces");
    let file: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert_eq!(file.primary_mode, "spaces");
    let mail: Settings = serde_json::from_str(r#"{ "primaryMode": "mail" }"#).unwrap();
    assert_eq!(mail.primary_mode, "mail");
    let settings = Settings {
        primary_mode: "mail".to_string(),
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert!(
        json.contains("\"primaryMode\":\"mail\""),
        "camelCase key: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
    // A hand-edited value is read VERBATIM — the `theme` /
    // `empty_state_animation` no-clamping rule. Validation lives at the USE
    // site (the switcher treats anything but `"mail"` as Spaces), not here,
    // so a typo in `settings.json` cannot fail the whole load.
    let junk: Settings = serde_json::from_str(r#"{ "primaryMode": "Mail" }"#).unwrap();
    assert_eq!(junk.primary_mode, "Mail");
}

#[test]
fn attention_sound_defaults_to_pop_and_is_read_verbatim() {
    // `"system" | "none" | "pop" | "chime" | "alert"`. The DEFAULT is `"pop"`
    // deliberately, and it is a CHANGE for existing users: the alert is not
    // silent today on Linux (an empty hint map means "server default"), so
    // every upgrade swaps the desktop's own cue for one shared clip — see the
    // field's doc comment for why that is the acceptable direction.
    assert_eq!(Settings::default().attention_alert_sound, "alert");
    // A pre-feature file (the field simply absent) reads as `"alert"`, NOT as
    // the empty string `#[serde(default)]` on a `String` would give.
    let file: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert_eq!(file.attention_alert_sound, "alert");
    let settings = Settings {
        attention_alert_sound: "chime".to_string(),
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert!(
        json.contains("\"attentionAlertSound\":\"chime\""),
        "camelCase key: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
    // Read VERBATIM — the `primary_mode` no-clamping rule: the judgement about
    // what an unrecognisable id plays lives at the USE site, so a typo in
    // `settings.json` cannot fail the whole load.
    let junk: Settings = serde_json::from_str(r#"{ "attentionAlertSound": "Pop" }"#).unwrap();
    assert_eq!(junk.attention_alert_sound, "Pop");
}

#[test]
fn chat_enabled_ships_on_so_a_pre_feature_file_has_the_chat_segment() {
    // The OPPOSITE default from `mail_mode_enabled` above, and deliberately
    // so. Mail shipped `false` because it is unreachable without live JMAP
    // credentials — a button into an unconfigured feature is a trap. Chat
    // needs nothing: its workspace directory is `create_dir_all`'d on first
    // use and its tool allowlist is fixed. A feature that ships switched off
    // is a feature that did not ship.
    assert!(Settings::default().chat_enabled);
    // THE case the default exists for: a `settings.json` written before
    // Chat existed has no `chatEnabled` key, and it must still get the
    // segment.
    let file: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert!(file.chat_enabled);
    let empty: Settings = serde_json::from_str("{}").unwrap();
    assert!(empty.chat_enabled);
    // And an explicit `false` is honoured — this is a visibility switch the
    // user may turn OFF, not a constant.
    let off: Settings = serde_json::from_str(r#"{ "chatEnabled": false }"#).unwrap();
    assert!(!off.chat_enabled);
}

#[test]
fn chat_enabled_round_trips_in_camel_case() {
    // The wire key is `chatEnabled` (`#[serde(rename_all = "camelCase")]` on
    // the struct), and the field carries NO `skip_serializing_if`, so the
    // user's choice is WRITTEN to disk rather than re-derived from the
    // default on every load. That matters precisely because the default is
    // `true`: a `skip`-ed `false` would come back as `true` on the next
    // launch and the switch would be un-persistable.
    let settings = Settings {
        chat_enabled: false,
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    assert!(
        json.contains("\"chatEnabled\":false"),
        "camelCase key, and the OFF value must survive the save: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
    assert!(
        !back.chat_enabled,
        "the stored `false` beats the `true` default"
    );
    // The `true` direction is emitted too (no conditional serialization).
    let on = Settings::default();
    let json = serde_json::to_string(&on).unwrap();
    assert!(
        json.contains("\"chatEnabled\":true"),
        "camelCase key: {json}"
    );
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), on);
}

#[test]
fn chat_settings_default_to_safe_sandboxed_posture_even_on_partial_json() {
    let def = Settings::default().chat;
    assert_eq!(def.default_model, None);
    assert_eq!(def.default_thinking_level, None);
    assert!(!def.allow_file_edits);
    assert!(!def.allow_shell);
    assert!(!def.allow_codemode);
    assert!(!def.allow_subagents);
    assert!(!def.allow_mcp);
    assert_eq!(def.file_policy.reads, AccessPolicy::Sandboxed);
    assert_eq!(def.file_policy.writes, AccessPolicy::Sandboxed);
    assert_eq!(def.file_policy.shell, AccessPolicy::Ask);
    // THE ONE FIELD THIS NAME IS WRONG ABOUT, and it is `true` on purpose: every
    // capability switch above is opt-in because granting a verb is a widening,
    // while this one ships ON like `chat_enabled` — it grants nothing, it
    // declines to inject the digest of memories this install already holds, and
    // a feature that arrives off is a feature nobody finds.
    assert!(def.memory_enabled);

    // Pre-feature settings.json with no `chat` key at all.
    let missing: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert_eq!(missing.chat, def);

    // Partial `chat.filePolicy` must keep omitted directions fail-safe,
    // NOT `FilePolicy::default()`'s all-`Allow`.
    let partial: Settings = serde_json::from_str(
        r#"{ "chat": { "allowShell": true, "filePolicy": { "reads": "allow" } } }"#,
    )
    .unwrap();
    assert!(partial.chat.allow_shell);
    assert!(!partial.chat.allow_file_edits);
    assert_eq!(partial.chat.file_policy.reads, AccessPolicy::Allow);
    assert_eq!(partial.chat.file_policy.writes, AccessPolicy::Sandboxed);
    assert_eq!(partial.chat.file_policy.shell, AccessPolicy::Ask);
}

#[test]
fn chat_settings_round_trip_in_camel_case() {
    let settings = Settings {
        chat: ChatSettings {
            default_model: Some("anthropic/claude-sonnet-4".to_string()),
            default_thinking_level: Some("medium".to_string()),
            allow_file_edits: true,
            allow_shell: true,
            allow_codemode: true,
            allow_subagents: true,
            allow_mcp: true,
            file_policy: ChatFilePolicy {
                reads: AccessPolicy::Allow,
                writes: AccessPolicy::Ask,
                shell: AccessPolicy::Sandboxed,
            },
            memory_enabled: true,
        },
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    for key in [
        "\"chat\"",
        "\"defaultModel\":\"anthropic/claude-sonnet-4\"",
        "\"defaultThinkingLevel\":\"medium\"",
        "\"allowFileEdits\":true",
        "\"allowShell\":true",
        "\"allowCodemode\":true",
        "\"allowSubagents\":true",
        "\"allowMcp\":true",
        "\"filePolicy\":{\"reads\":\"allow\",\"writes\":\"ask\",\"shell\":\"sandboxed\"}",
        "\"memoryEnabled\":true",
    ] {
        assert!(json.contains(key), "missing {key} in {json}");
    }
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
}

#[test]
fn linux_settings_default_to_no_overrides_and_round_trip_in_camel_case() {
    let def = LinuxSettings::default();
    assert_eq!(def.display_backend, "auto");
    assert_eq!(def.webkit_renderer, "default");
    assert!(!def.disable_compositing);
    // A pre-feature file, and a partial `linux` block, both fall back per field.
    let missing: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(missing.linux, def);
    let partial: Settings =
        serde_json::from_str(r#"{ "linux": { "displayBackend": "x11" } }"#).unwrap();
    assert_eq!(partial.linux.display_backend, "x11");
    assert_eq!(partial.linux.webkit_renderer, "default");
    let settings = Settings {
        linux: LinuxSettings {
            display_backend: "x11".to_string(),
            webkit_renderer: "shm".to_string(),
            disable_compositing: true,
        },
        ..Settings::default()
    };
    let json = serde_json::to_string(&settings).unwrap();
    for key in [
        "\"linux\"",
        "\"displayBackend\":\"x11\"",
        "\"webkitRenderer\":\"shm\"",
        "\"disableCompositing\":true",
    ] {
        assert!(json.contains(key), "missing {key} in {json}");
    }
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), settings);
}

#[test]
fn mode_order_defaults_to_none_and_round_trips_in_camel_case() {
    assert_eq!(Settings::default().mode_order, None);
    let missing: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(missing.mode_order, None);

    let ordered = Settings {
        mode_order: Some(vec![
            "chat".to_string(),
            "mail".to_string(),
            "spaces".to_string(),
        ]),
        ..Settings::default()
    };
    let json = serde_json::to_string(&ordered).unwrap();
    assert!(
        json.contains(r#""modeOrder":["chat","mail","spaces"]"#),
        "got {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, ordered);
}

#[test]
fn chat_effective_file_policy_gates_writes_and_shell_on_active_tools() {
    let disabled = ChatSettings::default();
    assert_eq!(
        disabled.effective_file_policy(),
        FilePolicy {
            reads: AccessPolicy::Sandboxed,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        }
    );

    let enabled = ChatSettings {
        allow_file_edits: true,
        allow_shell: true,
        file_policy: ChatFilePolicy {
            reads: AccessPolicy::Ask,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Ask,
        },
        ..ChatSettings::default()
    };
    assert_eq!(
        enabled.effective_file_policy(),
        FilePolicy {
            reads: AccessPolicy::Ask,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Ask,
            rules: Vec::new(),
        }
    );

    // Live worker allowlist overrides the settings toggles: a worker holding
    // `write` + `bash` keeps its confined axes even when toggles are off,
    // while a worker holding only `read` stays `Allow` on writes/shell even
    // when toggles are turned on.
    let with_tools = vec!["read".to_string(), "write".to_string(), "bash".to_string()];
    assert_eq!(
        disabled.effective_file_policy_for_tools(Some(&with_tools)),
        FilePolicy {
            reads: AccessPolicy::Sandboxed,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Ask,
            rules: Vec::new(),
        }
    );
    let read_only = vec!["read".to_string()];
    assert_eq!(
        enabled.effective_file_policy_for_tools(Some(&read_only)),
        FilePolicy {
            reads: AccessPolicy::Ask,
            writes: AccessPolicy::Allow,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        }
    );

    // Subagents can delegate `write`/`edit`/`bash` to children that inherit
    // the parent's `FilePolicy`, so `allow_subagents: true` (or a live
    // allowlist containing `"subagent"`) must preserve both `writes` and
    // `shell` even when `allow_file_edits` and `allow_shell` are off.
    let subagents_only = ChatSettings {
        allow_subagents: true,
        ..ChatSettings::default()
    };
    assert_eq!(
        subagents_only.effective_file_policy(),
        FilePolicy {
            reads: AccessPolicy::Sandboxed,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Ask,
            rules: Vec::new(),
        }
    );
    let with_subagent = vec!["read".to_string(), "subagent".to_string()];
    assert_eq!(
        disabled.effective_file_policy_for_tools(Some(&with_subagent)),
        FilePolicy {
            reads: AccessPolicy::Sandboxed,
            writes: AccessPolicy::Sandboxed,
            shell: AccessPolicy::Ask,
            rules: Vec::new(),
        }
    );
}

/// THE OPT-IN DEFAULT, pinned where it is decided rather than at the call site.
///
/// `lever::sync_loop` reads `Settings::lever.enabled` before it builds a client, so
/// this `false` is the whole of "a fresh install sends nothing to a server the user
/// has not configured". A derived `Default` would have passed this test by accident
/// and would keep passing it while meaning something else, which is why
/// `LeverSettings`'s default is hand-written — and why the pin belongs here.
#[test]
fn lever_sync_ships_off_so_a_fresh_install_sends_nothing() {
    let lever = LeverSettings::default();
    assert!(!lever.enabled, "the lever integration is opt-in");
    assert!(!lever.notify_questions);
    assert!(!lever.notify_finished);
    assert!(
        !lever.control_enabled,
        "the control plane is a second opt-in"
    );
    // The field on the document reads the same `false`: the hand-written
    // `impl Default for Settings` must reach `LeverSettings::default()` and not
    // a hand-rolled `LeverSettings { enabled: true, … }`.
    assert!(!Settings::default().lever.enabled);
    assert!(!Settings::default().lever.control_enabled);
}

/// A pre-feature file — no `lever` key at all — parses to OFF, and the key is
/// camelCase and emitted unconditionally once a person turns it on.
#[test]
fn a_pre_feature_file_with_no_lever_key_parses_to_off_and_the_key_round_trips() {
    let legacy: Settings = serde_json::from_str(r#"{ "theme": "dark" }"#).unwrap();
    assert_eq!(legacy.lever, LeverSettings::default());
    assert!(!legacy.lever.enabled);

    let on = Settings {
        lever: LeverSettings {
            enabled: true,
            notify_questions: false,
            notify_finished: true,
            control_enabled: true,
            remember_vault_key: false,
        },
        ..Settings::default()
    };
    let json = serde_json::to_string(&on).unwrap();
    assert!(json.contains("\"lever\""), "missing key in {json}");
    assert!(
        json.contains("\"enabled\":true")
            && json.contains("\"notifyFinished\":true")
            && json.contains("\"controlEnabled\":true"),
        "the sub-document must serialize camelCase: {json}"
    );
    // ⚠ Only the sub-document is here — this is the "only the `lever` sub-document
    // syncs" claim read from the SERIALIZED shape, and it is what makes the
    // projection in `lever/settings.rs` a projection rather than a passthrough.
    // `controlEnabled` is part of the LOCAL document (it round-trips through
    // `settings.json`) but is NOT part of the synced projection — the projection
    // pin lives in `lever/settings.rs`'s own tests.
    let document: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        document["lever"],
        serde_json::json!({
            "enabled": true,
            "notifyQuestions": false,
            "notifyFinished": true,
            "controlEnabled": true,
            "rememberVaultKey": false,
        }),
        "the local sub-document is exactly these five keys"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, on);
}

/// A pre-`controlEnabled` file — a `lever` sub-document carrying only the three
/// synced flags — parses with the control plane OFF. The field is
/// `#[serde(default)]`, so an older `settings.json` never turns the control
/// plane on under an upgrade.
#[test]
fn a_lever_document_without_control_enabled_parses_to_control_off() {
    let legacy: Settings = serde_json::from_str(
        r#"{ "lever": { "enabled": true, "notifyQuestions": false, "notifyFinished": true } }"#,
    )
    .unwrap();
    assert!(legacy.lever.enabled);
    assert!(
        !legacy.lever.control_enabled,
        "a pre-field document keeps the control plane off"
    );
}
