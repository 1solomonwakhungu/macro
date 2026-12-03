use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

struct FakeCommands(HashMap<&'static str, PathBuf>);

impl FakeCommands {
    fn new(names: &[&'static str]) -> Self {
        Self(
            names
                .iter()
                .map(|name| (*name, PathBuf::from(format!("/bin/{name}"))))
                .collect(),
        )
    }
}

impl CommandLookup for FakeCommands {
    fn resolve(&self, command: &str) -> Option<&Path> {
        self.0.get(command).map(PathBuf::as_path)
    }

    fn adapter_root(&self) -> Option<&Path> {
        Some(Path::new("/home/test/.macrod/adapters"))
    }
}

#[test]
fn custom_provider_defaults_harness_to_claude_code_and_protocol_to_anthropic() {
    let json = r#"{
        "id": "claude-proxy",
        "display_name": "Claude Proxy",
        "base_url": "https://proxy.example.com",
        "api_key": "sk-ant-test-secret-1234"
    }"#;

    let provider: ProviderInstanceConfig =
        serde_json::from_str(json).expect("deserialize minimal custom provider");

    assert_eq!(provider.harness, HarnessKind::ClaudeCode);
    assert_eq!(provider.api_protocol, ApiProtocol::Anthropic);
    assert!(provider.enabled);
    assert_eq!(
        provider.base_url.as_deref(),
        Some("https://proxy.example.com")
    );
    assert_eq!(
        provider.api_key.as_ref().map(SecretApiKey::as_str),
        Some("sk-ant-test-secret-1234")
    );
    provider.validate().expect("valid provider");
}

#[test]
fn protocol_defaults_intelligently_for_each_harness() {
    let codex: ProviderInstanceConfig = serde_json::from_str(
        r#"{ "id": "codex-or", "display_name": "OpenRouter Codex", "harness": "codex" }"#,
    )
    .expect("deserialize codex provider");
    assert_eq!(codex.harness, HarnessKind::Codex);
    assert_eq!(codex.api_protocol, ApiProtocol::OpenAiCompatible);

    let agy: ProviderInstanceConfig = serde_json::from_str(
        r#"{ "id": "agy-custom", "display_name": "Antigravity", "harness": "antigravity" }"#,
    )
    .expect("deserialize antigravity provider");
    assert_eq!(agy.harness, HarnessKind::Antigravity);
    assert_eq!(agy.api_protocol, ApiProtocol::Google);

    let pi: ProviderInstanceConfig = serde_json::from_str(
        r#"{ "id": "pi-custom", "display_name": "Pi", "harness": { "kind": "pi" } }"#,
    )
    .expect("deserialize pi provider");
    assert_eq!(pi.harness, HarnessKind::Pi);
    assert_eq!(pi.api_protocol, ApiProtocol::OpenAiCompatible);
}

#[test]
fn api_protocol_serializes_canonically_for_display_as_ref_and_serde() {
    let cases = [
        (ApiProtocol::Anthropic, "anthropic"),
        (ApiProtocol::OpenAiCompatible, "openai-compatible"),
        (ApiProtocol::OpenAiResponses, "openai-responses"),
        (ApiProtocol::Google, "google"),
    ];
    for (protocol, canonical) in cases {
        assert_eq!(protocol.as_ref(), canonical);
        assert_eq!(protocol.to_string(), canonical);
        assert_eq!(
            serde_json::to_string(&protocol).expect("serialize protocol"),
            format!("\"{canonical}\"")
        );
        assert_eq!(
            canonical.parse::<ApiProtocol>().expect("parse canonical"),
            protocol
        );
    }

    // Aliases still parse cleanly into canonical enum variants.
    assert_eq!(
        "openai".parse::<ApiProtocol>().expect("openai alias"),
        ApiProtocol::OpenAiCompatible
    );
    assert_eq!(
        "open-ai-compatible"
            .parse::<ApiProtocol>()
            .expect("open-ai-compatible alias"),
        ApiProtocol::OpenAiCompatible
    );
    assert_eq!(
        "openai_responses"
            .parse::<ApiProtocol>()
            .expect("openai_responses alias"),
        ApiProtocol::OpenAiResponses
    );
    assert_eq!(
        "gemini".parse::<ApiProtocol>().expect("gemini alias"),
        ApiProtocol::Google
    );
}

#[test]
fn api_key_is_redacted_in_debug_and_summary() {
    let provider: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "secret-test",
            "display_name": "Secret Test",
            "api_key": "sk-super-secret-value-9876"
        }"#,
    )
    .expect("deserialize provider");

    let debug = format!("{provider:?}");
    assert!(debug.contains("[REDACTED]"), "debug was: {debug}");
    assert!(!debug.contains("sk-super-secret-value-9876"));

    let summary = provider.summary();
    assert!(summary.has_api_key);
    assert_eq!(summary.api_key_preview.as_deref(), Some("••••9876"));
    let summary_json = serde_json::to_string(&summary).expect("serialize summary");
    assert!(!summary_json.contains("sk-super-secret-value-9876"));
}

