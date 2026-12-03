use std::collections::BTreeMap;
use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use harness_id::HarnessId;
use http_body_util::BodyExt as _;
use macro_authorization::{
    CredentialOrigin, HARNESS_TOKEN_HEADER, HarnessAuthentication, HarnessAuthorizationOwner,
    HarnessAuthorizer, InternalAuthConfig, JwtValidator, MacroAuthorizationError,
    MacroAuthorizationServiceImpl, MacroAuthorizationState, MacroUserAuthentication,
    NoBotAuthorizer, NoUserApiKeyAuthorizer, ValidatedCredential, ValidatedIdentity,
};
use macro_user_id::cowlike::CowLike as _;
use macro_user_id::user_id::MacroUserIdStr;
use provider_configs::{
    domain::{
        AcpRegistryCatalog, AcpRegistryCatalogResponse, ApiProtocol, CreateProviderInstance,
        DiscoveredModelsResponse, HarnessKind, ModelDiscovery, ProviderConfigError,
        ProviderConfigRepo, ProviderConfigService, ProviderConfigServiceImpl, ProviderKind,
        StoredProviderInstance,
    },
    outbound::InMemoryProviderSecretCipher,
};
use rootcause::Report;
use tokio::sync::Mutex;
use tower::ServiceExt as _;
use uuid::Uuid;

use super::{RuntimeProvidersState, runtime_providers_router};

#[derive(Clone, Default)]
struct FakeJwtValidator;

impl JwtValidator for FakeJwtValidator {
    fn validate_credential(
        &self,
        jwt: &str,
    ) -> Result<ValidatedCredential, Report<MacroAuthorizationError>> {
        Ok(ValidatedCredential {
            origin: CredentialOrigin::Session,
            identity: ValidatedIdentity {
                agent_id: None,
                agent_via: None,
                routine_id: None,
                user_id: jwt.to_owned(),
                fusion_user_id: "fusion-user".to_owned(),
                organization_id: None,
                permissions: None,
            },
        })
    }
}

#[derive(Clone)]
struct SingleHarnessAuthorizer {
    token: String,
    owner_user_id: String,
}

impl HarnessAuthorizer for SingleHarnessAuthorizer {
    async fn authorize_harness(
        &self,
        harness_token: &str,
        _acting_user_claim: Option<String>,
    ) -> Result<HarnessAuthentication, Report<MacroAuthorizationError>> {
        if harness_token != self.token {
            return Err(Report::new(MacroAuthorizationError::InvalidCredentials));
        }
        let macro_user_id = MacroUserIdStr::parse_from_str(&self.owner_user_id)
            .expect("valid test user id")
            .into_owned();
        let user_id = macro_user_id.as_ref().to_owned();
        Ok(HarnessAuthentication {
            harness_id: HarnessId::TEST_A,
            token_id: macro_uuid::generate_uuid_v7(),
            owner: HarnessAuthorizationOwner::User {
                user_id: user_id.clone(),
            },
            acting_user: MacroUserAuthentication {
                origin: CredentialOrigin::Harness,
                agent_id: None,
                agent_via: None,
                routine_id: None,
                macro_user_id,
                user_context: model_user::UserContext {
                    user_id,
                    fusion_user_id: "fusion-owner".to_owned(),
                    permissions: None,
                    organization_id: None,
                },
            },
        })
    }
}

#[derive(Default)]
struct InMemoryRepo {
    rows: Mutex<Vec<StoredProviderInstance>>,
}

#[async_trait::async_trait]
impl ProviderConfigRepo for InMemoryRepo {
    async fn list_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError> {
        Ok(self
            .rows
            .lock()
            .await
            .iter()
            .filter(|row| row.user_id == user_id)
            .cloned()
            .collect())
    }

    async fn list_enabled_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError> {
        Ok(self
            .rows
            .lock()
            .await
            .iter()
            .filter(|row| row.user_id == user_id && row.view.enabled)
            .cloned()
            .collect())
    }

