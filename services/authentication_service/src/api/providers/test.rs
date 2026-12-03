use std::sync::Arc;
use std::time::Duration;

use axum::{
    Router,
    body::Body,
    extract::FromRef,
    http::{Method, Request, StatusCode, header},
};
use http_body_util::BodyExt as _;
use macro_auth::{
    macro_api_token::{EncodeMacroApiTokenArgs, encode_macro_api_token},
    middleware::decode_jwt::JwtValidationArgs,
};
use macro_authorization::{
    InternalAuthConfig, MacroAuthJwtValidator, MacroAuthorizationState,
    PgUserApiKeyAuthorizationRepo, PgUserApiKeyAuthorizer,
};
use macro_db_migrator::MACRO_DB_MIGRATIONS;
use provider_configs::{
    domain::{
        AcpRegistryCatalogResponse, DiscoveredModelsResponse, HarnessKind, ListProvidersResponse,
        ProviderConfigService, ProviderConfigServiceImpl, ProviderInstanceView,
    },
    outbound::{
        CachedAcpRegistryClient, HttpModelDiscovery, LocalProviderSecretCipher,
        PgProviderConfigRepo,
    },
};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{header as match_header, method, path},
};

use super::routes;
use crate::api::{context::AuthorizationService, mount_at_root_and_prefix};

const PRIVATE_PEM: &str = include_str!(
    "../../../../../tooling/xtask/crates/xtask_local/src/local/identity/macro-api-token.local.private.pem"
);
const PUBLIC_PEM: &str = include_str!(
    "../../../../../tooling/xtask/crates/xtask_local/src/local/identity/macro-api-token.local.public.pem"
);

#[derive(Clone)]
struct TestState {
    provider_configs: Arc<dyn ProviderConfigService>,
    authorization: MacroAuthorizationState<AuthorizationService>,
}

impl FromRef<TestState> for Arc<dyn ProviderConfigService> {
    fn from_ref(state: &TestState) -> Self {
        Arc::clone(&state.provider_configs)
    }
}

impl FromRef<TestState> for MacroAuthorizationState<AuthorizationService> {
    fn from_ref(state: &TestState) -> Self {
        state.authorization.clone()
    }
}

fn bearer_for(user_id: &str) -> String {
    encode_macro_api_token(EncodeMacroApiTokenArgs {
        fusionauth_id: "fixture".into(),
        macro_user_id: user_id.into(),
        organization_id: None,
        issuer: "fixture".into(),
        private_key: PRIVATE_PEM.into(),
        expiry_seconds: 300,
        agent_id: None,
        agent_via: None,
        agent_correlation_id: None,
        agent_session_id: None,
        routine_id: None,
        agent_scope: None,
    })
    .unwrap()
}

async fn insert_user(pool: &PgPool, user_id: &str, email: &str) {
    let macro_user_id = Uuid::now_v7();
    let stripe_id = format!("stripe_{macro_user_id}");
    sqlx::query(
        r#"
        WITH new_macro_user AS (
            INSERT INTO macro_user (id, username, email, stripe_customer_id)
            VALUES ($1, $2, $2, $3)
            RETURNING id
        )
        INSERT INTO "User" ("id", "email", "macro_user_id")
        SELECT $4, $2, new_macro_user.id FROM new_macro_user
        "#,
    )
    .bind(macro_user_id)
    .bind(email)
    .bind(stripe_id)
    .bind(user_id)
    .execute(pool)
    .await
    .unwrap();
}

fn build_app(pool: PgPool, registry_url: &str, allow_private_hosts: bool) -> Router {
    let cipher = LocalProviderSecretCipher::from_secret("local-test-passphrase-12345").unwrap();
    let discovery = HttpModelDiscovery::new(allow_private_hosts).unwrap();
    let registry =
        CachedAcpRegistryClient::with_url(registry_url, Duration::from_secs(60)).unwrap();
    let provider_configs: Arc<dyn ProviderConfigService> =
        Arc::new(ProviderConfigServiceImpl::new(
            PgProviderConfigRepo::new(pool.clone()),
            cipher,
            discovery,
            registry,
        ));
    let authorization = MacroAuthorizationState::new(Arc::new(AuthorizationService::new(
        MacroAuthJwtValidator::new(JwtValidationArgs::testing_macro_token(
            "fixture", PUBLIC_PEM,
        )),
        InternalAuthConfig {
            api_key: "test-internal-key".to_owned(),
            default_user_id: None,
        },
        macro_authorization::NoBotAuthorizer,
        PgUserApiKeyAuthorizer::new(PgUserApiKeyAuthorizationRepo::new(pool)),
    )));

    let nested = Router::new()
        .nest("/providers", routes::<TestState>())
        .with_state(TestState {
            provider_configs,
            authorization,
        });
    mount_at_root_and_prefix(nested)
}

async fn send_json(
    app: &Router,
    method: Method,
    uri: &str,
    bearer: Option<&str>,
    body: Option<serde_json::Value>,
) -> (StatusCode, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let req = if let Some(json) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(serde_json::to_vec(&json).unwrap()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    };

    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, bytes.to_vec())
}

