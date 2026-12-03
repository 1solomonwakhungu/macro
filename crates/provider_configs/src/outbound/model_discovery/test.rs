use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

#[test]
fn ssrf_ip_classifier_blocks_private_loopback_metadata_and_allows_public_ips() {
    let blocked = [
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
        IpAddr::V6("::ffff:169.254.169.254".parse().unwrap()),
        IpAddr::V6("::127.0.0.1".parse().unwrap()),
        IpAddr::V6("::169.254.169.254".parse().unwrap()),
        IpAddr::V6("64:ff9b::127.0.0.1".parse().unwrap()),
        IpAddr::V6("64:ff9b:1::127.0.0.1".parse().unwrap()),
        IpAddr::V6("2002:7f00:0001::1".parse().unwrap()),
    ];
    for ip in blocked {
        assert!(is_disallowed_ip(ip), "{ip} must be blocked");
    }

    let allowed = [
        IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
        IpAddr::V6("2606:4700:4700::1111".parse().unwrap()),
    ];
    for ip in allowed {
        assert!(!is_disallowed_ip(ip), "{ip} must be allowed");
    }
}

#[test]
fn discovery_url_normalization_avoids_duplicate_version_segments() {
    assert_eq!(
        model_discovery_urls("https://api.example.com/v1", ApiProtocol::OpenAiCompatible),
        vec!["https://api.example.com/v1/models"]
    );
    assert_eq!(
        model_discovery_urls("https://api.example.com/", ApiProtocol::Anthropic),
        vec![
            "https://api.example.com/v1/models",
            "https://api.example.com/models"
        ]
    );
    assert_eq!(
        model_discovery_urls(
            "https://generativelanguage.googleapis.com/v1beta",
            ApiProtocol::Google
        ),
        vec!["https://generativelanguage.googleapis.com/v1beta/models"]
    );
}

#[tokio::test]
async fn ssrf_protection_blocks_loopback_and_metadata_targets_by_default() {
    let discovery = HttpModelDiscovery::new(false).unwrap();
    for url in [
        "http://127.0.0.1:8080",
        "http://169.254.169.254/latest/meta-data",
        "http://localhost:11434/v1",
        "http://[::1]:8080",
        "http://10.0.0.5/v1",
        "http://printer.local/v1",
        "http://metadata.google.internal/computeMetadata/v1",
    ] {
        let err = discovery
            .discover_models(url, ApiProtocol::OpenAiCompatible, None)
            .await
            .unwrap_err();
        assert!(
            matches!(err, ProviderConfigError::DiscoveryBlocked(_)),
            "expected DiscoveryBlocked for {url}, got {err:?}"
        );
    }
}

#[tokio::test]
async fn discovers_models_with_protocol_specific_headers_and_blocks_redirects() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("x-api-key", "ant-key"))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [
                { "id": "claude-sonnet-4-5", "display_name": "Claude Sonnet 4.5" }
            ]
        })))
        .mount(&server)
        .await;

    let discovery = HttpModelDiscovery::new(true).unwrap();
    let anthropic = discovery
        .discover_models(&server.uri(), ApiProtocol::Anthropic, Some("ant-key"))
        .await
        .unwrap();
    assert_eq!(anthropic.models.len(), 1);
    assert_eq!(anthropic.models[0].id, "claude-sonnet-4-5");
    assert_eq!(
        anthropic.models[0].display_name.as_deref(),
        Some("Claude Sonnet 4.5")
    );

    // Google strips leading `models/` prefix and sends `x-goog-api-key`.
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(header("x-goog-api-key", "goog-key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "models": [
                { "name": "models/gemini-2.5-pro", "displayName": "Gemini 2.5 Pro" }
            ]
        })))
        .mount(&server)
        .await;

    let google = discovery
        .discover_models(&server.uri(), ApiProtocol::Google, Some("goog-key"))
        .await
        .unwrap();
    assert_eq!(google.models[0].id, "gemini-2.5-pro");

    // Redirect responses are rejected.
    let redirect_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "http://169.254.169.254/"),
        )
        .mount(&redirect_server)
        .await;

    let redirect_err = discovery
        .discover_models(
            &redirect_server.uri(),
            ApiProtocol::OpenAiCompatible,
            Some("tok"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        redirect_err,
        ProviderConfigError::DiscoveryBlocked(_)
    ));

    // Oversized body fails cleanly.
    let large_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(512)))
        .mount(&large_server)
        .await;

    let capped = HttpModelDiscovery::new(true)
        .unwrap()
        .with_max_body_bytes(128);
    let err = capped
        .discover_models(&large_server.uri(), ApiProtocol::OpenAiCompatible, None)
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderConfigError::DiscoveryFailed(_)));
}
