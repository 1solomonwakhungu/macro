//! Domain service orchestrating validation, ownership checks, secret
//! encryption, model discovery, and workspace AI provider resolution.

#[cfg(test)]
mod test;

use std::collections::BTreeMap;

use chrono::Utc;
use macro_user_id::user_id::MacroUserIdStr;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::models::{
    AcpRegistryCatalogResponse, ApiProtocol, CreateProviderInstance, DecryptedProviderInstance,
    DiscoverModelsInput, DiscoveredModelsResponse, HarnessKind, ListProvidersResponse,
    MAX_INSTANCES_PER_USER, ProviderConfigError, ProviderInstanceView, ProviderSecrets,
    ResolvedWorkspaceAiProvider, StoredProviderInstance, UpdateProviderInstance,
    built_in_harnesses, normalize_custom_models, normalize_slug_from_display_name,
    validate_base_url, validate_display_name, validate_env_var_key, validate_slug,
};
use super::ports::{
    AcpRegistryCatalog, ModelDiscovery, ProviderConfigRepo, ProviderConfigService,
    ProviderSecretCipher,
};

/// Domain service implementing [`ProviderConfigService`] over its hexagonal ports.
pub struct ProviderConfigServiceImpl<R, C, D, Reg> {
    repo: R,
    cipher: C,
    discovery: D,
    registry: Reg,
}

impl<R, C, D, Reg> ProviderConfigServiceImpl<R, C, D, Reg> {
    /// Construct the domain service from its outbound port implementations.
    pub fn new(repo: R, cipher: C, discovery: D, registry: Reg) -> Self {
        Self {
            repo,
            cipher,
            discovery,
            registry,
        }
    }
}

impl<R, C, D, Reg> ProviderConfigServiceImpl<R, C, D, Reg>
where
    R: ProviderConfigRepo,
    C: ProviderSecretCipher,
    D: ModelDiscovery,
    Reg: AcpRegistryCatalog,
{
    async fn decrypt_stored(
        &self,
        user_id: &str,
        stored: StoredProviderInstance,
    ) -> Result<DecryptedProviderInstance, ProviderConfigError> {
        let secrets = match &stored.encrypted_secrets {
            Some(encrypted) => {
                self.cipher
                    .decrypt(user_id, stored.view.id, encrypted)
                    .await?
            }
            None => ProviderSecrets::default(),
        };
        Ok(DecryptedProviderInstance {
            instance: stored.view,
            secrets,
        })
    }
}

