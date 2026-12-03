use crate::model::anthropic_prompt_layout::AnthropicPromptLayout;
use crate::model::router::*;
use crate::model::types::Model;
use crate::model::{PredefinedModel, ReasoningEffort};
use rig_core::providers::{anthropic, gemini, openai};

fn test_router() -> ModelRouter {
    let anthropic = anthropic::Client::builder()
        .api_key("test-anthropic-key")
        .http_client(AnthropicPromptLayout::default())
        .build()
        .unwrap();
    let openai = openai::Client::builder()
        .api_key("test-openai-key")
        .build()
        .unwrap();
    let compatible = openai::CompletionsClient::builder()
        .api_key("test-compatible-key")
        .base_url("http://localhost:11434/v1")
        .build()
        .unwrap();

    ModelRouter::new(anthropic, openai).with_openai_client("local", compatible)
}

#[test]
fn openai_provider_routes_to_responses() {
    let router = test_router();

    assert!(matches!(
        router.route("openai/gpt-5.5").unwrap(),
        RoutedModel::OpenAiResponses(_)
    ));
}

#[test]
fn unroutable_ids_fall_back_to_the_smart_model() {
    let router = test_router();

    // Ids stored before dynamic model routing (bare api names, semantic tier
    // names) and ids naming an unregistered provider are all unroutable. Each
    // must fail to route, then fall back to the known Smart model — and the
    // fallback must put the *bare* api id on the wire: a provider-qualified
    // `anthropic/...` string 404s on the Anthropic API.
    let unroutable = [
        "claude-opus-4-6", // bare api id of a retired model
        "claude-opus-4-8", // bare api id of a current model
        "smart",           // semantic tier name
        "",                // empty
        "unregistered-provider/some-model",
    ];

    let smart = Model::from(PredefinedModel::Smart);
    for id in unroutable {
        assert!(router.route(id).is_err(), "`{id}` should not route");

        let Ok(RoutedModel::Anthropic(fallback)) = router.route_or_default(id) else {
            panic!("`{id}` fallback should be native Anthropic");
        };
        let wire_id = fallback.completion().model;
        assert_eq!(
            wire_id,
            smart.name(),
            "`{id}` must fall back to the Smart model's bare api id, got `{wire_id}`"
        );
    }
}

#[test]
fn registered_openai_compatible_provider_routes_to_chat_completions() {
    let router = test_router();

    assert!(matches!(
        router.route("local/llama-3.3-70b").unwrap(),
        RoutedModel::OpenAiChatCompletions(_)
    ));
}

#[test]
fn fireworks_provider_routes_to_chat_completions() {
    let router = test_router().with_openai_client(
        "fireworks",
        openai::CompletionsClient::builder()
            .api_key("test-fireworks-key")
            .base_url("https://api.fireworks.ai/inference/v1")
            .build()
            .unwrap(),
    );

    let routed = router.route("fireworks/kimi-k3").unwrap();
    assert!(matches!(routed, RoutedModel::OpenAiChatCompletions(_)));
    assert_eq!(routed.provider(), "fireworks");
    assert_eq!(routed.model_name(), "kimi-k3");
}

#[test]
fn google_provider_routes_to_native_gemini() {
    let router = test_router().with_gemini_client(
        gemini::Client::builder()
            .api_key("test-google-key")
            .build()
            .unwrap(),
    );

    let routed = router.route("google/gemini-3.8-flash").unwrap();
    assert!(matches!(routed, RoutedModel::Gemini(_)));
    assert_eq!(routed.provider(), "google");
    assert_eq!(routed.model_name(), "gemini-3.8-flash");
}

#[test]
fn google_provider_without_a_client_is_unroutable() {
    assert!(test_router().route("google/gemini-3.8-flash").is_err());
}

