//! HTTP/OpenAPI transport DTOs for `/providers` endpoints.
//!
//! Keeps `utoipa::ToSchema` strictly in the inbound HTTP adapter rather than
//! inside `crates/provider_configs`'s domain layer.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use provider_configs::domain;
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

fn default_true() -> bool {
    true
}

/// High-level category of a configured AI provider instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum ProviderKind {
    #[serde(rename = "claude-code")]
    ClaudeCode,
    #[serde(rename = "antigravity")]
    Antigravity,
    #[serde(rename = "codex")]
    Codex,
    #[serde(rename = "opencode", alias = "open-code")]
    OpenCode,
    #[serde(rename = "hermes")]
    Hermes,
    #[serde(rename = "pi")]
    Pi,
    #[serde(rename = "cursor")]
    Cursor,
    #[serde(rename = "acp-registry")]
    AcpRegistry,
    #[serde(rename = "custom-provider")]
    CustomProvider,
}

impl From<ProviderKind> for domain::ProviderKind {
    fn from(value: ProviderKind) -> Self {
        match value {
            ProviderKind::ClaudeCode => Self::ClaudeCode,
            ProviderKind::Antigravity => Self::Antigravity,
            ProviderKind::Codex => Self::Codex,
            ProviderKind::OpenCode => Self::OpenCode,
            ProviderKind::Hermes => Self::Hermes,
            ProviderKind::Pi => Self::Pi,
            ProviderKind::Cursor => Self::Cursor,
            ProviderKind::AcpRegistry => Self::AcpRegistry,
            ProviderKind::CustomProvider => Self::CustomProvider,
        }
    }
}

impl From<domain::ProviderKind> for ProviderKind {
    fn from(value: domain::ProviderKind) -> Self {
        match value {
            domain::ProviderKind::ClaudeCode => Self::ClaudeCode,
            domain::ProviderKind::Antigravity => Self::Antigravity,
            domain::ProviderKind::Codex => Self::Codex,
            domain::ProviderKind::OpenCode => Self::OpenCode,
            domain::ProviderKind::Hermes => Self::Hermes,
            domain::ProviderKind::Pi => Self::Pi,
            domain::ProviderKind::Cursor => Self::Cursor,
            domain::ProviderKind::AcpRegistry => Self::AcpRegistry,
            domain::ProviderKind::CustomProvider => Self::CustomProvider,
        }
    }
}

/// Which ACP harness launches for a configured provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum HarnessKind {
    #[default]
    ClaudeCode,
    Antigravity,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
    Hermes,
    Pi,
    AcpRegistry {
        #[serde(alias = "agentId")]
        agent_id: String,
    },
    CustomAcp {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
}

impl<'de> Deserialize<'de> for HarnessKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let domain_harness = domain::HarnessKind::deserialize(deserializer)?;
        Ok(domain_harness.into())
    }
}

impl From<HarnessKind> for domain::HarnessKind {
    fn from(value: HarnessKind) -> Self {
        match value {
            HarnessKind::ClaudeCode => Self::ClaudeCode,
            HarnessKind::Antigravity => Self::Antigravity,
            HarnessKind::Codex => Self::Codex,
            HarnessKind::OpenCode => Self::OpenCode,
            HarnessKind::Hermes => Self::Hermes,
            HarnessKind::Pi => Self::Pi,
            HarnessKind::AcpRegistry { agent_id } => Self::AcpRegistry { agent_id },
            HarnessKind::CustomAcp { command, args } => Self::CustomAcp { command, args },
        }
    }
}

impl From<domain::HarnessKind> for HarnessKind {
    fn from(value: domain::HarnessKind) -> Self {
        match value {
            domain::HarnessKind::ClaudeCode => Self::ClaudeCode,
            domain::HarnessKind::Antigravity => Self::Antigravity,
            domain::HarnessKind::Codex => Self::Codex,
            domain::HarnessKind::OpenCode => Self::OpenCode,
            domain::HarnessKind::Hermes => Self::Hermes,
            domain::HarnessKind::Pi => Self::Pi,
            domain::HarnessKind::AcpRegistry { agent_id } => Self::AcpRegistry { agent_id },
            domain::HarnessKind::CustomAcp { command, args } => Self::CustomAcp { command, args },
        }
    }
}

/// Wire API protocol spoken by a provider endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum ApiProtocol {
    #[serde(rename = "anthropic")]
    Anthropic,
    #[serde(
        rename = "openai-compatible",
        alias = "open-ai-compatible",
        alias = "openai_compatible",
        alias = "openai"
    )]
    OpenAiCompatible,
    #[serde(
        rename = "openai-responses",
        alias = "open-ai-responses",
        alias = "openai_responses"
    )]
    OpenAiResponses,
    #[serde(rename = "google", alias = "gemini")]
    Google,
}