#[async_trait::async_trait]
impl<R, C, D, Reg> ProviderConfigService for ProviderConfigServiceImpl<R, C, D, Reg>
where
    R: ProviderConfigRepo,
    C: ProviderSecretCipher,
    D: ModelDiscovery,
    Reg: AcpRegistryCatalog,
{
    async fn list_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<ListProvidersResponse, ProviderConfigError> {
        let stored = self.repo.list_by_user(user_id.as_ref()).await?;
        Ok(ListProvidersResponse {
            built_in_harnesses: built_in_harnesses(),
            instances: stored.into_iter().map(|row| row.view).collect(),
        })
    }

    async fn get_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
    ) -> Result<ProviderInstanceView, ProviderConfigError> {
        let stored = self
            .repo
            .get_by_id(user_id.as_ref(), id)
            .await?
            .ok_or(ProviderConfigError::NotFound)?;
        Ok(stored.view)
    }

    async fn create(
        &self,
        user_id: &MacroUserIdStr<'_>,
        request: CreateProviderInstance,
    ) -> Result<ProviderInstanceView, ProviderConfigError> {
        let count = self.repo.count_by_user(user_id.as_ref()).await?;
        if count >= MAX_INSTANCES_PER_USER {
            return Err(ProviderConfigError::TooManyInstances {
                limit: MAX_INSTANCES_PER_USER,
            });
        }

        let display_name = validate_display_name(&request.display_name)?;
        let slug = match request
            .slug
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(raw_slug) => validate_slug(raw_slug)?,
            None => validate_slug(&normalize_slug_from_display_name(&display_name))?,
        };

        let base_url = request
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .map(validate_base_url)
            .transpose()?;

        let mut acp_registry_id = clean_optional(request.acp_registry_id);
        let mut custom_command = clean_optional(request.custom_command);
        let mut custom_args = request.custom_args;

        let harness = request.harness.unwrap_or_else(|| {
            HarnessKind::default_for_provider(
                request.provider_kind,
                acp_registry_id.as_deref(),
                custom_command.as_deref(),
                &custom_args,
            )
        });
        harness.validate()?;
        sync_harness_metadata(
            &harness,
            &mut acp_registry_id,
            &mut custom_command,
            &mut custom_args,
        );

        let api_protocol = request
            .api_protocol
            .unwrap_or_else(|| ApiProtocol::default_for_harness(&harness));

        let env_vars = validate_env_map(request.env_vars)?;
        let secret_env_vars = validate_secret_env_map(request.secret_env_vars)?;
        let api_key = request
            .api_key
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .map(Zeroizing::new);

        let secrets = ProviderSecrets {
            api_key,
            secret_env_vars,
        };

        let custom_models = normalize_custom_models(request.custom_models)?;
        let default_model_id = clean_optional(request.default_model_id);

        let id = Uuid::now_v7();
        let encrypted_secrets = if secrets.is_empty() {
            None
        } else {
            Some(self.cipher.encrypt(user_id.as_ref(), id, &secrets).await?)
        };

        let now = Utc::now();
        let view = ProviderInstanceView {
            id,
            slug,
            display_name,
            provider_kind: request.provider_kind,
            harness,
            api_protocol,
            base_url,
            has_api_key: secrets.api_key.is_some(),
            api_key_hint: secrets.api_key_hint(),
            env_vars,
            secret_env_keys: secrets.secret_env_keys(),
            acp_registry_id,
            custom_command,
            custom_args,
            default_model_id,
            custom_models,
            enabled: request.enabled,
            is_default_for_workspace_ai: request.is_default_for_workspace_ai,
            created_at: now,
            updated_at: now,
        };

        let record = StoredProviderInstance {
            user_id: user_id.as_ref().to_owned(),
            view,
            encrypted_secrets,
        };

        let inserted = self.repo.insert(&record).await?;
        Ok(inserted.view)
    }

    async fn update(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
        request: UpdateProviderInstance,
    ) -> Result<ProviderInstanceView, ProviderConfigError> {
        let mut stored = self
            .repo
            .get_by_id(user_id.as_ref(), id)
            .await?
            .ok_or(ProviderConfigError::NotFound)?;

        if let Some(raw_slug) = request.slug {
            stored.view.slug = validate_slug(&raw_slug)?;
        }
        if let Some(raw_name) = request.display_name {
            stored.view.display_name = validate_display_name(&raw_name)?;
        }
        if let Some(kind) = request.provider_kind {
            stored.view.provider_kind = kind;
        }
        if let Some(harness) = request.harness {
            harness.validate()?;
            stored.view.harness = harness;
        }
        if let Some(protocol) = request.api_protocol {
            stored.view.api_protocol = protocol;
        }
        if request.clear_base_url {
            stored.view.base_url = None;
        } else if let Some(raw_url) = request.base_url {
            let trimmed = raw_url.trim();
            if trimmed.is_empty() {
                stored.view.base_url = None;
            } else {
                stored.view.base_url = Some(validate_base_url(trimmed)?);
            }
        }
        if let Some(env_vars) = request.env_vars {
            stored.view.env_vars = validate_env_map(env_vars)?;
        }
        if let Some(raw_registry_id) = request.acp_registry_id {
            stored.view.acp_registry_id = clean_optional(Some(raw_registry_id));
        }
        if let Some(raw_command) = request.custom_command {
            stored.view.custom_command = clean_optional(Some(raw_command));
        }
        if let Some(custom_args) = request.custom_args {
            stored.view.custom_args = custom_args;
        }
        if let Some(raw_model) = request.default_model_id {
            stored.view.default_model_id = clean_optional(Some(raw_model));
        }
        if let Some(custom_models) = request.custom_models {
            stored.view.custom_models = normalize_custom_models(custom_models)?;
        }
        if let Some(enabled) = request.enabled {
            stored.view.enabled = enabled;
        }
        if let Some(is_default) = request.is_default_for_workspace_ai {
            stored.view.is_default_for_workspace_ai = is_default;
        }

        stored.view.harness.validate()?;
        sync_harness_metadata(
            &stored.view.harness,
            &mut stored.view.acp_registry_id,
            &mut stored.view.custom_command,
            &mut stored.view.custom_args,
        );

        let secrets_touched = request.clear_api_key
            || request.api_key.is_some()
            || request.secret_env_vars.is_some()
            || request
                .remove_secret_env_keys
                .as_ref()
                .is_some_and(|keys| !keys.is_empty());

        if secrets_touched {
            let mut secrets = match &stored.encrypted_secrets {
                Some(encrypted) => self.cipher.decrypt(user_id.as_ref(), id, encrypted).await?,
                None => ProviderSecrets::default(),
            };

            if request.clear_api_key {
                secrets.api_key = None;
            } else if let Some(raw_key) = request.api_key {
                let trimmed = raw_key.trim();
                if trimmed.is_empty() {
                    secrets.api_key = None;
                } else {
                    secrets.api_key = Some(Zeroizing::new(trimmed.to_owned()));
                }
            }

            if let Some(remove_keys) = request.remove_secret_env_keys {
                for key in remove_keys {
                    secrets.secret_env_vars.remove(key.trim());
                }
            }

            if let Some(incoming_secret_env) = request.secret_env_vars {
                for (raw_key, raw_value) in incoming_secret_env {
                    let key = validate_env_var_key(&raw_key)?;
                    if raw_value.is_empty() {
                        secrets.secret_env_vars.remove(&key);
                    } else {
                        secrets
                            .secret_env_vars
                            .insert(key, Zeroizing::new(raw_value));
                    }
                }
            }

            stored.view.has_api_key = secrets.api_key.is_some();
            stored.view.api_key_hint = secrets.api_key_hint();
            stored.view.secret_env_keys = secrets.secret_env_keys();
            stored.encrypted_secrets = if secrets.is_empty() {
                None
            } else {
                Some(self.cipher.encrypt(user_id.as_ref(), id, &secrets).await?)
            };
        }

        let updated = self
            .repo
            .update(&stored)
            .await?
            .ok_or(ProviderConfigError::NotFound)?;
        Ok(updated.view)
    }

    async fn delete(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
    ) -> Result<(), ProviderConfigError> {
        let deleted = self.repo.delete(user_id.as_ref(), id).await?;
        if !deleted {
            return Err(ProviderConfigError::NotFound);
        }
        Ok(())
    }

    async fn discover_models_for_instance(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError> {
        let stored = self
            .repo
            .get_by_id(user_id.as_ref(), id)
            .await?
            .ok_or(ProviderConfigError::NotFound)?;
        let base_url = stored
            .view
            .base_url
            .clone()
            .ok_or(ProviderConfigError::MissingBaseUrl)?;
        let protocol = stored.view.api_protocol;
        let decrypted = self.decrypt_stored(user_id.as_ref(), stored).await?;
        self.discovery
            .discover_models(
                &base_url,
                protocol,
                decrypted.secrets.api_key.as_deref().map(String::as_str),
            )
            .await
    }

    async fn discover_models_unsaved(
        &self,
        request: DiscoverModelsInput,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError> {
        let base_url = validate_base_url(&request.base_url)?;
        let api_key = request
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty());
        self.discovery
            .discover_models(&base_url, request.api_protocol, api_key)
            .await
    }

    async fn acp_registry_catalog(&self) -> AcpRegistryCatalogResponse {
        self.registry.catalog().await
    }

    async fn list_decrypted_enabled_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<Vec<DecryptedProviderInstance>, ProviderConfigError> {
        let stored_rows = self.repo.list_enabled_by_user(user_id.as_ref()).await?;
        let mut out = Vec::with_capacity(stored_rows.len());
        for stored in stored_rows {
            out.push(self.decrypt_stored(user_id.as_ref(), stored).await?);
        }
        Ok(out)
    }

    async fn resolve_workspace_ai_provider(
        &self,
        user_id: &MacroUserIdStr<'_>,
        requested_model: &str,
        allow_default_fallback: bool,
    ) -> Result<Option<ResolvedWorkspaceAiProvider>, ProviderConfigError> {
        let trimmed = requested_model.trim();

        // 1. Exact `<slug>/<model-id>` match against an enabled instance.
        if let Some((slug, model_name)) = trimmed.split_once('/')
            && !slug.is_empty()
            && !model_name.is_empty()
            && let Some(stored) = self.repo.get_by_slug(user_id.as_ref(), slug).await?
            && stored.view.enabled
        {
            let decrypted = self.decrypt_stored(user_id.as_ref(), stored).await?;
            return Ok(Some(build_resolved_workspace_provider(
                &decrypted, model_name,
            )));
        }

        // 2. Fallback to the user's enabled default workspace AI provider.
        if allow_default_fallback
            && let Some(stored) = self
                .repo
                .get_default_for_workspace_ai(user_id.as_ref())
                .await?
            && stored.view.enabled
        {
            let decrypted = self.decrypt_stored(user_id.as_ref(), stored).await?;
            let model_name = pick_default_model_name(&decrypted.instance, trimmed);
            if let Some(model_name) = model_name {
                return Ok(Some(build_resolved_workspace_provider(
                    &decrypted,
                    &model_name,
                )));
            }
        }

        Ok(None)
    }
}

