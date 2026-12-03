//! Adapter bridging `provider_configs::domain::ProviderConfigService` into
//! `agent_inmem::domain::user_providers::UserProviderResolver` and cognition's
//! built-in workspace AI routing.

use std::collections::HashSet;
use std::sync::Arc;

use agent::{CustomProviderEndpoint, CustomProviderProtocol};
use agent_inmem::domain::user_providers::{
    ResolvedUserProvider, UserProviderModel, UserProviderResolver,
};
use async_trait::async_trait;
use macro_user_id::user_id::MacroUserIdStr;
use model_owner::Owner;
use provider_configs::domain::{ApiProtocol, ProviderConfigService, ResolvedWorkspaceAiProvider};

/// Convert a domain `ApiProtocol` into `agent::CustomProviderProtocol`.
#[must_use]
pub fn to_custom_protocol(protocol: ApiProtocol) -> CustomProviderProtocol {
    match protocol {
        ApiProtocol::Anthropic => CustomProviderProtocol::Anthropic,
        ApiProtocol::OpenAiCompatible => CustomProviderProtocol::OpenAiCompatible,
        ApiProtocol::OpenAiResponses => CustomProviderProtocol::OpenAiResponses,
        ApiProtocol::Google => CustomProviderProtocol::Google,
    }
}

/// Convert a decrypted workspace AI target into an `agent::CustomProviderEndpoint`.
#[must_use]
pub fn to_custom_endpoint(
    resolved: &ResolvedWorkspaceAiProvider,
    allow_private_hosts: bool,
) -> CustomProviderEndpoint {
    CustomProviderEndpoint {
        provider: resolved.slug.clone(),
        protocol: to_custom_protocol(resolved.api_protocol),
        base_url: resolved.base_url.clone(),
        api_key: resolved.api_key.clone(),
        allow_private_hosts,
    }
}

/// `UserProviderResolver` backed by [`ProviderConfigService`].
#[derive(Clone)]
pub struct ProviderConfigUserResolver {
    service: Arc<dyn ProviderConfigService>,
    allow_private_hosts: bool,
}

impl ProviderConfigUserResolver {
    /// Wrap a [`ProviderConfigService`] with the deployment's SSRF policy for
    /// custom provider routing (`allow_private_hosts = false` by default).
    #[must_use]
    pub fn new(service: Arc<dyn ProviderConfigService>, allow_private_hosts: bool) -> Self {
        Self {
            service,
            allow_private_hosts,
        }
    }
}

#[async_trait]
impl UserProviderResolver for ProviderConfigUserResolver {
    async fn list_models(&self, owner: &Owner) -> Vec<UserProviderModel> {
        let Owner::User(user_id) = owner else {
            return Vec::new();
        };
        let listed = match self.service.list_for_user(user_id).await {
            Ok(listed) => listed,
            Err(error) => {
                tracing::warn!(error = ?error, "failed to list user provider configs for model picker");
                return Vec::new();
            }
        };

        let mut models = Vec::new();
        for instance in listed.instances.into_iter().filter(|item| item.enabled) {
            let mut seen = HashSet::new();
            let mut first = true;

            if let Some(default_id) = instance
                .default_model_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                && seen.insert(default_id.to_owned())
            {
                let label = instance
                    .custom_models
                    .iter()
                    .find(|option| option.id == default_id)
                    .and_then(|option| option.label.as_deref())
                    .unwrap_or(default_id);
                models.push(UserProviderModel {
                    id: format!("{}/{default_id}", instance.slug),
                    display_name: label.to_owned(),
                    provider_slug: instance.slug.clone(),
                    provider_name: instance.display_name.clone(),
                    is_default: instance.is_default_for_workspace_ai && first,
                });
                first = false;
            }

            for option in &instance.custom_models {
                if !seen.insert(option.id.clone()) {
                    continue;
                }
                models.push(UserProviderModel {
                    id: format!("{}/{}", instance.slug, option.id),
                    display_name: option.label.clone().unwrap_or_else(|| option.id.clone()),
                    provider_slug: instance.slug.clone(),
                    provider_name: instance.display_name.clone(),
                    is_default: instance.is_default_for_workspace_ai && first,
                });
                first = false;
            }
        }

        models
    }

    async fn resolve_for_model(
        &self,
        owner: &Owner,
        requested_model: &str,
        allow_default_fallback: bool,
    ) -> Option<ResolvedUserProvider> {
        let Owner::User(user_id) = owner else {
            return None;
        };
        match self
            .service
            .resolve_workspace_ai_provider(user_id, requested_model, allow_default_fallback)
            .await
        {
            Ok(Some(resolved)) => Some(ResolvedUserProvider {
                model: resolved.routed_model.clone(),
                endpoint: to_custom_endpoint(&resolved, self.allow_private_hosts),
            }),
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(error = ?error, "failed to resolve user provider config");
                None
            }
        }
    }

    async fn supports_model(&self, owner: &Owner, model: &str) -> bool {
        let Owner::User(user_id) = owner else {
            return false;
        };
        let Some((slug, bare)) = model.trim().split_once('/') else {
            return false;
        };
        if slug.is_empty() || bare.is_empty() {
            return false;
        }
        match self.service.list_for_user(user_id).await {
            Ok(listed) => listed
                .instances
                .iter()
                .any(|instance| instance.enabled && instance.slug == slug),
            Err(error) => {
                tracing::warn!(error = ?error, "failed to check user provider model support");
                false
            }
        }
    }
}

/// Resolve a user's custom provider for built-in workspace AI / cognition calls
/// (`@Macro` chat, structured completions, database queries, chat renames).
///
/// Matches `<slug>/<model-id>` first; when no explicit slug matches and either
/// the model is `"auto"`, bare (no `provider/` prefix), or the process has no
/// global built-in `ModelRouter`, falls back to the user's enabled
/// `is_default_for_workspace_ai` provider.
pub async fn resolve_for_cognition(
    resolver: &dyn UserProviderResolver,
    user_id: &MacroUserIdStr<'static>,
    requested_model: &str,
) -> Option<ResolvedUserProvider> {
    let owner = Owner::User(user_id.clone());
    if let Some(exact) = resolver
        .resolve_for_model(&owner, requested_model, false)
        .await
    {
        return Some(exact);
    }
    let allow_default_fallback = requested_model == agent_inmem::domain::models::AUTO_MODEL
        || !requested_model.contains('/')
        || !agent::ModelRouter::has_shared_env_router();
    if allow_default_fallback {
        return resolver
            .resolve_for_model(&owner, requested_model, true)
            .await;
    }
    None
}
