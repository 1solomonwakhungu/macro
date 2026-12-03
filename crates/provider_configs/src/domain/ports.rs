//! Hexagonal port traits for provider configuration persistence, secret
//! encryption, model discovery, ACP Registry lookup, and the domain service.

use macro_user_id::user_id::MacroUserIdStr;
use uuid::Uuid;

use super::models::{
    AcpRegistryCatalogResponse, ApiProtocol, CreateProviderInstance, DecryptedProviderInstance,
    DiscoverModelsInput, DiscoveredModelsResponse, EncryptedProviderSecrets, ListProvidersResponse,
    ProviderConfigError, ProviderInstanceView, ProviderSecrets, ResolvedWorkspaceAiProvider,
    StoredProviderInstance, UpdateProviderInstance,
};

/// Encrypts and decrypts per-instance provider secrets.
///
/// Object-safe (`#[async_trait]`) so services can inject `Arc<dyn ProviderSecretCipher>`.
#[async_trait::async_trait]
pub trait ProviderSecretCipher: Send + Sync + 'static {
    /// Encrypt `secrets` bound to `(user_id, instance_id)`.
    async fn encrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        secrets: &ProviderSecrets,
    ) -> Result<EncryptedProviderSecrets, ProviderConfigError>;

    /// Decrypt `encrypted` verifying its binding to `(user_id, instance_id)`.
    async fn decrypt(
        &self,
        user_id: &str,
        instance_id: Uuid,
        encrypted: &EncryptedProviderSecrets,
    ) -> Result<ProviderSecrets, ProviderConfigError>;
}

/// Persistence port for `user_provider_instances`. Never decrypts secrets.
///
/// Object-safe (`#[async_trait]`) so services and tests can inject fakes.
#[async_trait::async_trait]
pub trait ProviderConfigRepo: Send + Sync + 'static {
    /// List all provider instances belonging to `user_id`, ordered by creation time.
    async fn list_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError>;

    /// List all enabled provider instances belonging to `user_id`.
    async fn list_enabled_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError>;

    /// Fetch one provider instance owned by `user_id` by its UUID.
    async fn get_by_id(
        &self,
        user_id: &str,
        id: Uuid,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError>;

    /// Fetch one provider instance owned by `user_id` by its slug.
    async fn get_by_slug(
        &self,
        user_id: &str,
        slug: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError>;

    /// Fetch the enabled instance marked as default for workspace AI, if any.
    async fn get_default_for_workspace_ai(
        &self,
        user_id: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError>;

    /// Count provider instances owned by `user_id`.
    async fn count_by_user(&self, user_id: &str) -> Result<usize, ProviderConfigError>;

    /// Persist a new provider instance, clearing any previous workspace AI
    /// default for `user_id` atomically when `record.view.is_default_for_workspace_ai`
    /// is `true`.
    async fn insert(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<StoredProviderInstance, ProviderConfigError>;

    /// Persist updates to an existing instance owned by `user_id`, returning
    /// `None` if no matching row exists.
    async fn update(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError>;

    /// Delete an instance owned by `user_id`, returning whether a row was deleted.
    async fn delete(&self, user_id: &str, id: Uuid) -> Result<bool, ProviderConfigError>;
}

/// SSRF-safe upstream `/v1/models` probe port.
///
/// Object-safe (`#[async_trait]`) for service injection and unit tests.
#[async_trait::async_trait]
pub trait ModelDiscovery: Send + Sync + 'static {
    /// Discover models served by `base_url` speaking `protocol`.
    async fn discover_models(
        &self,
        base_url: &str,
        protocol: ApiProtocol,
        api_key: Option<&str>,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError>;
}

/// Cached ACP Registry catalog port.
///
/// Object-safe (`#[async_trait]`) for service injection and unit tests.
#[async_trait::async_trait]
pub trait AcpRegistryCatalog: Send + Sync + 'static {
    /// Return the ACP Registry agent catalog (falling back to a curated
    /// built-in snapshot when the upstream registry cannot be reached).
    async fn catalog(&self) -> AcpRegistryCatalogResponse;
}

/// Inbound application service port for managing and resolving user AI
/// provider configurations.
///
/// Object-safe (`#[async_trait]`) so HTTP adapters hold `Arc<dyn ProviderConfigService>`.
#[async_trait::async_trait]
pub trait ProviderConfigService: Send + Sync + 'static {
    /// List the built-in harness catalog and all saved instances for `user_id`.
    async fn list_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<ListProvidersResponse, ProviderConfigError>;

    /// Fetch one redacted provider instance owned by `user_id`.
    async fn get_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
    ) -> Result<ProviderInstanceView, ProviderConfigError>;

    /// Validate, encrypt secrets, and create a new provider instance for `user_id`.
    async fn create(
        &self,
        user_id: &MacroUserIdStr<'_>,
        request: CreateProviderInstance,
    ) -> Result<ProviderInstanceView, ProviderConfigError>;

    /// Validate and apply a partial update to an instance owned by `user_id`.
    async fn update(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
        request: UpdateProviderInstance,
    ) -> Result<ProviderInstanceView, ProviderConfigError>;

    /// Delete a provider instance owned by `user_id`.
    async fn delete(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
    ) -> Result<(), ProviderConfigError>;

    /// Discover models from an existing stored provider instance owned by `user_id`.
    async fn discover_models_for_instance(
        &self,
        user_id: &MacroUserIdStr<'_>,
        id: Uuid,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError>;

    /// Discover models from an unsaved URL, protocol, and optional API key.
    async fn discover_models_unsaved(
        &self,
        request: DiscoverModelsInput,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError>;

    /// Return the cached ACP Registry catalog.
    async fn acp_registry_catalog(&self) -> AcpRegistryCatalogResponse;

    /// List all enabled provider instances for `user_id` with decrypted secrets
    /// (for paired `macrod` runtime sync over TLS).
    async fn list_decrypted_enabled_for_user(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<Vec<DecryptedProviderInstance>, ProviderConfigError>;

    /// Resolve a user's enabled provider configuration for a workspace AI
    /// request.
    ///
    /// - If `requested_model` starts with `<slug>/` matching an enabled
    ///   instance owned by `user_id`, returns that instance's decrypted
    ///   endpoint and `<slug>/<model-id>`.
    /// - Otherwise, if `allow_default_fallback` is `true` and the user has an
    ///   enabled instance marked `is_default_for_workspace_ai`, returns that
    ///   default instance's decrypted endpoint and resolved model ID.
    async fn resolve_workspace_ai_provider(
        &self,
        user_id: &MacroUserIdStr<'_>,
        requested_model: &str,
        allow_default_fallback: bool,
    ) -> Result<Option<ResolvedWorkspaceAiProvider>, ProviderConfigError>;
}
