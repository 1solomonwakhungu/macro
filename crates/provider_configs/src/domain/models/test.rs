use super::*;

#[test]
fn harness_kind_defaults_to_claude_code_and_parses_shorthand_and_tagged_json() {
    assert_eq!(HarnessKind::default(), HarnessKind::ClaudeCode);
    assert_eq!(
        HarnessKind::default_for_provider(ProviderKind::CustomProvider, None, None, &[]),
        HarnessKind::ClaudeCode
    );
    assert_eq!(
        HarnessKind::default_for_provider(ProviderKind::Antigravity, None, None, &[]),
        HarnessKind::Antigravity
    );

    let shorthand_cases = [
        ("\"claude-code\"", HarnessKind::ClaudeCode),
        ("\"antigravity\"", HarnessKind::Antigravity),
        ("\"agy\"", HarnessKind::Antigravity),
        ("\"codex\"", HarnessKind::Codex),
        ("\"opencode\"", HarnessKind::OpenCode),
        ("\"open-code\"", HarnessKind::OpenCode),
        ("\"hermes\"", HarnessKind::Hermes),
        ("\"pi\"", HarnessKind::Pi),
    ];
    for (raw, expected) in shorthand_cases {
        let parsed: HarnessKind = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed, expected, "shorthand {raw}");
    }

    let tagged_registry: HarnessKind =
        serde_json::from_str(r#"{"kind":"acp-registry","agentId":"antigravity-acp"}"#).unwrap();
    assert_eq!(
        tagged_registry,
        HarnessKind::AcpRegistry {
            agent_id: "antigravity-acp".to_owned(),
        }
    );

    let tagged_custom: HarnessKind = serde_json::from_str(
        r#"{"kind":"custom-acp","command":"/usr/local/bin/my-acp","args":["--stdio"]}"#,
    )
    .unwrap();
    assert_eq!(
        tagged_custom,
        HarnessKind::CustomAcp {
            command: "/usr/local/bin/my-acp".to_owned(),
            args: vec!["--stdio".to_owned()],
        }
    );
}

#[test]
fn built_in_harnesses_includes_all_seven_supported_clis() {
    let harnesses = built_in_harnesses();
    let ids: Vec<&str> = harnesses.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "claude-code",
            "antigravity",
            "codex",
            "opencode",
            "hermes",
            "pi",
            "cursor",
        ]
    );
    let agy = harnesses
        .iter()
        .find(|h| h.id == "antigravity")
        .expect("antigravity descriptor");
    assert_eq!(agy.cli_binary, "agy");
    assert_eq!(agy.default_protocol, ApiProtocol::Google);
}

#[test]
fn validation_checks_slugs_display_names_urls_and_env_keys() {
    assert_eq!(validate_slug("my-proxy_1").unwrap(), "my-proxy_1");
    assert!(validate_slug("").is_err());
    assert!(validate_slug("UpperCase").is_err());
    assert!(validate_slug("-starts-with-dash").is_err());
    assert!(validate_slug(&"a".repeat(65)).is_err());

    assert_eq!(
        normalize_slug_from_display_name("My OpenRouter Gateway!"),
        "my-openrouter-gateway"
    );
    assert_eq!(normalize_slug_from_display_name("   !!!  "), "provider");

    assert!(validate_display_name("Valid Name").is_ok());
    assert!(validate_display_name("   ").is_err());
    assert!(validate_display_name(&"a".repeat(121)).is_err());

    assert!(validate_base_url("https://api.example.com/v1").is_ok());
    assert!(validate_base_url("http://127.0.0.1:11434/v1").is_ok());
    assert!(validate_base_url("ftp://example.com").is_err());
    assert!(validate_base_url("not-a-url").is_err());
    assert!(validate_base_url("https://user:pass@api.example.com/v1").is_err());
    assert!(validate_base_url("https://user@api.example.com/v1").is_err());
    assert!(validate_base_url("https://api.example.com/v1?key=abc").is_err());
    assert!(validate_base_url("https://api.example.com/v1#section").is_err());

    assert!(validate_env_var_key("ANTHROPIC_BASE_URL").is_ok());
    assert!(validate_env_var_key("BAD=KEY").is_err());
    assert!(validate_env_var_key("BAD KEY").is_err());
    assert!(validate_env_var_key("").is_err());
}