#[sqlx::test(migrator = "MACRO_DB_MIGRATIONS")]
async fn full_provider_crud_harness_switch_discovery_registry_and_isolation(pool: PgPool) {
    let alice = "macro|alice-http-providers@example.com";
    let bob = "macro|bob-http-providers@example.com";
    insert_user(&pool, alice, "alice-http-providers@example.com").await;
    insert_user(&pool, bob, "bob-http-providers@example.com").await;

    let alice_token = bearer_for(alice);
    let bob_token = bearer_for(bob);

    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(match_header("x-api-key", "sk-ant-live-9876"))
        .and(match_header("anthropic-version", "2023-06-01"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "data": [
                { "id": "claude-sonnet-4-5", "display_name": "Claude Sonnet 4.5" }
            ]
        })))
        .mount(&mock_server)
        .await;
    Mock::given(method("GET"))
        .and(path("/registry.json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "version": "1.2.3",
            "agents": [
                {
                    "id": "antigravity-acp",
                    "name": "Antigravity CLI",
                    "version": "0.1.0",
                    "description": "Google Antigravity agent over ACP",
                    "distribution": { "npx": { "package": "@antigravity/acp" } }
                }
            ]
        })))
        .mount(&mock_server)
        .await;

    let app = build_app(pool, &format!("{}/registry.json", mock_server.uri()), true);

    // 1. Unauthenticated request is rejected.
    let (status, _) = send_json(&app, Method::GET, "/providers", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 2. GET works at both `/providers` and `/auth/providers` and returns 7 built-in harnesses.
    for uri in ["/providers", "/auth/providers"] {
        let (status, bytes) = send_json(&app, Method::GET, uri, Some(&alice_token), None).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        let listed: ListProvidersResponse = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(listed.built_in_harnesses.len(), 7);
        assert!(listed.instances.is_empty());
    }

    // 3. POST /providers creates a custom-provider defaulting to `claude-code`, never returning plaintext key.
    let (status, bytes) = send_json(
        &app,
        Method::POST,
        "/providers",
        Some(&alice_token),
        Some(serde_json::json!({
            "displayName": "My Custom Anthropic",
            "providerKind": "custom-provider",
            "apiProtocol": "anthropic",
            "baseUrl": mock_server.uri(),
            "apiKey": "sk-ant-live-9876",
            "defaultModelId": "claude-sonnet-4-5",
            "isDefaultForWorkspaceAi": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let raw_body = String::from_utf8_lossy(&bytes);
    assert!(!raw_body.contains("sk-ant-live-9876"));
    let created: ProviderInstanceView = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(created.slug, "my-custom-anthropic");
    assert_eq!(created.harness, HarnessKind::ClaudeCode);
    assert!(created.has_api_key);
    assert_eq!(created.api_key_hint.as_deref(), Some("••••9876"));

    // 4. Duplicate slug returns 409 Conflict.
    let (status, _) = send_json(
        &app,
        Method::POST,
        "/providers",
        Some(&alice_token),
        Some(serde_json::json!({
            "slug": "my-custom-anthropic",
            "displayName": "Duplicate",
            "providerKind": "custom-provider"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 5. POST /providers/{id}/discover-models uses the stored decrypted key!
    let (status, bytes) = send_json(
        &app,
        Method::POST,
        &format!("/providers/{}/discover-models", created.id),
        Some(&alice_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let discovered: DiscoveredModelsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(discovered.models.len(), 1);
    assert_eq!(discovered.models[0].id, "claude-sonnet-4-5");

    // 6. POST /providers/discover-models probes an unsaved endpoint cleanly.
    let (status, bytes) = send_json(
        &app,
        Method::POST,
        "/auth/providers/discover-models",
        Some(&alice_token),
        Some(serde_json::json!({
            "baseUrl": mock_server.uri(),
            "apiProtocol": "anthropic",
            "apiKey": "sk-ant-live-9876"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let unsaved: DiscoveredModelsResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(unsaved.models[0].id, "claude-sonnet-4-5");

    // 7. PATCH /providers/{id} switches harness freely to `antigravity`.
    let (status, bytes) = send_json(
        &app,
        Method::PATCH,
        &format!("/providers/{}", created.id),
        Some(&alice_token),
        Some(serde_json::json!({
            "harness": "antigravity"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let updated: ProviderInstanceView = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated.harness, HarnessKind::Antigravity);
    assert!(updated.has_api_key);

    // 8. Owner isolation: Bob cannot PATCH, discover, or DELETE Alice's provider.
    let (status, _) = send_json(
        &app,
        Method::PATCH,
        &format!("/providers/{}", created.id),
        Some(&bob_token),
        Some(serde_json::json!({ "displayName": "Stolen" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send_json(
        &app,
        Method::POST,
        &format!("/providers/{}/discover-models", created.id),
        Some(&bob_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/providers/{}", created.id),
        Some(&bob_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 9. GET /providers/acp-registry returns the cached ACP Registry catalog.
    let (status, bytes) = send_json(
        &app,
        Method::GET,
        "/providers/acp-registry",
        Some(&alice_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let registry: AcpRegistryCatalogResponse = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(registry.version, "1.2.3");
    assert_eq!(registry.agents[0].id, "antigravity-acp");

    // 10. DELETE /providers/{id} returns 204 No Content and removes the row.
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/providers/{}", created.id),
        Some(&alice_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send_json(
        &app,
        Method::DELETE,
        &format!("/providers/{}", created.id),
        Some(&alice_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "MACRO_DB_MIGRATIONS")]
async fn unsaved_discovery_returns_400_when_ssrf_blocks_loopback(pool: PgPool) {
    let user = "macro|ssrf-check@example.com";
    insert_user(&pool, user, "ssrf-check@example.com").await;
    let token = bearer_for(user);
    let app = build_app(pool, "http://127.0.0.1:1/unused", false);

    let (status, _) = send_json(
        &app,
        Method::POST,
        "/providers/discover-models",
        Some(&token),
        Some(serde_json::json!({
            "baseUrl": "http://169.254.169.254/latest/meta-data",
            "apiProtocol": "openai-compatible"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
