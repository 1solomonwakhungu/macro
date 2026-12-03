//! Domain models, ports, and services for user AI provider configurations.

/// Pure validation, built-in catalog, and harness environment resolution helpers.
pub mod helpers;
/// Domain models and wire-aligned enums.
pub mod models;
/// Outbound and inbound port traits.
pub mod ports;
/// Domain service orchestrating validation, secret encryption, and CRUD.
pub mod service;

pub use models::{
    AcpRegistryAgentSummary, AcpRegistryCatalogResponse, ApiProtocol, BuiltInHarnessDescriptor,
    CreateProviderInstance, DecryptedProviderInstance, DiscoverModelsInput, DiscoveredModelOption,
    DiscoveredModelsResponse, EncryptedProviderSecrets, HarnessKind, ListProvidersResponse,
    MAX_INSTANCES_PER_USER, ProviderConfigError, ProviderInstanceView, ProviderKind,
    ProviderModelOption, ProviderSecrets, ResolvedWorkspaceAiProvider, RuntimeProviderConfig,
    RuntimeProvidersResponse, StoredProviderInstance, UpdateProviderInstance, built_in_harnesses,
    normalize_slug_from_display_name, resolve_harness_env, validate_base_url, validate_slug,
};
pub use ports::{
    AcpRegistryCatalog, ModelDiscovery, ProviderConfigRepo, ProviderConfigService,
    ProviderSecretCipher,
};
pub use service::ProviderConfigServiceImpl;