#[test]
fn resolve_harness_env_matches_protocol_rules_and_user_override_precedence() {
    let now = Utc::now();
    let instance = DecryptedProviderInstance {
        instance: ProviderInstanceView {
            id: Uuid::now_v7(),
            slug: "my-proxy".to_owned(),
            display_name: "My Proxy".to_owned(),
            provider_kind: ProviderKind::CustomProvider,
            harness: HarnessKind::ClaudeCode,
            api_protocol: ApiProtocol::Anthropic,
            base_url: Some("https://proxy.example.com".to_owned()),
            has_api_key: true,
            api_key_hint: Some("••••7890".to_owned()),
            env_vars: BTreeMap::from([
                ("CUSTOM_HEADER".to_owned(), "yes".to_owned()),
                (
                    "ANTHROPIC_BASE_URL".to_owned(),
                    "https://override.example.com".to_owned(),
                ),
            ]),
            secret_env_keys: vec!["EXTRA_SECRET".to_owned()],
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: Some("claude-sonnet-4-5".to_owned()),
            custom_models: Vec::new(),
            enabled: true,
            is_default_for_workspace_ai: false,
            created_at: now,
            updated_at: now,
        },
        secrets: ProviderSecrets {
            api_key: Some(Zeroizing::new("sk-test-1234567890".to_owned())),
            secret_env_vars: BTreeMap::from([(
                "EXTRA_SECRET".to_owned(),
                Zeroizing::new("top-secret-val".to_owned()),
            )]),
        },
    };

    let env = resolve_harness_env(&instance);
    assert_eq!(
        env.get("ANTHROPIC_BASE_URL").map(String::as_str),
        Some("https://override.example.com")
    );
    assert_eq!(
        env.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str),
        Some("sk-test-1234567890")
    );
    assert_eq!(env.get("ANTHROPIC_API_KEY").map(String::as_str), Some(""));
    assert_eq!(
        env.get("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env.get("EXTRA_SECRET").map(String::as_str),
        Some("top-secret-val")
    );

    let mut agy = instance.clone();
    agy.instance.harness = HarnessKind::Antigravity;
    agy.instance.api_protocol = ApiProtocol::Google;
    agy.instance.env_vars.clear();
    let agy_env = resolve_harness_env(&agy);
    assert_eq!(
        agy_env.get("ANTIGRAVITY_API_BASE_URL").map(String::as_str),
        Some("https://proxy.example.com")
    );
    assert_eq!(
        agy_env.get("GOOGLE_GEMINI_BASE_URL").map(String::as_str),
        Some("https://proxy.example.com")
    );
    assert_eq!(
        agy_env.get("GEMINI_API_KEY").map(String::as_str),
        Some("sk-test-1234567890")
    );
}

#[test]
fn secrets_debug_and_hints_never_leak_plaintext() {
    let secrets = ProviderSecrets {
        api_key: Some(Zeroizing::new("sk-live-super-secret-abcd".to_owned())),
        secret_env_vars: BTreeMap::from([(
            "MY_TOKEN".to_owned(),
            Zeroizing::new("do-not-log-me".to_owned()),
        )]),
    };

    assert_eq!(secrets.api_key_hint().as_deref(), Some("••••abcd"));
    assert_eq!(mask_api_key("short"), "••••");

    let debug_output = format!("{secrets:?}");
    assert!(!debug_output.contains("sk-live-super-secret-abcd"));
    assert!(!debug_output.contains("do-not-log-me"));
    assert!(debug_output.contains("MY_TOKEN"));
}

#[test]
fn runtime_provider_config_does_not_duplicate_api_key_into_env_vars() {
    let now = Utc::now();
    let decrypted = DecryptedProviderInstance {
        instance: ProviderInstanceView {
            id: Uuid::now_v7(),
            slug: "anthropic-proxy".to_owned(),
            display_name: "Anthropic Proxy".to_owned(),
            provider_kind: ProviderKind::CustomProvider,
            harness: HarnessKind::ClaudeCode,
            api_protocol: ApiProtocol::Anthropic,
            base_url: Some("https://proxy.example.com".to_owned()),
            has_api_key: true,
            api_key_hint: Some("••••7890".to_owned()),
            env_vars: BTreeMap::from([("CUSTOM_FLAG".to_owned(), "enabled".to_owned())]),
            secret_env_keys: vec!["EXTRA_SECRET".to_owned()],
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: Some("claude-sonnet-4-5".to_owned()),
            custom_models: Vec::new(),
            enabled: true,
            is_default_for_workspace_ai: true,
            created_at: now,
            updated_at: now,
        },
        secrets: ProviderSecrets {
            api_key: Some(Zeroizing::new("sk-live-do-not-duplicate".to_owned())),
            secret_env_vars: BTreeMap::from([(
                "EXTRA_SECRET".to_owned(),
                Zeroizing::new("secret-override".to_owned()),
            )]),
        },
    };

    let synced = RuntimeProviderConfig::from(&decrypted);
    assert_eq!(synced.api_key.as_deref(), Some("sk-live-do-not-duplicate"));
    assert!(!synced.clear_api_key);
    assert_eq!(
        synced.env_vars.get("CUSTOM_FLAG").map(String::as_str),
        Some("enabled")
    );
    assert_eq!(
        synced.env_vars.get("EXTRA_SECRET").map(String::as_str),
        Some("secret-override")
    );
    // Plaintext api_key must NOT be duplicated into protocol env vars.
    assert!(!synced.env_vars.contains_key("ANTHROPIC_AUTH_TOKEN"));
    assert!(!synced.env_vars.contains_key("ANTHROPIC_API_KEY"));
    assert!(!synced.env_vars.contains_key("OPENAI_API_KEY"));
    assert!(!synced.env_vars.contains_key("GEMINI_API_KEY"));
    assert!(
        !synced
            .env_vars
            .values()
            .any(|v| v.contains("sk-live-do-not-duplicate"))
    );
}