#[test]
fn resolve_provider_env_sets_claude_proxy_vars_and_applies_overrides_last() {
    let provider: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "claude-proxy",
            "display_name": "Claude Proxy",
            "base_url": "https://proxy.example.com/anthropic",
            "api_key": "proxy-token-abc",
            "env_vars": {
                "ANTHROPIC_BASE_URL": "https://override.example.com",
                "CUSTOM_HEADER_FLAG": "enabled"
            }
        }"#,
    )
    .expect("deserialize provider");

    let env = resolve_provider_env(&provider);
    assert_eq!(
        env.get("ANTHROPIC_BASE_URL").map(String::as_str),
        Some("https://override.example.com")
    );
    assert_eq!(
        env.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str),
        Some("proxy-token-abc")
    );
    assert_eq!(env.get("ANTHROPIC_API_KEY").map(String::as_str), Some(""));
    assert_eq!(
        env.get("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env.get("CUSTOM_HEADER_FLAG").map(String::as_str),
        Some("enabled")
    );
}

#[test]
fn resolve_provider_env_maps_codex_antigravity_and_generic_harnesses() {
    let codex: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "codex-litellm",
            "display_name": "LiteLLM Codex",
            "harness": "codex",
            "base_url": "http://localhost:4000/v1",
            "api_key": "sk-litellm"
        }"#,
    )
    .expect("codex");
    let codex_env = resolve_provider_env(&codex);
    assert_eq!(
        codex_env,
        BTreeMap::from([
            ("OPENAI_API_KEY".to_owned(), "sk-litellm".to_owned()),
            (
                "OPENAI_BASE_URL".to_owned(),
                "http://localhost:4000/v1".to_owned(),
            ),
        ])
    );

    let agy: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "agy-gateway",
            "display_name": "Antigravity Gateway",
            "harness": "antigravity",
            "base_url": "https://gemini-proxy.example.com",
            "api_key": "gem-key"
        }"#,
    )
    .expect("agy");
    let agy_env = resolve_provider_env(&agy);
    assert_eq!(
        agy_env.get("ANTIGRAVITY_API_BASE_URL").map(String::as_str),
        Some("https://gemini-proxy.example.com")
    );
    assert_eq!(
        agy_env.get("GOOGLE_GEMINI_BASE_URL").map(String::as_str),
        Some("https://gemini-proxy.example.com")
    );
    assert_eq!(
        agy_env.get("GEMINI_API_KEY").map(String::as_str),
        Some("gem-key")
    );
    assert_eq!(
        agy_env.get("GOOGLE_API_KEY").map(String::as_str),
        Some("gem-key")
    );

    let opencode_anthropic: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "opencode-ant",
            "display_name": "OpenCode Anthropic",
            "harness": "opencode",
            "api_protocol": "anthropic",
            "base_url": "https://ant.example.com",
            "api_key": "ant-key"
        }"#,
    )
    .expect("opencode anthropic");
    let oc_env = resolve_provider_env(&opencode_anthropic);
    assert_eq!(
        oc_env.get("ANTHROPIC_BASE_URL").map(String::as_str),
        Some("https://ant.example.com")
    );
    assert_eq!(
        oc_env.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str),
        Some("ant-key")
    );
    assert_eq!(
        oc_env.get("ANTHROPIC_API_KEY").map(String::as_str),
        Some("ant-key")
    );
}

