//! Port for resolving user-configured custom AI providers inside the in-memory
//! runtime.
//!
//! Keeps `agent_inmem`'s domain decoupled from Postgres and secret encryption
//! while letting sessions advertise and execute models from each owner's
//! enabled provider instances (formatted as `<slug>/<model-id>`).

use agent::CustomProviderEndpoint;
use async_trait::async_trait;
use model_owner::Owner;

/// One model advertised by a user's enabled provider configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProviderModel {
    /// Provider-qualified model ID (`<slug>/<model-id>`).
    pub id: String,
    /// Human-readable label shown inside the provider group.
    pub display_name: String,
    /// Provider slug (used as the ACP option group ID).
    pub provider_slug: String,
    /// Provider display name (used as the ACP option group title).
    pub provider_name: String,
    /// Whether this model is the default model of the user's workspace AI
    /// default provider.
    pub is_default: bool,
}

/// Decrypted custom provider routing target for a single turn or completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedUserProvider {
    /// Provider-qualified model ID (`<slug>/<model-id>`) routed through `endpoint`.
    pub model: String,
    /// Wire protocol, base URL, and decrypted API key (redacted in `Debug`).
    pub endpoint: CustomProviderEndpoint,
}

/// Resolves user-configured provider models and per-request routing endpoints.
#[async_trait]
pub trait UserProviderResolver: Send + Sync + 'static {
    /// List models advertised by the owner's enabled provider instances.
    async fn list_models(&self, owner: &Owner) -> Vec<UserProviderModel>;

    /// Resolve a user's custom provider endpoint for `requested_model`.
    ///
    /// When `requested_model` carries a `<slug>/<model-id>` matching one of the
    /// owner's enabled providers, returns that provider directly. When
    /// `allow_default_fallback` is `true` and no explicit slug matches, falls
    /// back to the owner's enabled `is_default_for_workspace_ai` provider.
    async fn resolve_for_model(
        &self,
        owner: &Owner,
        requested_model: &str,
        allow_default_fallback: bool,
    ) -> Option<ResolvedUserProvider>;

    /// Whether `model` directly names one of the owner's enabled custom
    /// providers (i.e. `<slug>/<model-id>` matches an enabled slug).
    async fn supports_model(&self, owner: &Owner, model: &str) -> bool {
        self.resolve_for_model(owner, model, false).await.is_some()
    }
}

/// Default resolver used when user provider configurations are not wired.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoUserProviders;

#[async_trait]
impl UserProviderResolver for NoUserProviders {
    async fn list_models(&self, _owner: &Owner) -> Vec<UserProviderModel> {
        Vec::new()
    }

    async fn resolve_for_model(
        &self,
        _owner: &Owner,
        _requested_model: &str,
        _allow_default_fallback: bool,
    ) -> Option<ResolvedUserProvider> {
        None
    }
}