impl From<ApiProtocol> for domain::ApiProtocol {
    fn from(value: ApiProtocol) -> Self {
        match value {
            ApiProtocol::Anthropic => Self::Anthropic,
            ApiProtocol::OpenAiCompatible => Self::OpenAiCompatible,
            ApiProtocol::OpenAiResponses => Self::OpenAiResponses,
            ApiProtocol::Google => Self::Google,
        }
    }
}

impl From<domain::ApiProtocol> for ApiProtocol {
    fn from(value: domain::ApiProtocol) -> Self {
        match value {
            domain::ApiProtocol::Anthropic => Self::Anthropic,
            domain::ApiProtocol::OpenAiCompatible => Self::OpenAiCompatible,
            domain::ApiProtocol::OpenAiResponses => Self::OpenAiResponses,
            domain::ApiProtocol::Google => Self::Google,
        }
    }
}

/// One model option configured on a provider instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelOption {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl From<ProviderModelOption> for domain::ProviderModelOption {
    fn from(value: ProviderModelOption) -> Self {
        Self {
            id: value.id,
            label: value.label,
        }
    }
}

impl From<domain::ProviderModelOption> for ProviderModelOption {
    fn from(value: domain::ProviderModelOption) -> Self {
        Self {
            id: value.id,
            label: value.label,
        }
    }
}

/// Safe public view of a stored provider instance (never contains plaintext secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstanceView {
    pub id: Uuid,
    pub slug: String,
    pub display_name: String,
    pub provider_kind: ProviderKind,
    pub harness: HarnessKind,
    pub api_protocol: ApiProtocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub has_api_key: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_hint: Option<String>,
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub secret_env_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_registry_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_command: Option<String>,
    #[serde(default)]
    pub custom_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model_id: Option<String>,
    #[serde(default)]
    pub custom_models: Vec<ProviderModelOption>,
    pub enabled: bool,
    pub is_default_for_workspace_ai: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl From<domain::ProviderInstanceView> for ProviderInstanceView {
    fn from(value: domain::ProviderInstanceView) -> Self {
        Self {
            id: value.id,
            slug: value.slug,
            display_name: value.display_name,
            provider_kind: value.provider_kind.into(),
            harness: value.harness.into(),
            api_protocol: value.api_protocol.into(),
            base_url: value.base_url,
            has_api_key: value.has_api_key,
            api_key_hint: value.api_key_hint,
            env_vars: value.env_vars,
            secret_env_keys: value.secret_env_keys,
            acp_registry_id: value.acp_registry_id,
            custom_command: value.custom_command,
            custom_args: value.custom_args,
            default_model_id: value.default_model_id,
            custom_models: value.custom_models.into_iter().map(Into::into).collect(),
            enabled: value.enabled,
            is_default_for_workspace_ai: value.is_default_for_workspace_ai,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}

/// Descriptor for one built-in CLI harness shipped alongside Macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuiltInHarnessDescriptor {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub cli_binary: String,
    pub default_protocol: ApiProtocol,
    pub auth_hint: String,
    pub supports_custom_endpoint: bool,
}

impl From<domain::BuiltInHarnessDescriptor> for BuiltInHarnessDescriptor {
    fn from(value: domain::BuiltInHarnessDescriptor) -> Self {
        Self {
            id: value.id,
            display_name: value.display_name,
            description: value.description,
            cli_binary: value.cli_binary,
            default_protocol: value.default_protocol.into(),
            auth_hint: value.auth_hint,
            supports_custom_endpoint: value.supports_custom_endpoint,
        }
    }
}

/// Response returned by `GET /providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListProvidersResponse {
    pub built_in_harnesses: Vec<BuiltInHarnessDescriptor>,
    pub instances: Vec<ProviderInstanceView>,
}

impl From<domain::ListProvidersResponse> for ListProvidersResponse {
    fn from(value: domain::ListProvidersResponse) -> Self {
        Self {
            built_in_harnesses: value
                .built_in_harnesses
                .into_iter()
                .map(Into::into)
                .collect(),
            instances: value.instances.into_iter().map(Into::into).collect(),
        }
    }
}

/// Input payload to create a new provider instance.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateProviderInstance {
    #[serde(default)]
    pub slug: Option<String>,
    pub display_name: String,
    pub provider_kind: ProviderKind,
    #[serde(default)]
    pub harness: Option<HarnessKind>,
    #[serde(default)]
    pub api_protocol: Option<ApiProtocol>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub secret_env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub acp_registry_id: Option<String>,
    #[serde(default)]
    pub custom_command: Option<String>,
    #[serde(default)]
    pub custom_args: Vec<String>,
    #[serde(default)]
    pub default_model_id: Option<String>,
    #[serde(default)]
    pub custom_models: Vec<ProviderModelOption>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub is_default_for_workspace_ai: bool,
}

