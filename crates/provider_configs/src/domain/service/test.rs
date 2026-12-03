use std::collections::BTreeMap;
use std::sync::Mutex;

use macro_user_id::user_id::MacroUserIdStr;

use super::*;
use crate::domain::models::{
    AcpRegistryCatalogResponse, ApiProtocol, DiscoveredModelOption, DiscoveredModelsResponse,
    EncryptedProviderSecrets, HarnessKind, ProviderKind, ProviderModelOption, ProviderSecrets,
};

#[derive(Default)]
struct FakeRepo {
    rows: Mutex<Vec<StoredProviderInstance>>,
}

#[async_trait::async_trait]
impl ProviderConfigRepo for FakeRepo {
    async fn list_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .filter(|r| r.user_id == user_id)
            .cloned()
            .collect())
    }

    async fn list_enabled_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .filter(|r| r.user_id == user_id && r.view.enabled)
            .cloned()
            .collect())
    }

    async fn get_by_id(
        &self,
        user_id: &str,
        id: Uuid,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .find(|r| r.user_id == user_id && r.view.id == id)
            .cloned())
    }

    async fn get_by_slug(
        &self,
        user_id: &str,
        slug: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .find(|r| r.user_id == user_id && r.view.slug == slug)
            .cloned())
    }

    async fn get_default_for_workspace_ai(
        &self,
        user_id: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .find(|r| r.user_id == user_id && r.view.enabled && r.view.is_default_for_workspace_ai)
            .cloned())
    }

    async fn count_by_user(&self, user_id: &str) -> Result<usize, ProviderConfigError> {
        let rows = self.rows.lock().unwrap();
        Ok(rows.iter().filter(|r| r.user_id == user_id).count())
    }

    async fn insert(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<StoredProviderInstance, ProviderConfigError> {
        let mut rows = self.rows.lock().unwrap();
        if rows
            .iter()
            .any(|r| r.user_id == record.user_id && r.view.slug == record.view.slug)
        {
            return Err(ProviderConfigError::DuplicateSlug(record.view.slug.clone()));
        }
        if record.view.is_default_for_workspace_ai {
            for row in rows.iter_mut().filter(|r| r.user_id == record.user_id) {
                row.view.is_default_for_workspace_ai = false;
            }
        }
        rows.push(record.clone());
        Ok(record.clone())
    }

    async fn update(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let mut rows = self.rows.lock().unwrap();
        if rows.iter().any(|r| {
            r.user_id == record.user_id
                && r.view.id != record.view.id
                && r.view.slug == record.view.slug
        }) {
            return Err(ProviderConfigError::DuplicateSlug(record.view.slug.clone()));
        }
        if record.view.is_default_for_workspace_ai {
            for row in rows
                .iter_mut()
                .filter(|r| r.user_id == record.user_id && r.view.id != record.view.id)
            {
                row.view.is_default_for_workspace_ai = false;
            }
        }
        let Some(existing) = rows
            .iter_mut()
            .find(|r| r.user_id == record.user_id && r.view.id == record.view.id)
        else {
            return Ok(None);
        };
        *existing = record.clone();
        Ok(Some(record.clone()))
    }

    async fn delete(&self, user_id: &str, id: Uuid) -> Result<bool, ProviderConfigError> {
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|r| !(r.user_id == user_id && r.view.id == id));
        Ok(rows.len() < before)
    }
}

struct FakeDiscovery;

#[async_trait::async_trait]
impl ModelDiscovery for FakeDiscovery {
    async fn discover_models(
        &self,
        base_url: &str,
        protocol: ApiProtocol,
        api_key: Option<&str>,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError> {
        Ok(DiscoveredModelsResponse {
            endpoint: format!("{}/v1/models", base_url.trim_end_matches('/')),
            protocol,
            models: vec![DiscoveredModelOption {
                id: if api_key.is_some() {
                    "authed-model".to_owned()
                } else {
                    "public-model".to_owned()
                },
                display_name: None,
                owned_by: None,
            }],
        })
    }
}

#[derive(Default)]
struct FakeCipher;

#[async_trait::async_trait]
impl ProviderSecretCipher for FakeCipher {
    async fn encrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError> {
        let payload = serde_json::json!({
            "user_id": user_id,
            "instance_id": instance_id,
            "api_key": secrets.api_key.as_ref().map(|k| k.as_str()),
            "secret_env_vars": secrets
                .secret_env_vars
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().to_owned()))
                .collect::<BTreeMap<String, String>>(),
        });
        Ok(EncryptedProviderSecrets {
            ciphertext: serde_json::to_vec(&payload).map_err(|_| ProviderConfigError::Cipher)?,
            encryption_version: 2,
            kms_key_id: "fake-domain-cipher".to_owned(),
        })
    }

    async fn decrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError> {
        let parsed: serde_json::Value = serde_json::from_slice(&encrypted.ciphertext)
            .map_err(|_| ProviderConfigError::Cipher)?;
        if parsed["user_id"].as_str() != Some(user_id)
            || parsed["instance_id"].as_str() != Some(&instance_id.to_string())
        {
            return Err(ProviderConfigError::Cipher);
        }
        let api_key = parsed["api_key"]
            .as_str()
            .map(|s| zeroize::Zeroizing::new(s.to_owned()));
        let mut secret_env_vars = BTreeMap::new();
        if let Some(obj) = parsed["secret_env_vars"].as_object() {
            for (k, v) in obj {
                if let Some(val) = v.as_str() {
                    secret_env_vars.insert(k.clone(), zeroize::Zeroizing::new(val.to_owned()));
                }
            }
        }
        Ok(ProviderSecrets {
            api_key,
            secret_env_vars,
        })
    }
}

