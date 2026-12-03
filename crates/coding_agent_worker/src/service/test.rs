use super::*;
use harness_id::HarnessId;

#[tokio::test]
async fn closing_stdin_stops_an_embedded_service() {
    use std::future::Future as _;
    use std::task::Poll;

    let (reader, writer) = tokio::io::duplex(1);
    drop(writer);
    let closed = stdin_closed(reader, false);
    tokio::pin!(closed);

    let state = std::future::poll_fn(|cx| Poll::Ready(closed.as_mut().poll(cx))).await;
    assert!(state.is_ready());
}

#[tokio::test]
async fn closing_stdin_does_not_stop_a_managed_system_service() {
    use std::future::Future as _;
    use std::task::Poll;

    let (reader, writer) = tokio::io::duplex(1);
    drop(writer);
    let closed = stdin_closed(reader, true);
    tokio::pin!(closed);

    let state = std::future::poll_fn(|cx| Poll::Ready(closed.as_mut().poll(cx))).await;
    assert!(state.is_pending());
}

#[test]
fn creates_a_config_from_setup_flags() {
    let directory = tempfile::tempdir().expect("temp dir");
    // Neither the config directory nor the workspace exist yet; setup
    // creates both.
    let path = directory.path().join("state").join("macrod.toml");
    let workspace = directory.path().join("workspace");
    let agent = agent_catalog::custom("hermes acp").expect("custom agent");

    configure(
        &path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: Some("custom".to_owned()),
            workspace: Some(workspace.clone()),
            provider: None,
            provider_json: None,
        },
        Some(agent),
    )
    .expect("configure");

    let config = Config::load(&path).expect("load created config");
    assert_eq!(config.harness.command, "hermes");
    assert_eq!(config.harness.args, ["acp"]);
    assert_eq!(config.workspace.path, workspace);
    assert!(workspace.is_dir());
    assert!(config.credentials.is_none());
}

#[test]
fn reconfigures_without_dropping_credentials() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("macrod.toml");
    let workspace = directory.path().join("workspace");
    let agent = agent_catalog::custom("hermes acp").expect("custom agent");
    configure(
        &path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: Some("custom".to_owned()),
            workspace: Some(workspace),
            provider: None,
            provider_json: None,
        },
        Some(agent),
    )
    .expect("configure");

    let credentials = HarnessCredentials {
        harness_id: HarnessId::TEST_A,
        token: "mhns_test_secret".to_owned(),
        pairing_id: None,
    };
    ConfigForm::load(&path)
        .expect("load form")
        .persist_credentials(&credentials)
        .expect("persist credentials");

    let moved = directory.path().join("elsewhere");
    configure(
        &path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: None,
            workspace: Some(moved.clone()),
            provider: None,
            provider_json: None,
        },
        None,
    )
    .expect("reconfigure");

    let config = Config::load(&path).expect("load edited config");
    assert_eq!(config.credentials, Some(credentials));
    assert_eq!(config.workspace.path, moved);
    // Untouched settings survive the edit.
    assert_eq!(config.harness.command, "hermes");
}

#[test]
fn reconfiguring_drops_settings_older_releases_wrote() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("macrod.toml");
    let workspace = directory.path().join("workspace");
    std::fs::write(
        &path,
        format!(
            r#"[identity]
name = "laptop"
allow_permission_bypass = true

[server]
port = 8080

[credentials]
harness_id = "{harness_id}"
token = "mhns_test_secret"
scope = "personal"

[harness]
command = "hermes"
args = ["acp"]

[workspace]
path = "{workspace}"
"#,
            harness_id = HarnessId::TEST_A,
            workspace = workspace.display(),
        ),
    )
    .expect("write old config");
    assert!(Config::load(&path).is_err());

    configure(
        &path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: Some("custom".to_owned()),
            workspace: Some(workspace.clone()),
            provider: None,
            provider_json: None,
        },
        Some(agent_catalog::custom("hermes acp").expect("custom agent")),
    )
    .expect("reconfigure an old config");

    let config = Config::load(&path).expect("load migrated config");
    assert_eq!(
        config.credentials,
        Some(HarnessCredentials {
            harness_id: HarnessId::TEST_A,
            token: "mhns_test_secret".to_owned(),
            pairing_id: None,
        })
    );
    assert_eq!(config.workspace.path, workspace);
}

#[test]
fn creating_a_config_requires_an_agent() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("macrod.toml");
    let error = configure(
        &path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: None,
            workspace: Some(directory.path().to_owned()),
            provider: None,
            provider_json: None,
        },
        None,
    )
    .expect_err("creation without an agent must fail");
    assert!(format!("{error}").contains("--agent"));
}