#[test]
fn resolve_provider_harness_merges_cli_env_and_provider_env() {
    let provider: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "claude-custom",
            "display_name": "Custom Claude",
            "base_url": "https://proxy.example.com",
            "api_key": "tok-1"
        }"#,
    )
    .expect("provider");

    let resolved =
        resolve_provider_harness(&provider, &FakeCommands::new(&["claude", "npm"]), None)
            .expect("resolve claude harness");

    assert_eq!(resolved.agent_id, Some("claude-code"));
    assert_eq!(
        resolved
            .harness
            .env
            .get("CLAUDE_CODE_EXECUTABLE")
            .map(String::as_str),
        Some("/bin/claude")
    );
    assert_eq!(
        resolved
            .harness
            .env
            .get("ANTHROPIC_BASE_URL")
            .map(String::as_str),
        Some("https://proxy.example.com")
    );
    assert_eq!(
        resolved
            .harness
            .env
            .get("ANTHROPIC_AUTH_TOKEN")
            .map(String::as_str),
        Some("tok-1")
    );
    assert_eq!(
        resolved
            .harness
            .env
            .get("ANTHROPIC_API_KEY")
            .map(String::as_str),
        Some("")
    );

    // Switching harness to Antigravity routes through `agy acp`.
    let mut agy_provider = provider;
    agy_provider.harness = HarnessKind::Antigravity;
    agy_provider.api_protocol = ApiProtocol::Google;
    let resolved_agy = resolve_provider_harness(&agy_provider, &FakeCommands::new(&["agy"]), None)
        .expect("resolve agy harness");
    assert_eq!(resolved_agy.agent_id, Some("antigravity"));
    assert_eq!(resolved_agy.harness.command, "agy");
    assert_eq!(resolved_agy.harness.args, ["acp"]);
    assert_eq!(
        resolved_agy
            .harness
            .env
            .get("ANTIGRAVITY_API_BASE_URL")
            .map(String::as_str),
        Some("https://proxy.example.com")
    );
}

#[test]
fn rejects_invalid_base_urls_and_duplicate_ids() {
    let bad_scheme: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "bad-url",
            "display_name": "Bad",
            "base_url": "file:///etc/passwd"
        }"#,
    )
    .expect("deserialize");
    assert!(matches!(
        bad_scheme.validate(),
        Err(ProviderError::InvalidBaseUrl { .. })
    ));

    let payload: ProvidersSyncPayload = serde_json::from_str(
        r#"[
            { "id": "dup", "display_name": "One" },
            { "id": "dup", "display_name": "Two" }
        ]"#,
    )
    .expect("deserialize payload");
    assert!(matches!(
        merge_and_validate_providers(None, &[], payload),
        Err(ProviderError::DuplicateId { .. })
    ));
}

#[test]
fn merge_preserves_existing_api_key_unless_replaced_or_cleared() {
    let existing: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "claude-proxy",
            "display_name": "Old Name",
            "base_url": "https://proxy.example.com",
            "api_key": "existing-secret-key"
        }"#,
    )
    .expect("existing");

    // Updating metadata without sending api_key keeps the stored key.
    let update: ProvidersSyncPayload = serde_json::from_str(
        r#"{
            "active_provider": "claude-proxy",
            "providers": [
                {
                    "id": "claude-proxy",
                    "display_name": "New Name",
                    "base_url": "https://proxy.example.com"
                }
            ]
        }"#,
    )
    .expect("update payload");
    let (active, merged) =
        merge_and_validate_providers(None, std::slice::from_ref(&existing), update).expect("merge");
    assert_eq!(active.as_deref(), Some("claude-proxy"));
    assert_eq!(merged[0].display_name, "New Name");
    assert_eq!(
        merged[0].api_key.as_ref().map(SecretApiKey::as_str),
        Some("existing-secret-key")
    );

    // Passing clear_api_key removes it.
    let clear: ProvidersSyncPayload = serde_json::from_str(
        r#"{
            "providers": [
                {
                    "id": "claude-proxy",
                    "display_name": "New Name",
                    "clear_api_key": true
                }
            ]
        }"#,
    )
    .expect("clear payload");
    let (_, cleared) = merge_and_validate_providers(None, &[existing], clear).expect("clear");
    assert!(cleared[0].api_key.is_none());
}

#[test]
fn model_discovery_urls_never_double_v1() {
    assert_eq!(
        model_discovery_urls("https://api.openai.com/v1/", ApiProtocol::OpenAiCompatible),
        ["https://api.openai.com/v1/models"]
    );
    assert_eq!(
        model_discovery_urls("https://api.anthropic.com", ApiProtocol::Anthropic),
        [
            "https://api.anthropic.com/models",
            "https://api.anthropic.com/v1/models",
        ]
    );
    assert_eq!(
        model_discovery_urls(
            "https://generativelanguage.googleapis.com/v1beta",
            ApiProtocol::Google
        ),
        ["https://generativelanguage.googleapis.com/v1beta/models"]
    );
}