#[test]
fn gemini_4_frontier_never_falls_back_to_the_shared_clients() {
    let shared = gemini::Client::builder()
        .api_key("fixture-shared")
        .build()
        .unwrap();
    let router = test_router().with_gemini_client(shared);
    for id in [crate::GEMINI_4_NEON, crate::GEMINI_4_CARBON] {
        assert!(matches!(
            router.route_or_default(id),
            Err(crate::AgentError::UnknownModel(_))
        ));
    }
    assert!(router.route("google/ignored/../gemini-4-neon").is_err());
    assert!(router.route("google/gemini-4-%6eeon").is_err());
    let frontier = gemini::Client::builder()
        .api_key("fixture-frontier")
        .build()
        .unwrap();
    let neon_only = router
        .clone()
        .with_gemini_4_client(frontier.clone(), &[crate::GEMINI_4_NEON]);
    assert!(neon_only.route_or_default(crate::GEMINI_4_NEON).is_ok());
    assert!(neon_only.route_or_default(crate::GEMINI_4_CARBON).is_err());
    let router =
        router.with_gemini_4_client(frontier, &[crate::GEMINI_4_NEON, crate::GEMINI_4_CARBON]);
    for (id, slug) in [
        (crate::GEMINI_4_NEON, "gemini-4-neon"),
        (crate::GEMINI_4_CARBON, "gemini-4-carbon"),
        ("google/gemini-4-hydrogen", "gemini-4-hydrogen"),
        ("google/gemini-3.8-flash", "gemini-3.8-flash"),
    ] {
        let routed = router.route_or_default(id).unwrap();
        assert!(matches!(routed, RoutedModel::Gemini(_)));
        assert_eq!(routed.model_name(), slug);
    }
}

#[test]
fn selected_effort_is_mapped_to_each_provider_request_shape() {
    let router = test_router();

    let RoutedModel::Anthropic(anthropic) = router.route("anthropic/claude-sonnet-5-5").unwrap()
    else {
        panic!("sonnet should use the native Anthropic client");
    };
    let params = anthropic
        .thinking_params(Some(ReasoningEffort::Low))
        .expect("sonnet supports thinking and effort");
    assert_eq!(params["thinking"]["type"], "adaptive");
    assert_eq!(params["output_config"]["effort"], "low");

    let RoutedModel::OpenAiResponses(openai) = router.route("openai/gpt-5.5").unwrap() else {
        panic!("GPT-5.5 should use OpenAI Responses");
    };
    let params = openai
        .thinking_params(Some(ReasoningEffort::Medium))
        .expect("GPT-5.5 supports reasoning effort");
    assert_eq!(params["reasoning"]["effort"], "medium");
}

#[test]
fn unsupported_anthropic_models_do_not_receive_effort() {
    let router = test_router();
    let RoutedModel::Anthropic(haiku) = router.route("anthropic/claude-haiku-4-5").unwrap() else {
        panic!("haiku should use the native Anthropic client");
    };

    let params = haiku
        .thinking_params(Some(ReasoningEffort::Low))
        .expect("haiku retains its thinking configuration");
    assert!(params.get("output_config").is_none());
}

#[test]
fn native_effort_profiles_preserve_defaults_and_provider_boundaries() {
    let router = test_router();
    let RoutedModel::OpenAiResponses(mini) = router.route("openai/gpt-5-mini").unwrap() else {
        panic!("Responses");
    };
    assert_eq!(
        mini.thinking_params(Some(ReasoningEffort::Default))
            .unwrap()["reasoning"]["effort"],
        "low"
    );
    assert_eq!(
        mini.thinking_params(Some(ReasoningEffort::Minimal))
            .unwrap()["reasoning"]["effort"],
        "minimal"
    );
    assert!(ReasoningEffort::supported("compatible/gpt-5-mini").is_empty());
    assert!(ReasoningEffort::supported("anthropic/claude-haiku-4-5").is_empty());
    // Retired Anthropic ids are no longer offered, so they advertise no effort.
    assert!(ReasoningEffort::supported("anthropic/claude-sonnet-5").is_empty());
    assert!(ReasoningEffort::supported("anthropic/claude-opus-5").is_empty());
    assert!(ReasoningEffort::supported("openai/unknown").is_empty());
    for model in [
        "anthropic/claude-sonnet-5-5",
        "anthropic/claude-opus-5-5",
        "openai/gpt-5.5",
        "openai/gpt-5-mini",
        "openai/gpt-6.2-sol",
        "openai/gpt-6-luna",
        "anthropic/claude-haiku-5-5",
        "openai/gpt-6-astra",
    ] {
        assert!(!ReasoningEffort::supported(model).is_empty(), "{model}");
        for effort in ReasoningEffort::supported(model) {
            let params = match router.route(model).unwrap() {
                RoutedModel::Anthropic(model) => model.thinking_params(Some(*effort)).unwrap(),
                RoutedModel::OpenAiResponses(model) => {
                    model.thinking_params(Some(*effort)).unwrap()
                }
                _ => panic!("native model"),
            };
            if *effort != ReasoningEffort::Default {
                let actual = if model.starts_with("anthropic/") {
                    &params["output_config"]["effort"]
                } else {
                    &params["reasoning"]["effort"]
                };
                assert_eq!(actual, effort.as_str(), "{model}");
            } else if model.starts_with("anthropic/") {
                assert!(params.get("output_config").is_none());
            }
        }
    }
}