impl From<CreateProviderInstance> for domain::CreateProviderInstance {
    fn from(value: CreateProviderInstance) -> Self {
        Self {
            slug: value.slug,
            display_name: value.display_name,
            provider_kind: value.provider_kind.into(),
            harness: value.harness.map(Into::into),
            api_protocol: value.api_protocol.map(Into::into),
            base_url: value.base_url,
            api_key: value.api_key,
            env_vars: value.env_vars,
            secret_env_vars: value.secret_env_vars,
            acp_registry_id: value.acp_registry_id,
            custom_command: value.custom_command,
            custom_args: value.custom_args,
            default_model_id: value.default_model_id,
            custom_models: value.custom_models.into_iter().map(Into::into).collect(),
            enabled: value.enabled,
            is_default_for_workspace_ai: value.is_default_for_workspace_ai,
        }
    }
}

/// Partial update payload for `PATCH /providers/{id}`.
#[derive(Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProviderInstance {
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub provider_kind: Option<ProviderKind>,
    #[serde(default)]
    pub harness: Option<HarnessKind>,
    #[serde(default)]
    pub api_protocol: Option<ApiProtocol>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub clear_base_url: bool,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub clear_api_key: bool,
    #[serde(default)]
    pub env_vars: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub secret_env_vars: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub remove_secret_env_keys: Option<Vec<String>>,
    #[serde(default)]
    pub acp_registry_id: Option<String>,
    #[serde(default)]
    pub custom_command: Option<String>,
    #[serde(default)]
    pub custom_args: Option<Vec<String>>,
    #[serde(default)]
    pub default_model_id: Option<String>,
    #[serde(default)]
    pub custom_models: Option<Vec<ProviderModelOption>>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub is_default_for_workspace_ai: Option<bool>,
}

impl From<UpdateProviderInstance> for domain::UpdateProviderInstance {
    fn from(value: UpdateProviderInstance) -> Self {
        Self {
            slug: value.slug,
            display_name: value.display_name,
            provider_kind: value.provider_kind.map(Into::into),
            harness: value.harness.map(Into::into),
            api_protocol: value.api_protocol.map(Into::into),
            base_url: value.base_url,
            clear_base_url: value.clear_base_url,
            api_key: value.api_key,
            clear_api_key: value.clear_api_key,
            env_vars: value.env_vars,
            secret_env_vars: value.secret_env_vars,
            remove_secret_env_keys: value.remove_secret_env_keys,
            acp_registry_id: value.acp_registry_id,
            custom_command: value.custom_command,
            custom_args: value.custom_args,
            default_model_id: value.default_model_id,
            custom_models: value
                .custom_models
                .map(|models| models.into_iter().map(Into::into).collect()),
            enabled: value.enabled,
            is_default_for_workspace_ai: value.is_default_for_workspace_ai,
        }
    }
}

/// Request payload for `POST /providers/discover-models` (unsaved provider).
#[derive(Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverModelsInput {
    pub base_url: String,
    pub api_protocol: ApiProtocol,
    #[serde(default)]
    pub api_key: Option<String>,
}

impl From<DiscoverModelsInput> for domain::DiscoverModelsInput {
    fn from(value: DiscoverModelsInput) -> Self {
        Self {
            base_url: value.base_url,
            api_protocol: value.api_protocol.into(),
            api_key: value.api_key,
        }
    }
}

/// One model discovered from a provider's `/models` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModelOption {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

impl From<domain::DiscoveredModelOption> for DiscoveredModelOption {
    fn from(value: domain::DiscoveredModelOption) -> Self {
        Self {
            id: value.id,
            display_name: value.display_name,
            owned_by: value.owned_by,
        }
    }
}

/// Response payload for model discovery endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModelsResponse {
    pub endpoint: String,
    pub protocol: ApiProtocol,
    pub models: Vec<DiscoveredModelOption>,
}

impl From<domain::DiscoveredModelsResponse> for DiscoveredModelsResponse {
    fn from(value: domain::DiscoveredModelsResponse) -> Self {
        Self {
            endpoint: value.endpoint,
            protocol: value.protocol.into(),
            models: value.models.into_iter().map(Into::into).collect(),
        }
    }
}

/// One agent entry in the ACP Registry catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryAgentSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default)]
    pub distributions: Vec<String>,
}

impl From<domain::AcpRegistryAgentSummary> for AcpRegistryAgentSummary {
    fn from(value: domain::AcpRegistryAgentSummary) -> Self {
        Self {
            id: value.id,
            name: value.name,
            version: value.version,
            description: value.description,
            repository: value.repository,
            website: value.website,
            icon: value.icon,
            license: value.license,
            distributions: value.distributions,
        }
    }
}

/// Response returned by `GET /providers/acp-registry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryCatalogResponse {
    pub version: String,
    pub agents: Vec<AcpRegistryAgentSummary>,
}

impl From<domain::AcpRegistryCatalogResponse> for AcpRegistryCatalogResponse {
    fn from(value: domain::AcpRegistryCatalogResponse) -> Self {
        Self {
            version: value.version,
            agents: value.agents.into_iter().map(Into::into).collect(),
        }
    }
}
