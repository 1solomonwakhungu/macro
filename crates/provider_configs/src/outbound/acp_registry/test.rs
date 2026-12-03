use std::time::Duration;

use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

#[tokio::test]
async fn fetches_and_caches_remote_acp_registry_index() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "version": "1.2.3",
            "agents": [
                {
                    "id": "antigravity-acp",
                    "name": "Antigravity",
                    "version": "0.5.0",
                    "description": "Antigravity agent",
                    "distribution": {
                        "binary": { "darwin-aarch64": {} }
                    }
                }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let client = CachedAcpRegistryClient::with_url(
        format!("{}/registry.json", server.uri()),
        Duration::from_secs(60),
    )
    .unwrap();

    let first = client.catalog().await;
    assert_eq!(first.version, "1.2.3");
    assert_eq!(first.agents.len(), 1);
    assert_eq!(first.agents[0].id, "antigravity-acp");
    assert_eq!(first.agents[0].distributions, vec!["binary"]);

    // Second call must hit the in-memory cache (mock expects exactly 1 request).
    let second = client.catalog().await;
    assert_eq!(second, first);
}

#[tokio::test]
async fn falls_back_to_curated_snapshot_when_remote_registry_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;

    let client = CachedAcpRegistryClient::with_url(
        format!("{}/registry.json", server.uri()),
        Duration::from_secs(60),
    )
    .unwrap();

    let catalog = client.catalog().await;
    assert_eq!(catalog.version, "fallback-v1");
    let ids: Vec<&str> = catalog.agents.iter().map(|a| a.id.as_str()).collect();
    for expected in [
        "antigravity-acp",
        "claude-acp",
        "codex-acp",
        "opencode",
        "pi-acp",
        "cursor",
        "gemini",
        "goose",
        "kiro",
    ] {
        assert!(ids.contains(&expected), "fallback missing {expected}");
    }
}