#[test]
fn fatal_root_message_keeps_the_root_line() {
    assert_eq!(
        fatal_root_message("\n ● the pairing code expired\n ╰ crates/x.rs:1\n"),
        "the pairing code expired"
    );
    assert_eq!(fatal_root_message("plain failure"), "plain failure");
}

#[test]
fn detect_agents_json_is_backward_compatible_and_includes_all_presets() {
    struct FakeCommands(std::collections::HashMap<&'static str, PathBuf>);
    impl CommandLookup for FakeCommands {
        fn resolve(&self, command: &str) -> Option<&Path> {
            self.0.get(command).map(PathBuf::as_path)
        }
        fn adapter_root(&self) -> Option<&Path> {
            Some(Path::new("/home/test/.macrod/adapters"))
        }
    }

    let commands = FakeCommands(std::collections::HashMap::from([(
        "agy",
        PathBuf::from("/usr/local/bin/agy"),
    )]));
    let raw = detect_agents_json_with(&commands);
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid detect-agents JSON");

    // Backward-compatible `agents` array lists installed presets only.
    let agents = parsed["agents"].as_array().expect("agents array");
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["id"], "antigravity");
    assert_eq!(agents[0]["name"], "Antigravity CLI");
    assert_eq!(agents[0]["needs_install"], false);

    // Rich `all_presets` includes installed and missing presets with diagnostics.
    let all_presets = parsed["all_presets"].as_array().expect("all_presets array");
    assert!(all_presets.len() >= 7);
    assert_eq!(all_presets[0]["id"], "claude-code");
    assert_eq!(all_presets[0]["installed"], false);
    assert_eq!(all_presets[0]["is_default"], true);
    assert_eq!(all_presets[0]["supports_custom_provider"], true);

    assert_eq!(all_presets[1]["id"], "antigravity");
    assert_eq!(all_presets[1]["installed"], true);
    assert_eq!(all_presets[1]["binary_path"], "/usr/local/bin/agy");
    assert_eq!(all_presets[1]["is_default"], true);
    assert_eq!(all_presets[1]["launch_command"], "agy");
    assert_eq!(all_presets[1]["launch_args"], serde_json::json!(["acp"]));

    let pi = all_presets
        .iter()
        .find(|entry| entry["id"] == "pi")
        .expect("pi in all_presets");
    assert_eq!(pi["installed"], false);
    assert_eq!(pi["missing"], serde_json::json!(["pi", "npm"]));
}

#[test]
fn providers_set_and_list_persist_with_0600_and_redact_secrets() {
    let directory = tempfile::tempdir().expect("temp dir");
    let config_path = directory.path().join("macrod.toml");

    // Empty config path lists zero providers cleanly.
    let empty: serde_json::Value =
        serde_json::from_str(&providers_list_json_at(&config_path).expect("list empty"))
            .expect("json");
    assert_eq!(empty["active_provider"], serde_json::Value::Null);
    assert_eq!(empty["providers"].as_array().expect("array").len(), 0);

    // Persist a custom provider without specifying harness -> defaults to ClaudeCode!
    let set_payload = r#"{
        "active_provider": "claude-proxy",
        "providers": [
            {
                "id": "claude-proxy",
                "display_name": "Claude Proxy",
                "base_url": "https://proxy.example.com",
                "api_key": "sk-secret-value-4321",
                "models": ["claude-sonnet-4-5"]
            }
        ]
    }"#;
    let saved_json = providers_set_json_at(&config_path, set_payload).expect("providers set");
    assert!(!saved_json.contains("sk-secret-value-4321"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&config_path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let config = Config::load(&config_path).expect("reload config");
    assert_eq!(config.active_provider.as_deref(), Some("claude-proxy"));
    assert_eq!(config.providers.len(), 1);
    assert_eq!(
        config.providers[0].harness,
        providers::HarnessKind::ClaudeCode
    );
    assert_eq!(
        config.providers[0].api_protocol,
        providers::ApiProtocol::Anthropic
    );

    let listed_json = providers_list_json_at(&config_path).expect("providers list");
    assert!(!listed_json.contains("sk-secret-value-4321"));
    let listed: serde_json::Value = serde_json::from_str(&listed_json).expect("list json");
    assert_eq!(listed["active_provider"], "claude-proxy");
    assert_eq!(listed["providers"][0]["has_api_key"], true);
    assert_eq!(listed["providers"][0]["api_key_preview"], "••••4321");

    // Verify select_active_provider picks config.active_provider, --provider, or --provider-json.
    let selected = select_active_provider(
        &config,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: None,
            workspace: None,
            provider: None,
            provider_json: None,
        },
    )
    .expect("select active")
    .expect("some active");
    assert_eq!(selected.id, "claude-proxy");

    let ephemeral_path = directory.path().join("ephemeral.json");
    std::fs::write(
        &ephemeral_path,
        r#"{"id":"ephemeral","display_name":"Ephemeral","harness":"antigravity","base_url":"https://agy.example.com"}"#,
    )
    .expect("write ephemeral");
    let from_file = select_active_provider(
        &config,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: None,
            workspace: None,
            provider: None,
            provider_json: Some(ephemeral_path),
        },
    )
    .expect("select provider_json")
    .expect("some provider_json");
    assert_eq!(from_file.id, "ephemeral");
    assert_eq!(from_file.harness, providers::HarnessKind::Antigravity);
}