#[test]
fn brief_structured_answers_lower_only_gemini_thinking() {
    use crate::structured_output::CompletionThinking;
    let gemini = gemini::Client::builder()
        .api_key("test-gemini-key")
        .build()
        .unwrap();
    let router = test_router().with_gemini_client(gemini);
    let params = |model: &str, thinking: CompletionThinking| {
        thinking.params_for(&router.route_or_default(model).unwrap())
    };
    assert_eq!(
        params("google/gemini-3.8-flash", CompletionThinking::Low),
        Some(serde_json::json!({
            "generationConfig": { "thinkingConfig": { "thinkingLevel": "low" } }
        }))
    );
    assert_eq!(
        params("google/gemini-3.8-flash", CompletionThinking::Default),
        None
    );
    assert_eq!(
        params("anthropic/claude-sonnet-5-5", CompletionThinking::Low),
        None
    );
}

#[test]
fn haiku_5_5_thinks_adaptively_and_takes_effort() {
    let router = test_router();
    let RoutedModel::Anthropic(haiku) = router.route("anthropic/claude-haiku-5-5").unwrap() else {
        panic!("haiku should use the native Anthropic client");
    };
    let params = haiku
        .thinking_params(Some(ReasoningEffort::Low))
        .expect("Haiku 5.5 supports thinking and effort");
    assert_eq!(params["thinking"]["type"], "adaptive");
    assert!(params["thinking"].get("budget_tokens").is_none());
    assert_eq!(params["output_config"]["effort"], "low");
}

#[test]
fn luna_defaults_to_low_effort_like_the_mini_it_replaces() {
    let router = test_router();
    let RoutedModel::OpenAiResponses(luna) = router.route("openai/gpt-6-luna").unwrap() else {
        panic!("GPT-6 Luna should use OpenAI Responses");
    };
    assert_eq!(
        luna.thinking_params(Some(ReasoningEffort::Default))
            .unwrap()["reasoning"]["effort"],
        "low"
    );
    assert_eq!(
        luna.thinking_params(Some(ReasoningEffort::None)).unwrap()["reasoning"]["effort"],
        "none"
    );
    let RoutedModel::OpenAiResponses(sol) = router.route("openai/gpt-6.2-sol").unwrap() else {
        panic!("GPT-6.2 Sol should use OpenAI Responses");
    };
    // GPT-6.2 Sol rejects `none`, so it is never sent.
    assert_eq!(
        sol.thinking_params(Some(ReasoningEffort::None)).unwrap()["reasoning"]["effort"],
        "high"
    );
}