struct FakeRegistry;

#[async_trait::async_trait]
impl AcpRegistryCatalog for FakeRegistry {
    async fn catalog(&self) -> AcpRegistryCatalogResponse {
        AcpRegistryCatalogResponse {
            version: "test".to_owned(),
            agents: Vec::new(),
        }
    }
}

fn build_service() -> ProviderConfigServiceImpl<FakeRepo, FakeCipher, FakeDiscovery, FakeRegistry> {
    ProviderConfigServiceImpl::new(FakeRepo::default(), FakeCipher, FakeDiscovery, FakeRegistry)
}

#[tokio::test]
async fn custom_provider_defaults_to_claude_code_and_supports_switching_harness() {
    let svc = build_service();
    let user = MacroUserIdStr::parse_from_str("macro|user-a@example.com").unwrap();

    let created = svc
        .create(
            &user,
            CreateProviderInstance {
                slug: None,
                display_name: "My Custom Gateway".to_owned(),
                provider_kind: ProviderKind::CustomProvider,
                harness: None,
                api_protocol: None,
                base_url: Some("https://gateway.example.com".to_owned()),
                api_key: Some("sk-secret-key-9999".to_owned()),
                env_vars: BTreeMap::from([("REGION".to_owned(), "us".to_owned())]),
                secret_env_vars: BTreeMap::from([(
                    "EXTRA_TOKEN".to_owned(),
                    "hidden-val".to_owned(),
                )]),
                acp_registry_id: None,
                custom_command: None,
                custom_args: Vec::new(),
                default_model_id: Some("claude-sonnet-4-5".to_owned()),
                custom_models: vec![ProviderModelOption {
                    id: "claude-sonnet-4-5".to_owned(),
                    label: Some("Sonnet".to_owned()),
                }],
                enabled: true,
                is_default_for_workspace_ai: true,
            },
        )
        .await
        .unwrap();

    assert_eq!(created.slug, "my-custom-gateway");
    assert_eq!(created.harness, HarnessKind::ClaudeCode);
    assert_eq!(created.api_protocol, ApiProtocol::Anthropic);
    assert!(created.has_api_key);
    assert_eq!(created.api_key_hint.as_deref(), Some("••••9999"));
    assert_eq!(created.secret_env_keys, vec!["EXTRA_TOKEN"]);

    // Freely switch harness to Antigravity without touching secrets — existing secrets stay intact.
    let updated = svc
        .update(
            &user,
            created.id,
            UpdateProviderInstance {
                harness: Some(HarnessKind::Antigravity),
                api_protocol: Some(ApiProtocol::Google),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert_eq!(updated.harness, HarnessKind::Antigravity);
    assert_eq!(updated.api_protocol, ApiProtocol::Google);
    assert!(updated.has_api_key);
    assert_eq!(updated.api_key_hint.as_deref(), Some("••••9999"));

    // Decrypt check confirms both secrets survived the non-secret PATCH.
    let decrypted = svc.list_decrypted_enabled_for_user(&user).await.unwrap();
    assert_eq!(decrypted.len(), 1);
    assert_eq!(
        decrypted[0].secrets.api_key.as_deref().map(String::as_str),
        Some("sk-secret-key-9999")
    );
    assert_eq!(
        decrypted[0]
            .secrets
            .secret_env_vars
            .get("EXTRA_TOKEN")
            .map(|v| v.as_str()),
        Some("hidden-val")
    );

    // Clear API key while preserving secret env var.
    let cleared = svc
        .update(
            &user,
            created.id,
            UpdateProviderInstance {
                clear_api_key: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!cleared.has_api_key);
    assert!(cleared.api_key_hint.is_none());
    assert_eq!(cleared.secret_env_keys, vec!["EXTRA_TOKEN"]);
}

#[tokio::test]
async fn enforces_owner_isolation_and_duplicate_slug_rejection() {
    let svc = build_service();
    let alice = MacroUserIdStr::parse_from_str("macro|alice@example.com").unwrap();
    let bob = MacroUserIdStr::parse_from_str("macro|bob@example.com").unwrap();

    let created = svc
        .create(
            &alice,
            CreateProviderInstance {
                slug: Some("openrouter".to_owned()),
                display_name: "OpenRouter".to_owned(),
                provider_kind: ProviderKind::CustomProvider,
                harness: None,
                api_protocol: Some(ApiProtocol::OpenAiCompatible),
                base_url: Some("https://openrouter.ai/api/v1".to_owned()),
                api_key: Some("sk-or-12345678".to_owned()),
                env_vars: BTreeMap::new(),
                secret_env_vars: BTreeMap::new(),
                acp_registry_id: None,
                custom_command: None,
                custom_args: Vec::new(),
                default_model_id: Some("deepseek/deepseek-r1".to_owned()),
                custom_models: Vec::new(),
                enabled: true,
                is_default_for_workspace_ai: false,
            },
        )
        .await
        .unwrap();

    // Duplicate slug for same user fails.
    let dup = svc
        .create(
            &alice,
            CreateProviderInstance {
                slug: Some("openrouter".to_owned()),
                display_name: "OpenRouter 2".to_owned(),
                provider_kind: ProviderKind::CustomProvider,
                harness: None,
                api_protocol: None,
                base_url: None,
                api_key: None,
                env_vars: BTreeMap::new(),
                secret_env_vars: BTreeMap::new(),
                acp_registry_id: None,
                custom_command: None,
                custom_args: Vec::new(),
                default_model_id: None,
                custom_models: Vec::new(),
                enabled: true,
                is_default_for_workspace_ai: false,
            },
        )
        .await;
    assert!(matches!(dup, Err(ProviderConfigError::DuplicateSlug(_))));

    // Bob cannot read, update, discover, or delete Alice's instance.
    assert!(matches!(
        svc.get_for_user(&bob, created.id).await,
        Err(ProviderConfigError::NotFound)
    ));
    assert!(matches!(
        svc.update(&bob, created.id, UpdateProviderInstance::default())
            .await,
        Err(ProviderConfigError::NotFound)
    ));
    assert!(matches!(
        svc.discover_models_for_instance(&bob, created.id).await,
        Err(ProviderConfigError::NotFound)
    ));
    assert!(matches!(
        svc.delete(&bob, created.id).await,
        Err(ProviderConfigError::NotFound)
    ));

    // Discovery on Alice's instance passes decrypted key.
    let discovered = svc
        .discover_models_for_instance(&alice, created.id)
        .await
        .unwrap();
    assert_eq!(discovered.models[0].id, "authed-model");
}

#[tokio::test]
async fn workspace_ai_resolver_matches_slug_and_falls_back_to_default() {
    let svc = build_service();
    let user = MacroUserIdStr::parse_from_str("macro|route@example.com").unwrap();

    svc.create(
        &user,
        CreateProviderInstance {
            slug: Some("local-llm".to_owned()),
            display_name: "Local LLM".to_owned(),
            provider_kind: ProviderKind::CustomProvider,
            harness: None,
            api_protocol: Some(ApiProtocol::OpenAiCompatible),
            base_url: Some("https://llm.example.com/v1".to_owned()),
            api_key: Some("sk-local-12345678".to_owned()),
            env_vars: BTreeMap::new(),
            secret_env_vars: BTreeMap::new(),
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: Some("llama-3.3-70b".to_owned()),
            custom_models: Vec::new(),
            enabled: true,
            is_default_for_workspace_ai: true,
        },
    )
    .await
    .unwrap();

    // Direct slug match routes the requested model ID verbatim.
    let direct = svc
        .resolve_workspace_ai_provider(&user, "local-llm/qwen-2.5", false)
        .await
        .unwrap()
        .expect("should match slug");
    assert_eq!(direct.routed_model, "local-llm/qwen-2.5");
    assert_eq!(direct.base_url, "https://llm.example.com/v1");
    assert_eq!(direct.api_key.as_str(), "sk-local-12345678");

    // Without default fallback, an unmatched model returns None.
    assert!(
        svc.resolve_workspace_ai_provider(&user, "anthropic/claude-opus-4-7", false)
            .await
            .unwrap()
            .is_none()
    );

    // With default fallback enabled, routes via the default workspace AI provider.
    let fallback = svc
        .resolve_workspace_ai_provider(&user, "auto", true)
        .await
        .unwrap()
        .expect("should resolve default workspace AI provider");
    assert_eq!(fallback.routed_model, "local-llm/llama-3.3-70b");
    assert_eq!(fallback.api_protocol, ApiProtocol::OpenAiCompatible);
}