#[test]
fn providers_set_writes_canonical_api_protocols_to_toml() {
    let directory = tempfile::tempdir().expect("temp dir");
    let config_path = directory.path().join("macrod.toml");

    let payload = r#"{
        "providers": [
            { "id": "p-ant", "display_name": "Ant", "api_protocol": "anthropic" },
            { "id": "p-oai", "display_name": "OAI", "harness": "codex" },
            { "id": "p-resp", "display_name": "Resp", "api_protocol": "openai-responses" },
            { "id": "p-goog", "display_name": "Google", "harness": "antigravity" }
        ]
    }"#;
    providers_set_json_at(&config_path, payload).expect("providers set");

    let raw = std::fs::read_to_string(&config_path).expect("read toml");
    assert!(raw.contains(r#"api_protocol = "anthropic""#), "{raw}");
    assert!(
        raw.contains(r#"api_protocol = "openai-compatible""#),
        "{raw}"
    );
    assert!(
        raw.contains(r#"api_protocol = "openai-responses""#),
        "{raw}"
    );
    assert!(raw.contains(r#"api_protocol = "google""#), "{raw}");
    assert!(!raw.contains("open-ai-compatible"), "{raw}");
    assert!(!raw.contains("open-ai-responses"), "{raw}");
    assert!(!raw.contains(r#"api_protocol = "gemini""#), "{raw}");
    assert!(!raw.contains(r#"api_protocol = "openai""#), "{raw}");
}

#[test]
fn configure_with_agent_clears_active_provider_unless_provider_flag_given() {
    let directory = tempfile::tempdir().expect("temp dir");
    let config_path = directory.path().join("macrod.toml");
    let workspace = directory.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("mkdir workspace");

    providers_set_json_at(
        &config_path,
        r#"{
            "active_provider": "claude-proxy",
            "providers": [
                {
                    "id": "claude-proxy",
                    "display_name": "Claude Proxy",
                    "base_url": "https://proxy.example.com"
                }
            ]
        }"#,
    )
    .expect("seed active provider");

    // Changing only workspace keeps `active_provider`.
    configure(
        &config_path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: None,
            workspace: Some(workspace.clone()),
            provider: None,
            provider_json: None,
        },
        None,
    )
    .expect("workspace-only configure");
    let after_workspace = Config::load(&config_path).expect("load after workspace");
    assert_eq!(
        after_workspace.active_provider.as_deref(),
        Some("claude-proxy")
    );

    // Switching back to a built-in `--agent` without `--provider` clears
    // `active_provider` while preserving saved `[[providers]]`.
    configure(
        &config_path,
        &ServiceOptions {
            ignore_stdin_eof: false,
            config: None,
            profile: None,
            agent: Some("antigravity".to_owned()),
            workspace: None,
            provider: None,
            provider_json: None,
        },
        Some(agent_catalog::custom("agy acp").expect("agy agent")),
    )
    .expect("switch to --agent");
    let after_agent = Config::load(&config_path).expect("load after agent switch");
    assert_eq!(after_agent.active_provider, None);
    assert_eq!(after_agent.providers.len(), 1);
    assert_eq!(after_agent.harness.command, "agy");
    assert_eq!(
        select_active_provider(
            &after_agent,
            &ServiceOptions {
                ignore_stdin_eof: false,
                config: None,
                profile: None,
                agent: None,
                workspace: None,
                provider: None,
                provider_json: None,
            },
        )
        .expect("select after switch"),
        None
    );
}