#[tokio::test]
async fn discover_models_probes_anthropic_and_openai_endpoints() {
    let server = MockServer::start().await;

    // Anthropic: /models returns 404, /v1/models succeeds with x-api-key + anthropic-version.
    Mock::given(method("GET"))
        .and(path("/anthropic/models"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/anthropic/v1/models"))
        .and(header("x-api-key", "ant-secret"))
        .and(header("anthropic-version", ANTHROPIC_VERSION))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [
                { "id": "claude-sonnet-4-5", "display_name": "Claude Sonnet 4.5" },
                { "id": "claude-opus-4-1", "display_name": "Claude Opus 4.1" }
            ]
        })))
        .mount(&server)
        .await;

    let anthropic = discover_models(
        &format!("{}/anthropic", server.uri()),
        Some("ant-secret"),
        ApiProtocol::Anthropic,
    )
    .await
    .expect("discover anthropic models");
    assert_eq!(
        anthropic
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["claude-sonnet-4-5", "claude-opus-4-1"]
    );

    // OpenAI-compatible with /v1 already present: must NOT double /v1, uses Bearer auth.
    Mock::given(method("GET"))
        .and(path("/openai/v1/models"))
        .and(header("authorization", "Bearer oa-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "models": [
                { "name": "models/gpt-5" },
                "o3-mini"
            ]
        })))
        .mount(&server)
        .await;

    let openai = discover_models(
        &format!("{}/openai/v1", server.uri()),
        Some("oa-secret"),
        ApiProtocol::OpenAiCompatible,
    )
    .await
    .expect("discover openai models");
    assert_eq!(
        openai
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["gpt-5", "o3-mini"]
    );
}

#[tokio::test]
async fn discover_models_stops_immediately_on_unauthorized() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/models"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"data": []})))
        .expect(0)
        .mount(&server)
        .await;

    let err = discover_models(&server.uri(), Some("bad-key"), ApiProtocol::Anthropic)
        .await
        .expect_err("401 must fail immediately");
    assert!(matches!(
        err,
        ProviderError::Unauthorized { status: 401, .. }
    ));
}

#[test]
fn resolve_provider_harness_supports_acp_registry_and_custom_acp() {
    let tools = tempfile::tempdir().expect("temp tools dir");

    // Uninstalled ACP Registry agent fails with actionable error.
    let reg_provider: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "amp-custom",
            "display_name": "Amp Custom",
            "harness": { "kind": "acp-registry", "agent_id": "amp-acp" },
            "base_url": "http://localhost:4000/v1",
            "api_key": "sk-amp"
        }"#,
    )
    .expect("registry provider");
    assert!(matches!(
        resolve_provider_harness(&reg_provider, &FakeCommands::new(&[]), Some(tools.path())),
        Err(ProviderError::RegistryAgentNotInstalled { .. })
    ));

    // Once installed under tools_root, it resolves command, args, and merges env.
    let install_dir = tools.path().join("amp-acp").join("0.13.0");
    std::fs::create_dir_all(&install_dir).expect("mkdir install");
    let bin = install_dir.join("amp-acp");
    std::fs::write(&bin, "#!/bin/sh\n").expect("write bin");
    std::fs::write(
        install_dir.join(".macrod-installed.json"),
        serde_json::json!({
            "id": "amp-acp",
            "version": "0.13.0",
            "command": bin.to_string_lossy(),
            "args": ["--stdio"],
            "env": { "AMP_MODE": "acp" },
            "install_dir": install_dir.to_string_lossy()
        })
        .to_string(),
    )
    .expect("write manifest");

    let resolved_reg =
        resolve_provider_harness(&reg_provider, &FakeCommands::new(&[]), Some(tools.path()))
            .expect("resolve installed registry harness");
    assert_eq!(resolved_reg.harness.command, bin.to_string_lossy());
    assert_eq!(resolved_reg.harness.args, ["--stdio"]);
    assert_eq!(
        resolved_reg.harness.env.get("AMP_MODE").map(String::as_str),
        Some("acp")
    );
    assert_eq!(
        resolved_reg
            .harness
            .env
            .get("OPENAI_BASE_URL")
            .map(String::as_str),
        Some("http://localhost:4000/v1")
    );
    assert_eq!(
        resolved_reg
            .harness
            .env
            .get("OPENAI_API_KEY")
            .map(String::as_str),
        Some("sk-amp")
    );

    // Custom ACP harness resolves command + args + env.
    let custom_provider: ProviderInstanceConfig = serde_json::from_str(
        r#"{
            "id": "my-custom",
            "display_name": "My ACP",
            "harness": { "kind": "custom-acp", "command": "/opt/my-acp", "args": ["serve"] },
            "api_protocol": "anthropic",
            "base_url": "https://custom.example.com",
            "api_key": "tok-custom"
        }"#,
    )
    .expect("custom provider");
    let resolved_custom = resolve_provider_harness(&custom_provider, &FakeCommands::new(&[]), None)
        .expect("resolve custom acp");
    assert_eq!(resolved_custom.harness.command, "/opt/my-acp");
    assert_eq!(resolved_custom.harness.args, ["serve"]);
    assert_eq!(
        resolved_custom
            .harness
            .env
            .get("ANTHROPIC_BASE_URL")
            .map(String::as_str),
        Some("https://custom.example.com")
    );
}