#[test]
fn custom_provider_supports_all_four_wire_protocols_standalone() {
    let cases = [
        (
            "my-claude",
            CustomProviderProtocol::Anthropic,
            "https://anthropic-proxy.example.com/v1",
            "my-claude/claude-sonnet-4-5",
            "anthropic",
        ),
        (
            "openrouter",
            CustomProviderProtocol::OpenAiCompatible,
            "https://openrouter.ai/api/v1/chat/completions",
            "openrouter/deepseek/deepseek-r1",
            "chat_completions",
        ),
        (
            "azure-oai",
            CustomProviderProtocol::OpenAiResponses,
            "https://oai-proxy.example.com/v1/responses",
            "azure-oai/gpt-5-mini",
            "responses",
        ),
        (
            "vertex-bridge",
            CustomProviderProtocol::Google,
            "https://gemini-proxy.example.com/v1beta",
            "vertex-bridge/gemini-2.5-pro",
            "gemini",
        ),
    ];

    for (slug, protocol, base_url, model_id, expected_kind) in cases {
        let router = ModelRouter::from_custom_provider(CustomProviderEndpoint {
            provider: slug.to_owned(),
            protocol,
            base_url: base_url.to_owned(),
            api_key: zeroize::Zeroizing::new("sk-custom-secret-1234".to_owned()),
            allow_private_hosts: false,
        })
        .unwrap();

        let routed = router.route(model_id).unwrap();
        assert_eq!(routed.provider(), slug);
        match (expected_kind, &routed) {
            ("anthropic", RoutedModel::Anthropic(_)) => {}
            ("chat_completions", RoutedModel::OpenAiChatCompletions(_)) => {}
            ("responses", RoutedModel::OpenAiResponses(_)) => {}
            ("gemini", RoutedModel::Gemini(_)) => {}
            _ => panic!("unexpected routed arm for {model_id}"),
        }

        // Standalone custom routers have no built-in Anthropic client, so
        // unknown models fail rather than falling back silently.
        assert!(router.route_or_default("other-provider/model-x").is_err());
    }
}

#[test]
fn custom_provider_allows_empty_api_key_and_overrides_builtin_slugs() {
    // Local OpenAI-compatible server with no API key requires explicit
    // `allow_private_hosts = true`.
    assert!(
        ModelRouter::from_custom_provider(CustomProviderEndpoint {
            provider: "ollama".to_owned(),
            protocol: CustomProviderProtocol::OpenAiCompatible,
            base_url: "http://127.0.0.1:11434/v1".to_owned(),
            api_key: zeroize::Zeroizing::new(String::new()),
            allow_private_hosts: false,
        })
        .is_err()
    );
    let local_router = ModelRouter::from_custom_provider(CustomProviderEndpoint {
        provider: "ollama".to_owned(),
        protocol: CustomProviderProtocol::OpenAiCompatible,
        base_url: "http://127.0.0.1:11434/v1".to_owned(),
        api_key: zeroize::Zeroizing::new(String::new()),
        allow_private_hosts: true,
    })
    .unwrap();
    let routed = local_router.route("ollama/qwen2.5-coder:32b").unwrap();
    assert!(matches!(routed, RoutedModel::OpenAiChatCompletions(_)));
    assert_eq!(routed.model_name(), "qwen2.5-coder:32b");

    // Registering a custom provider under `anthropic` takes precedence over the
    // built-in client on a router built with multiple custom providers.
    let multi = ModelRouter::empty()
        .with_custom_provider(CustomProviderEndpoint {
            provider: "anthropic".to_owned(),
            protocol: CustomProviderProtocol::Anthropic,
            base_url: "https://custom-claude.example.com".to_owned(),
            api_key: zeroize::Zeroizing::new("sk-ant-custom".to_owned()),
            allow_private_hosts: false,
        })
        .unwrap()
        .with_custom_provider(CustomProviderEndpoint {
            provider: "google-custom".to_owned(),
            protocol: CustomProviderProtocol::Google,
            base_url: "https://custom-gemini.example.com".to_owned(),
            api_key: zeroize::Zeroizing::new("gk-custom".to_owned()),
            allow_private_hosts: false,
        })
        .unwrap();

    assert!(matches!(
        multi.route("anthropic/claude-opus-4-6").unwrap(),
        RoutedModel::Anthropic(_)
    ));
    assert!(matches!(
        multi.route("google-custom/gemini-2.5-flash").unwrap(),
        RoutedModel::Gemini(_)
    ));
    // Path-escape model names on custom Gemini endpoints are still rejected.
    assert!(multi.route("google-custom/../evil").is_err());
}