fn build_resolved_workspace_provider(
    decrypted: &DecryptedProviderInstance,
    model_name: &str,
) -> ResolvedWorkspaceAiProvider {
    let base_url = decrypted.instance.base_url.clone().unwrap_or_else(|| {
        decrypted
            .instance
            .api_protocol
            .default_base_url()
            .to_owned()
    });
    let api_key = decrypted
        .secrets
        .api_key
        .clone()
        .unwrap_or_else(|| Zeroizing::new(String::new()));
    ResolvedWorkspaceAiProvider {
        slug: decrypted.instance.slug.clone(),
        routed_model: format!("{}/{model_name}", decrypted.instance.slug),
        api_protocol: decrypted.instance.api_protocol,
        base_url,
        api_key,
    }
}

fn pick_default_model_name(
    instance: &ProviderInstanceView,
    requested_model: &str,
) -> Option<String> {
    if let Some(default_model) = instance
        .default_model_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        return Some(default_model.to_owned());
    }
    if let Some(first) = instance.custom_models.first() {
        return Some(first.id.clone());
    }
    let stripped = requested_model
        .split_once('/')
        .map_or(requested_model, |(_, name)| name)
        .trim();
    if stripped.is_empty() || stripped == "auto" {
        None
    } else {
        Some(stripped.to_owned())
    }
}

fn clean_optional(raw: Option<String>) -> Option<String> {
    raw.map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn validate_env_map(
    raw: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, ProviderConfigError> {
    let mut validated = BTreeMap::new();
    for (key, value) in raw {
        let key = validate_env_var_key(&key)?;
        validated.insert(key, value);
    }
    Ok(validated)
}

fn validate_secret_env_map(
    raw: BTreeMap<String, String>,
) -> Result<BTreeMap<String, Zeroizing<String>>, ProviderConfigError> {
    let mut validated = BTreeMap::new();
    for (key, value) in raw {
        let key = validate_env_var_key(&key)?;
        if !value.is_empty() {
            validated.insert(key, Zeroizing::new(value));
        }
    }
    Ok(validated)
}

fn sync_harness_metadata(
    harness: &HarnessKind,
    acp_registry_id: &mut Option<String>,
    custom_command: &mut Option<String>,
    custom_args: &mut Vec<String>,
) {
    match harness {
        HarnessKind::AcpRegistry { agent_id } => {
            *acp_registry_id = Some(agent_id.trim().to_owned());
        }
        HarnessKind::CustomAcp { command, args } => {
            *custom_command = Some(command.trim().to_owned());
            *custom_args = args.clone();
        }
        _ => {}
    }
}
