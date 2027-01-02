use super::*;

#[test]
fn settings_round_trip_with_the_new_fields() {
    // THE ADDITIVE `chat_enabled` IS NAMED HERE because this literal is
    // EXHAUSTIVE — no `..Settings::default()` base (see the comment on
    // `subagent_models` below: a struct-update base is not available here) —
    // so a new `Settings` field cannot be added to the crate without a line
    // in this file. That is the ratchet consequence the field's own doc
    // comment does not see from `config/settings_types.rs`.
    //
    // It is `false`, NOT the `true` default, on purpose: the exhaustive
    // literal exists to prove every field survives the wire, and a field
    // seeded with its own default proves nothing about being serialized.
    // `chat_enabled_ships_on_so_a_pre_feature_file_has_the_chat_segment` and
    // `chat_enabled_round_trips_in_camel_case` in
    // `config/settings_types.rs` are the defaulting / camelCase pins.
    let settings = Settings {
        chat_enabled: false,
        theme: "system".to_string(),
        palette: Some("dracula".to_string()),
        pane_layout: serde_json::json!({ "chatWidth": 480 }),
        default_thinking_level: Some("high".to_string()),
        enabled_tools: vec!["read".to_string()],
        default_trust_new_spaces: true,
        mail_mode_enabled: false,
        primary_mode: "mail".to_string(),
        default_model: Some("anthropic/claude-opus-4".to_string()),
        providers: vec![ProviderConfig {
            id: "my-gateway".to_string(),
            name: "My Gateway".to_string(),
            base_url: "http://localhost:8080/v1".to_string(),
            api_key: String::new(),
            api: "openai-completions".into(),
            key_url: None,
            auth_mode: "api_key".into(),
            // (issue #127) The mechanical additive grow: no OIDC login on this fixture.
            oidc: None,
            headers: None,
            allow_insecure_http: false,
            // (issue #128) The additive ADC flag, OFF here (the default).
            use_gcloud_token_auth: false,
        }],
        font: FontSettings {
            size_px: 18,
            ui_family: Some("Inter".to_string()),
            code_family: Some("JetBrains Mono".to_string()),
        },
        mcp_servers: std::collections::HashMap::from([
            (
                "tama".to_string(),
                serde_json::json!({ "url": "https://tama/mcp" }),
            ),
            (
                "local".to_string(),
                serde_json::json!({ "command": "npx", "args": ["-y", "x-mcp"] }),
            ),
        ]),
        default_thinking_levels: HashMap::from([("a/b".to_string(), "xhigh".to_string())]),
        // (ADR 0066) The legacy `subagentModels` map stays in this
        // exhaustive literal (a struct-update base is not available here)
        // but must be EMPTY: a `skip_serializing` field cannot come back
        // from the document, so a POPULATED value would redden the
        // `assert_eq!(back, settings)` below for the correct reason — the
        // key is never written again. The legacy READ path is pinned
        // through `load_settings` on a JSON string instead, see
        // `a_legacy_subagent_models_file_folds_into_agent_overrides_on_load`,
        // and the never-written guarantee is asserted directly just under
        // the key list. The populated-map round-trip this literal used to
        // cover now belongs to the map that ships:
        subagent_models: HashMap::new(),
        agent_overrides: std::collections::HashMap::from([(
            "scout".to_string(),
            AgentOverrideFields {
                model: Some("tama/m-1".to_string()),
                thinking: Some("low".to_string()),
                tools: Some(vec!["read".to_string()]),
            },
        )]),
        spinner_style: Some("marquee".to_string()),
        empty_state_animation: Some("static".to_string()),
        session_naming_enabled: false,
        session_naming_model: Some("tama/m-1:xhigh".to_string()),
        session_naming_reasoning: Some("minimal".to_string()),
        attention_alerts_enabled: false,
        attention_alert_delay_secs: 60,
        // A NON-default value, so a dropped serialization is caught by the
        // key list below rather than passing on the default.
        attention_alert_sound: "chime".to_string(),
        subagent_dead_bound_secs: 300,
        file_policy: FilePolicy {
            reads: AccessPolicy::Sandboxed,
            writes: AccessPolicy::Ask,
            shell: AccessPolicy::Allow,
            rules: Vec::new(),
        },
        web: WebSettings {
            brave_api_key: "b".to_string(),
            tavily_api_key: "t".to_string(),
            perplexity_api_key: "p".to_string(),
            keenable_api_key: "k".to_string(),
            searxng_url: "s".to_string(),
            default_provider: "brave".to_string(),
            proxy: "px".to_string(),
        },
        chat: ChatSettings::default(),
        mode_order: None,
        linux: LinuxSettings::default(),
        // `true`, NOT the `false` default, for the reason spelled out on
        // `chat_enabled` above: a field seeded with its own default proves
        // nothing about being serialized. `close_to_tray_ships_off_so_a_pre_feature_file_keeps_quitting_on_close`
        // and `chat_enabled_round_trips_in_camel_case` in
        // `config/settings_types.rs` are the defaulting / camelCase pins.
        close_to_tray: true,
        // Same rule again — `true`, NOT the `false` default — and the wire key
        // (`startAtLogin`) is pinned in the BYTES by
        // `start_at_login_ships_off_so_a_pre_feature_file_launches_normally`'s
        // clause (e) rather than in the key list below, which does not name
        // every serialized key and has never named `closeToTray` either.
        start_at_login: true,
        auto_compact_threshold_tokens: Some(64_000),
        external_harnesses: Vec::new(),
        // ⚠ THIS IS THE ONE LINE THE `lever` FIELD COSTS THIS FILE, and the file
        // is ledgered at 1285 code lines in `scripts/file-size-baseline.txt`, so
        // the rise is recorded with `check-file-size.sh --update` and belongs in
        // the PR body. It is the ratchet working as designed: this literal is
        // EXHAUSTIVE (no `..Settings::default()` base — every sibling in the crate
        // carries one, which is why only this file rose), so a new `Settings` field
        // cannot be added anywhere in the crate without a line here.
        //
        // `true`, NOT the `false` default, on the same rule `chat_enabled` and
        // `close_to_tray` above: a field seeded with its own default proves nothing
        // about being serialized, and `lever_sync_ships_off_so_a_fresh_install_sends_nothing`
        // in `config/settings_types.rs` is the defaulting pin.
        lever: LeverSettings {
            enabled: true,
            notify_finished: true,
            ..Default::default()
        },
    };
    let json = serde_json::to_string(&settings).unwrap();
    for key in [
        "\"defaultThinkingLevel\"",
        "\"palette\"",
        "\"enabledTools\"",
        "\"defaultTrustNewSpaces\"",
        "\"defaultModel\"",
        "\"providers\"",
        "\"mcpServers\"",
        "\"font\"",
        "\"sizePx\"",
        "\"defaultThinkingLevels\"",
        "\"agentOverrides\"",
        "\"spinnerStyle\"",
        // Kept beside its sibling on purpose: this list pins the serialized
        // DOCUMENT shape (the key set a settings.json carries), while
        // `empty_state_animation_defaults_to_none_and_round_trips` pins the
        // field's defaulting and value round-trip. Different claims — a
        // field that still parses but stops being serialized is caught ONLY
        // here, so it has to be enumerated here too.
        "\"emptyStateAnimation\"",
        "\"filePolicy\"",
        "\"web\"",
        "\"sessionNamingEnabled\"",
        "\"sessionNamingModel\"",
        "\"sessionNamingReasoning\"",
        "\"attentionAlertsEnabled\"",
        "\"attentionAlertDelaySecs\"",
        "\"attentionAlertSound\"",
        "\"subagentDeadBoundSecs\"",
        "\"autoCompactThresholdTokens\"",
    ] {
        assert!(json.contains(key), "missing {key} in {json}");
    }
    // (ADR 0066) Stated positively, not inherited from
    // `the_legacy_subagent_models_key_never_reaches_the_file_again`: a
    // populated `Settings` must not carry the retired key.
    assert!(
        !json.contains("\"subagentModels\""),
        "the retired legacy key must never be serialized: {json}"
    );
    let back: Settings = serde_json::from_str(&json).unwrap();
    assert_eq!(back, settings);
}

#[test]
fn load_settings_migrates_legacy_mark_done_tool_names() {
    let dir = tempfile::tempdir().unwrap();
    let raw = serde_json::json!({
        "enabledTools": ["read", "mark_done", "write"],
        "agentOverrides": {
            "coder": {
                "tools": ["read", "mark_done"]
            },
            "reviewer": {
                "tools": ["mark_session_done", "mark_done", "read"]
            }
        }
    });
    fs::write(
        dir.path().join("settings.json"),
        serde_json::to_string_pretty(&raw).unwrap(),
    )
    .unwrap();

    let loaded = load_settings(dir.path());
    assert_eq!(
        loaded.enabled_tools,
        vec!["read", "mark_session_done", "write"]
    );
    assert_eq!(
        loaded.agent_overrides["coder"].tools.as_deref(),
        Some(&["read".to_string(), "mark_session_done".to_string()][..])
    );
    assert_eq!(
        loaded.agent_overrides["reviewer"].tools.as_deref(),
        Some(&["mark_session_done".to_string(), "read".to_string()][..])
    );
}