    async fn get_by_id(
        &self,
        user_id: &str,
        id: Uuid,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        Ok(self
            .rows
            .lock()
            .await
            .iter()
            .find(|row| row.user_id == user_id && row.view.id == id)
            .cloned())
    }

    async fn get_by_slug(
        &self,
        user_id: &str,
        slug: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        Ok(self
            .rows
            .lock()
            .await
            .iter()
            .find(|row| row.user_id == user_id && row.view.slug == slug)
            .cloned())
    }

    async fn get_default_for_workspace_ai(
        &self,
        user_id: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        Ok(self
            .rows
            .lock()
            .await
            .iter()
            .find(|row| {
                row.user_id == user_id && row.view.enabled && row.view.is_default_for_workspace_ai
            })
            .cloned())
    }

    async fn count_by_user(&self, user_id: &str) -> Result<usize, ProviderConfigError> {
        Ok(self
            .rows
            .lock()
            .await
            .iter()
            .filter(|row| row.user_id == user_id)
            .count())
    }

    async fn insert(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<StoredProviderInstance, ProviderConfigError> {
        self.rows.lock().await.push(record.clone());
        Ok(record.clone())
    }

    async fn update(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let mut rows = self.rows.lock().await;
        let Some(slot) = rows
            .iter_mut()
            .find(|row| row.user_id == record.user_id && row.view.id == record.view.id)
        else {
            return Ok(None);
        };
        *slot = record.clone();
        Ok(Some(record.clone()))
    }

    async fn delete(&self, user_id: &str, id: Uuid) -> Result<bool, ProviderConfigError> {
        let mut rows = self.rows.lock().await;
        let before = rows.len();
        rows.retain(|row| !(row.user_id == user_id && row.view.id == id));
        Ok(rows.len() != before)
    }
}

struct NoopDiscovery;

#[async_trait::async_trait]
impl ModelDiscovery for NoopDiscovery {
    async fn discover_models(
        &self,
        _base_url: &str,
        _protocol: ApiProtocol,
        _api_key: Option<&str>,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError> {
        Err(ProviderConfigError::DiscoveryFailed("unused".to_owned()))
    }
}

struct NoopRegistry;

#[async_trait::async_trait]
impl AcpRegistryCatalog for NoopRegistry {
    async fn catalog(&self) -> AcpRegistryCatalogResponse {
        AcpRegistryCatalogResponse {
            version: "1".to_owned(),
            agents: Vec::new(),
        }
    }
}

#[tokio::test]
async fn runtime_providers_syncs_only_harness_owners_enabled_providers_with_no_store() {
    let svc: Arc<dyn ProviderConfigService> = Arc::new(ProviderConfigServiceImpl::new(
        InMemoryRepo::default(),
        InMemoryProviderSecretCipher::new(),
        NoopDiscovery,
        NoopRegistry,
    ));
    let alice = MacroUserIdStr::parse_from_str("macro|alice-runtime@example.com").unwrap();
    let bob = MacroUserIdStr::parse_from_str("macro|bob-runtime@example.com").unwrap();

    svc.create(
        &alice,
        CreateProviderInstance {
            slug: Some("custom-claude".to_owned()),
            display_name: "Custom Claude".to_owned(),
            provider_kind: ProviderKind::CustomProvider,
            harness: None,
            api_protocol: Some(ApiProtocol::Anthropic),
            base_url: Some("https://proxy.example.com".to_owned()),
            api_key: Some("sk-alice-live-key".to_owned()),
            env_vars: BTreeMap::from([("CUSTOM_REGION".to_owned(), "us-east".to_owned())]),
            secret_env_vars: BTreeMap::from([(
                "EXTRA_PROXY_TOKEN".to_owned(),
                "tok-alice-extra".to_owned(),
            )]),
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: Some("claude-sonnet-4-5".to_owned()),
            custom_models: Vec::new(),
            enabled: true,
            is_default_for_workspace_ai: true,
        },
    )
    .await
    .unwrap();

    // Disabled instance for Alice must NOT be returned.
    svc.create(
        &alice,
        CreateProviderInstance {
            slug: Some("disabled-one".to_owned()),
            display_name: "Disabled".to_owned(),
            provider_kind: ProviderKind::CustomProvider,
            harness: Some(HarnessKind::Codex),
            api_protocol: Some(ApiProtocol::OpenAiResponses),
            base_url: Some("https://disabled.example.com".to_owned()),
            api_key: Some("sk-disabled".to_owned()),
            env_vars: BTreeMap::new(),
            secret_env_vars: BTreeMap::new(),
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: None,
            custom_models: Vec::new(),
            enabled: false,
            is_default_for_workspace_ai: false,
        },
    )
    .await
    .unwrap();

    // Enabled instance for Bob must NEVER leak to Alice's harness.
    svc.create(
        &bob,
        CreateProviderInstance {
            slug: Some("bob-provider".to_owned()),
            display_name: "Bob Provider".to_owned(),
            provider_kind: ProviderKind::CustomProvider,
            harness: None,
            api_protocol: Some(ApiProtocol::Anthropic),
            base_url: Some("https://bob.example.com".to_owned()),
            api_key: Some("sk-bob-secret".to_owned()),
            env_vars: BTreeMap::new(),
            secret_env_vars: BTreeMap::new(),
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: None,
            custom_models: Vec::new(),
            enabled: true,
            is_default_for_workspace_ai: true,
        },
    )
    .await
    .unwrap();

    let authorization = MacroAuthorizationServiceImpl::new(
        FakeJwtValidator,
        InternalAuthConfig {
            api_key: "test-internal-key".to_owned(),
            default_user_id: None,
        },
        NoBotAuthorizer,
        NoUserApiKeyAuthorizer,
    )
    .with_harness_authorizer(SingleHarnessAuthorizer {
        token: "mhns_live_token".to_owned(),
        owner_user_id: alice.to_string(),
    });
    let app: Router = Router::new().nest(
        "/runtime",
        runtime_providers_router(RuntimeProvidersState::new(
            svc,
            MacroAuthorizationState::new(Arc::new(authorization)),
        )),
    );

    // Missing harness token is rejected.
    let unauthed = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/runtime/providers")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthed.status(), StatusCode::UNAUTHORIZED);

    // Valid harness token receives only Alice's enabled provider with decrypted secrets + env.
    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/runtime/providers")
                .header(HARNESS_TOKEN_HEADER, "mhns_live_token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["activeProvider"], "custom-claude");
    let providers = json["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0]["id"], "custom-claude");
    assert_eq!(providers[0]["apiKey"], "sk-alice-live-key");
    assert_eq!(providers[0]["envVars"]["CUSTOM_REGION"], "us-east");
    assert_eq!(
        providers[0]["envVars"]["EXTRA_PROXY_TOKEN"],
        "tok-alice-extra"
    );
    // Plaintext api_key must NOT be duplicated into protocol-derived envVars
    // (macrod resolves protocol auth env vars from `apiKey` at launch time).
    assert!(
        providers[0]["envVars"]
            .get("ANTHROPIC_AUTH_TOKEN")
            .is_none()
    );
    assert!(providers[0]["envVars"].get("ANTHROPIC_BASE_URL").is_none());
    // Guard wire compatibility with `coding_agent_worker::providers::ProviderSyncEntry`
    // (`#[serde(deny_unknown_fields)]`): no unexpected keys may leak into the payload.
    let keys: std::collections::BTreeSet<&str> = providers[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let allowed: std::collections::BTreeSet<&str> = [
        "id",
        "displayName",
        "harness",
        "apiProtocol",
        "baseUrl",
        "apiKey",
        "clearApiKey",
        "envVars",
        "models",
        "defaultModel",
        "enabled",
    ]
    .into_iter()
    .collect();
    assert!(
        keys.is_subset(&allowed),
        "unexpected keys for macrod ProviderSyncEntry: {:?}",
        keys.difference(&allowed).collect::<Vec<_>>()
    );
}
