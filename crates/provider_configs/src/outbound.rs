//! Outbound adapters for `provider_configs`: secret encryption, PostgreSQL
//! persistence, SSRF-safe model discovery, and cached ACP Registry lookup.

/// Cached HTTP client and fallback catalog for the official ACP Registry.
pub mod acp_registry;
/// Secret encryption adapters (AWS KMS, local AES-256-GCM, hybrid, and in-memory).
pub mod cipher;
/// SSRF-safe upstream `/v1/models` discovery adapter.
pub mod model_discovery;
/// PostgreSQL repository adapter over `user_provider_instances`.
pub mod pg_store;

pub use acp_registry::{CachedAcpRegistryClient, DEFAULT_ACP_REGISTRY_URL, fallback_catalog};
pub use cipher::{
    ENCRYPTION_VERSION_KMS, ENCRYPTION_VERSION_LOCAL, HybridProviderSecretCipher,
    InMemoryProviderSecretCipher, KmsProviderSecretCipher, LOCAL_KEY_ID, LocalProviderSecretCipher,
};
pub use model_discovery::{HttpModelDiscovery, is_disallowed_ip, model_discovery_urls};
pub use pg_store::PgProviderConfigRepo;