#[test]
fn custom_provider_endpoint_debug_redacts_api_key_and_agent_loop_validates_route() {
    let endpoint = CustomProviderEndpoint {
        provider: "gateway".to_owned(),
        protocol: CustomProviderProtocol::Anthropic,
        base_url: "https://gateway.example.com".to_owned(),
        api_key: zeroize::Zeroizing::new("sk-super-secret-do-not-log".to_owned()),
        allow_private_hosts: false,
    };
    let debug = format!("{endpoint:?}");
    assert!(!debug.contains("sk-super-secret-do-not-log"));
    assert!(debug.contains("[REDACTED]"));

    let recorder = std::sync::Arc::new(ai_usage::NoOpUsageRecorder);
    let ok_loop = crate::AgentLoop::new(recorder.clone())
        .with_model("gateway/claude-sonnet-4-5")
        .with_custom_provider(endpoint.clone());
    assert!(ok_loop.is_ok());

    let wrong_model = crate::AgentLoop::new(recorder)
        .with_model("different/claude-sonnet-4-5")
        .with_custom_provider(endpoint);
    assert!(wrong_model.is_err());

    // Public probe for server-wide env router compiles and executes cleanly.
    let _ = ModelRouter::has_shared_env_router();
}

#[test]
fn custom_provider_blocks_ssrf_targets_and_url_smuggling_by_default() {
    let blocked_urls = [
        "http://127.0.0.1:8080/v1",
        "http://169.254.169.254/latest/meta-data",
        "http://10.0.0.1/v1",
        "http://172.16.0.1/v1",
        "http://192.168.1.1/v1",
        "http://[::1]:8080/v1",
        "http://[::ffff:127.0.0.1]/v1",
        "http://[::127.0.0.1]/v1",
        "http://[64:ff9b::127.0.0.1]/v1",
        "http://[64:ff9b:1::127.0.0.1]/v1",
        "http://[2002:7f00:0001::1]/v1",
        "http://localhost:11434/v1",
        "http://sub.localhost/v1",
        "http://printer.local/v1",
        "http://metadata.google.internal/computeMetadata/v1",
        "https://user:pass@api.example.com/v1",
        "https://api.example.com/v1?key=abc",
        "https://api.example.com/v1#frag",
    ];
    for url in blocked_urls {
        let err = ModelRouter::from_custom_provider(CustomProviderEndpoint {
            provider: "custom".to_owned(),
            protocol: CustomProviderProtocol::OpenAiCompatible,
            base_url: url.to_owned(),
            api_key: zeroize::Zeroizing::new("sk-test".to_owned()),
            allow_private_hosts: false,
        });
        assert!(err.is_err(), "expected SSRF/URL rejection for {url}");
    }
}

#[tokio::test]
async fn custom_gemini_sends_api_key_in_header_not_query_string() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let raw_req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let body = r#"{"candidates":[{"content":{"parts":[{"text":"hi"}],"role":"model"},"finishReason":"STOP"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        raw_req
    });

    let router = ModelRouter::from_custom_provider(CustomProviderEndpoint {
        provider: "my-gemini".to_owned(),
        protocol: CustomProviderProtocol::Google,
        base_url: format!("http://{addr}/v1beta"),
        api_key: zeroize::Zeroizing::new("gk-secret-header-only".to_owned()),
        allow_private_hosts: true,
    })
    .unwrap();

    let recorder = ai_usage::NoOpUsageRecorder;
    let user = macro_user_id::user_id::MacroUserIdStr::parse_from_str("macro|test@example.com")
        .unwrap()
        .to_owned();
    let usage = ai_usage::UsageContext::new(ai_usage::AiFeature::Chat, user);
    let _ = crate::complete_with_router(
        "my-gemini/gemini-2.5-pro",
        "Say hi",
        "hello",
        Some(&router),
        &recorder,
        usage,
    )
    .await;

    let raw_req = server.await.unwrap();
    let request_line = raw_req.lines().next().unwrap_or_default();
    assert!(
        !request_line.contains("key="),
        "API key must not appear in request URL: {request_line}"
    );
    assert!(
        !request_line.contains("gk-secret-header-only"),
        "API key must not appear in request line: {request_line}"
    );
    let lower = raw_req.to_ascii_lowercase();
    assert!(
        lower.contains("x-goog-api-key: gk-secret-header-only"),
        "expected x-goog-api-key header in request:\n{raw_req}"
    );
}
