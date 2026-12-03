//! Domain models for user AI provider configurations, built-in harness
//! metadata, secret containers, and harness environment resolution.

#[cfg(test)]
mod test;

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Maximum number of provider instances a single user may create.
pub const MAX_INSTANCES_PER_USER: usize = 100;

/// Maximum length of a provider slug.
pub const MAX_SLUG_LEN: usize = 64;

/// Maximum character length of a provider display name.
pub const MAX_DISPLAY_NAME_CHARS: usize = 120;

/// Errors returned by provider configuration domain operations.
#[derive(Debug, thiserror::Error)]
pub enum ProviderConfigError {
    /// The supplied or derived slug is not valid lowercase kebab/snake ASCII.
    #[error("provider slug `{0}` is invalid: use 1-64 lowercase letters, digits, `-`, or `_`")]
    InvalidSlug(String),
    /// The display name is empty or exceeds the character limit.
    #[error("display name must be between 1 and {MAX_DISPLAY_NAME_CHARS} characters")]
    InvalidDisplayName,
    /// The supplied base URL is not a valid `http://` or `https://` URL with a host.
    #[error("invalid base URL: {0}")]
    InvalidBaseUrl(&'static str),
    /// The harness configuration is missing required fields.
    #[error("invalid harness configuration: {0}")]
    InvalidHarness(&'static str),
    /// An environment variable key is empty or contains invalid characters.
    #[error("invalid environment variable name `{0}`")]
    InvalidEnvVarKey(String),
    /// A custom model option has an empty model identifier.
    #[error("model id must not be empty")]
    InvalidModelId,
    /// The user has reached the per-user provider instance limit.
    #[error("maximum number of provider instances ({limit}) reached")]
    TooManyInstances {
        /// Configured per-user instance limit.
        limit: usize,
    },
    /// Another provider instance owned by the same user already uses this slug.
    #[error("a provider with slug `{0}` already exists")]
    DuplicateSlug(String),
    /// The requested provider instance does not exist or belongs to another user.
    #[error("provider instance not found")]
    NotFound,
    /// Model discovery was requested on an instance without a base URL.
    #[error("provider instance has no base URL configured for model discovery")]
    MissingBaseUrl,
    /// Model discovery was blocked by SSRF protections.
    #[error("model discovery target is not allowed: {0}")]
    DiscoveryBlocked(&'static str),
    /// Upstream provider rejected the supplied credentials during discovery.
    #[error("provider rejected credentials during model discovery (HTTP {status})")]
    DiscoveryRejected {
        /// Upstream HTTP status code (401 or 403).
        status: u16,
    },
    /// Upstream model discovery failed.
    #[error("model discovery failed: {0}")]
    DiscoveryFailed(String),
    /// Secret encryption or decryption failed.
    #[error("provider secret encryption operation failed")]
    Cipher,
    /// Database persistence failed.
    #[error("provider storage operation failed")]
    Storage(rootcause::Report),
    /// Unexpected internal error.
    #[error("internal provider configuration error")]
    Internal(rootcause::Report),
}

/// High-level category of a configured AI provider instance.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    ToSchema,
    strum::Display,
    strum::EnumString,
    strum::AsRefStr,
)]
pub enum ProviderKind {
    /// Built-in Anthropic Claude Code CLI harness.
    #[serde(rename = "claude-code")]
    #[strum(to_string = "claude-code")]
    ClaudeCode,
    /// Built-in Google Antigravity CLI (`agy acp`) harness.
    #[serde(rename = "antigravity")]
    #[strum(to_string = "antigravity")]
    Antigravity,
    /// Built-in OpenAI Codex CLI harness.
    #[serde(rename = "codex")]
    #[strum(to_string = "codex")]
    Codex,
    /// Built-in OpenCode CLI harness.
    #[serde(rename = "opencode", alias = "open-code")]
    #[strum(to_string = "opencode", serialize = "open-code")]
    OpenCode,
    /// Built-in Hermes CLI harness.
    #[serde(rename = "hermes")]
    #[strum(to_string = "hermes")]
    Hermes,
    /// Built-in Pi CLI harness.
    #[serde(rename = "pi")]
    #[strum(to_string = "pi")]
    Pi,
    /// Built-in Cursor agent harness.
    #[serde(rename = "cursor")]
    #[strum(to_string = "cursor")]
    Cursor,
    /// Agent installed from the official ACP Registry.
    #[serde(rename = "acp-registry")]
    #[strum(to_string = "acp-registry")]
    AcpRegistry,
    /// User-supplied custom provider URL and API key endpoint.
    #[serde(rename = "custom-provider")]
    #[strum(to_string = "custom-provider")]
    CustomProvider,
}

/// Which ACP harness launches for a configured provider.
///
/// Defaults to [`HarnessKind::ClaudeCode`] whenever omitted. Accepts either a
/// tagged object (`{ "kind": "claude-code" }`) or string shorthand
/// (`"claude-code"`) on deserialization to match `macrod`'s wire format.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum HarnessKind {
    /// Claude Code CLI (`claude`). Default harness for custom providers.
    #[default]
    ClaudeCode,
    /// Antigravity CLI (`agy acp`).
    Antigravity,
    /// OpenAI Codex CLI (`codex`).
    Codex,
    /// OpenCode CLI (`opencode`).
    #[serde(rename = "opencode")]
    OpenCode,
    /// Hermes CLI (`hermes`).
    Hermes,
    /// Pi CLI (`pi`).
    Pi,
    /// Agent sourced from the official ACP Registry.
    AcpRegistry {
        /// Registry agent identifier (e.g. `antigravity-acp`, `goose`).
        #[serde(rename = "agent_id", alias = "agentId")]
        agent_id: String,
    },
    /// User-supplied custom ACP executable and arguments.
    CustomAcp {
        /// Executable command or path.
        command: String,
        /// CLI arguments passed to `command`.
        #[serde(default)]
        args: Vec<String>,
    },
}

impl HarnessKind {
    /// Resolve the default harness for a newly created provider when the
    /// caller omits `harness`.
    ///
    /// Custom providers always default to [`HarnessKind::ClaudeCode`].
    #[must_use]
    pub fn default_for_provider(
        kind: ProviderKind,
        acp_registry_id: Option<&str>,
        custom_command: Option<&str>,
        custom_args: &[String],
    ) -> Self {
        match kind {
            ProviderKind::ClaudeCode | ProviderKind::CustomProvider => Self::ClaudeCode,
            ProviderKind::Antigravity => Self::Antigravity,
            ProviderKind::Codex => Self::Codex,
            ProviderKind::OpenCode => Self::OpenCode,
            ProviderKind::Hermes => Self::Hermes,
            ProviderKind::Pi => Self::Pi,
            ProviderKind::Cursor => {
                if let Some(cmd) = custom_command.map(str::trim).filter(|c| !c.is_empty()) {
                    Self::CustomAcp {
                        command: cmd.to_owned(),
                        args: custom_args.to_vec(),
                    }
                } else {
                    Self::ClaudeCode
                }
            }
            ProviderKind::AcpRegistry => {
                if let Some(agent_id) = acp_registry_id.map(str::trim).filter(|id| !id.is_empty()) {
                    Self::AcpRegistry {
                        agent_id: agent_id.to_owned(),
                    }
                } else {
                    Self::ClaudeCode
                }
            }
        }
    }

    /// Validate that tagged variants carry non-empty required metadata.
    pub fn validate(&self) -> Result<(), ProviderConfigError> {
        match self {
            Self::AcpRegistry { agent_id } if agent_id.trim().is_empty() => {
                Err(ProviderConfigError::InvalidHarness(
                    "acp-registry harness requires a non-empty agent_id",
                ))
            }
            Self::CustomAcp { command, .. } if command.trim().is_empty() => {
                Err(ProviderConfigError::InvalidHarness(
                    "custom-acp harness requires a non-empty command",
                ))
            }
            _ => Ok(()),
        }
    }
}

impl<'de> Deserialize<'de> for HarnessKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "kebab-case")]
        enum Tagged {
            ClaudeCode,
            Antigravity,
            Codex,
            #[serde(rename = "opencode", alias = "open-code")]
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

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Shorthand(String),
            Tagged(Tagged),
        }

        match Wire::deserialize(deserializer)? {
            Wire::Shorthand(name) => match name.as_str() {
                "claude-code" | "claude_code" | "claude" => Ok(Self::ClaudeCode),
                "antigravity" | "agy" => Ok(Self::Antigravity),
                "codex" => Ok(Self::Codex),
                "opencode" | "open-code" | "open_code" => Ok(Self::OpenCode),
                "hermes" => Ok(Self::Hermes),
                "pi" => Ok(Self::Pi),
                other => Err(serde::de::Error::custom(format!(
                    "unknown harness `{other}`; expected claude-code, antigravity, codex, opencode, hermes, pi, or a tagged acp-registry/custom-acp object"
                ))),
            },
            Wire::Tagged(tagged) => Ok(match tagged {
                Tagged::ClaudeCode => Self::ClaudeCode,
                Tagged::Antigravity => Self::Antigravity,
                Tagged::Codex => Self::Codex,
                Tagged::OpenCode => Self::OpenCode,
                Tagged::Hermes => Self::Hermes,
                Tagged::Pi => Self::Pi,
                Tagged::AcpRegistry { agent_id } => Self::AcpRegistry { agent_id },
                Tagged::CustomAcp { command, args } => Self::CustomAcp { command, args },
            }),
        }
    }
}

/// Wire API protocol spoken by a provider endpoint.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    ToSchema,
    strum::Display,
    strum::EnumString,
    strum::AsRefStr,
)]
pub enum ApiProtocol {
    /// Anthropic Messages API (`/v1/messages`).
    #[serde(rename = "anthropic")]
    #[strum(to_string = "anthropic")]
    Anthropic,
    /// OpenAI-compatible Chat Completions API (`/v1/chat/completions`).
    #[serde(
        rename = "openai-compatible",
        alias = "open-ai-compatible",
        alias = "openai_compatible",
        alias = "openai"
    )]
    #[strum(
        to_string = "openai-compatible",
        serialize = "open-ai-compatible",
        serialize = "openai_compatible",
        serialize = "openai"
    )]
    OpenAiCompatible,
    /// OpenAI Responses API (`/v1/responses`).
    #[serde(
        rename = "openai-responses",
        alias = "open-ai-responses",
        alias = "openai_responses"
    )]
    #[strum(
        to_string = "openai-responses",
        serialize = "open-ai-responses",
        serialize = "openai_responses"
    )]
    OpenAiResponses,
    /// Google Gemini GenerateContent API (`/v1beta/models/...`).
    #[serde(rename = "google", alias = "gemini")]
    #[strum(to_string = "google", serialize = "gemini")]
    Google,
}

impl ApiProtocol {
    /// Choose the natural API protocol when the caller omits `api_protocol`.
    #[must_use]
    pub fn default_for_harness(harness: &HarnessKind) -> Self {
        match harness {
            HarnessKind::ClaudeCode => Self::Anthropic,
            HarnessKind::Antigravity => Self::Google,
            HarnessKind::Codex => Self::OpenAiResponses,
            HarnessKind::OpenCode
            | HarnessKind::Hermes
            | HarnessKind::Pi
            | HarnessKind::AcpRegistry { .. }
            | HarnessKind::CustomAcp { .. } => Self::OpenAiCompatible,
        }
    }

    /// Official default API base URL for this protocol when the user leaves
    /// `base_url` unset.
    #[must_use]
    pub const fn default_base_url(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::OpenAiCompatible | Self::OpenAiResponses => "https://api.openai.com/v1",
            Self::Google => "https://generativelanguage.googleapis.com",
        }
    }
}

/// One model option configured on a provider instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelOption {
    /// Wire model identifier (e.g. `claude-sonnet-4-5`, `gpt-5.2`).
    pub id: String,
    /// Optional human-friendly label shown in the model picker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Safe public view of a stored provider instance.
///
/// Never contains plaintext API keys or secret environment variable values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInstanceView {
    /// Stable UUIDv7 identifier.
    pub id: Uuid,
    /// Per-user unique lowercase slug (used as `<slug>/<model-id>` routing prefix).
    pub slug: String,
    /// User-facing display name.
    pub display_name: String,
    /// Provider category.
    pub provider_kind: ProviderKind,
    /// ACP harness used to run this provider on paired daemons.
    pub harness: HarnessKind,
    /// Wire API protocol spoken by the provider endpoint.
    pub api_protocol: ApiProtocol,
    /// Optional custom endpoint base URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Whether an API key is stored for this instance.
    pub has_api_key: bool,
    /// Masked API key hint (e.g. `••••abcd`), never the full secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_hint: Option<String>,
    /// Non-secret environment variables merged into the harness environment.
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    /// Sorted names of encrypted secret environment variables (values omitted).
    #[serde(default)]
    pub secret_env_keys: Vec<String>,
    /// ACP Registry agent ID, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_registry_id: Option<String>,
    /// Custom ACP command executable, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_command: Option<String>,
    /// Custom ACP command arguments.
    #[serde(default)]
    pub custom_args: Vec<String>,
    /// Default model ID selected for this provider instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model_id: Option<String>,
    /// Manually added or discovered model options saved on this instance.
    #[serde(default)]
    pub custom_models: Vec<ProviderModelOption>,
    /// Whether this provider instance is enabled.
    pub enabled: bool,
    /// Whether this instance serves as the default provider for workspace AI
    /// (`@Macro` chat, inline AI, routines) when no explicit provider is matched.
    pub is_default_for_workspace_ai: bool,
    /// Creation timestamp.
    pub created_at: DateTime<Utc>,
    /// Last modification timestamp.
    pub updated_at: DateTime<Utc>,
}

/// Plaintext secrets held transiently in memory with redacted `Debug` output
/// and automatic zeroize-on-drop.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProviderSecrets {
    /// Optional plaintext API key.
    pub api_key: Option<Zeroizing<String>>,
    /// Encrypted-at-rest secret environment variable overrides.
    pub secret_env_vars: BTreeMap<String, Zeroizing<String>>,
}

impl ProviderSecrets {
    /// Returns `true` when neither an API key nor any secret env var is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.api_key.is_none() && self.secret_env_vars.is_empty()
    }

    /// Masked preview hint for `api_key` (last 4 characters when at least 8
    /// characters long, otherwise `"••••"`). Never exposes the full secret.
    #[must_use]
    pub fn api_key_hint(&self) -> Option<String> {
        let key = self.api_key.as_deref()?;
        Some(mask_api_key(key))
    }

    /// Sorted names of all configured secret environment variables.
    #[must_use]
    pub fn secret_env_keys(&self) -> Vec<String> {
        self.secret_env_vars.keys().cloned().collect()
    }
}

impl fmt::Debug for ProviderSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys: Vec<&str> = self.secret_env_vars.keys().map(String::as_str).collect();
        f.debug_struct("ProviderSecrets")
            .field("has_api_key", &self.api_key.is_some())
            .field("secret_env_keys", &keys)
            .finish()
    }
}

/// A provider instance paired with its decrypted secrets for immediate
/// execution or TLS runtime sync.
#[derive(Clone, PartialEq, Eq)]
pub struct DecryptedProviderInstance {
    /// Public metadata view.
    pub instance: ProviderInstanceView,
    /// Decrypted secret payload (redacted in `Debug`, zeroized on drop).
    pub secrets: ProviderSecrets,
}

impl fmt::Debug for DecryptedProviderInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecryptedProviderInstance")
            .field("instance", &self.instance)
            .field("secrets", &self.secrets)
            .finish()
    }
}

/// Encrypted secret blob stored on a `user_provider_instances` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptedProviderSecrets {
    /// Authenticated ciphertext bytes (KMS ciphertext or local nonce+AES-GCM blob).
    pub ciphertext: Vec<u8>,
    /// Encryption format version (`1` = AWS KMS direct, `2` = local AES-256-GCM).
    pub encryption_version: i16,
    /// KMS key ARN/ID or local key identifier.
    pub kms_key_id: String,
}

/// Persisted row representation exchanged between the domain service and the
/// repository port. Never carries plaintext secrets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredProviderInstance {
    /// Owning Macro user identifier.
    pub user_id: String,
    /// Public view fields.
    pub view: ProviderInstanceView,
    /// Optional encrypted secrets blob.
    pub encrypted_secrets: Option<EncryptedProviderSecrets>,
}

/// Descriptor for one built-in CLI harness shipped alongside Macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuiltInHarnessDescriptor {
    /// Harness identifier (e.g. `claude-code`, `antigravity`).
    pub id: String,
    /// Human-friendly harness name.
    pub display_name: String,
    /// Concise summary shown in provider settings.
    pub description: String,
    /// CLI executable name on `PATH`.
    pub cli_binary: String,
    /// Default wire API protocol used with this harness.
    pub default_protocol: ApiProtocol,
    /// Short note describing how the harness authenticates.
    pub auth_hint: String,
    /// Whether this harness accepts custom base URL and API key overrides.
    pub supports_custom_endpoint: bool,
}

/// Response returned by `GET /providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListProvidersResponse {
    /// Static catalog of built-in CLI harnesses.
    pub built_in_harnesses: Vec<BuiltInHarnessDescriptor>,
    /// User's saved provider instances (secrets redacted).
    pub instances: Vec<ProviderInstanceView>,
}

/// Input payload to create a new provider instance.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateProviderInstance {
    /// Optional slug; auto-generated from `display_name` when omitted.
    #[serde(default)]
    pub slug: Option<String>,
    /// Display name (1..=120 chars).
    pub display_name: String,
    /// Provider kind.
    pub provider_kind: ProviderKind,
    /// Optional harness override. Defaults to `claude-code` for custom providers.
    #[serde(default)]
    pub harness: Option<HarnessKind>,
    /// Optional API protocol override. Defaults based on `harness`.
    #[serde(default)]
    pub api_protocol: Option<ApiProtocol>,
    /// Optional custom endpoint URL.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Optional plaintext API key (encrypted before persistence).
    #[serde(default)]
    pub api_key: Option<String>,
    /// Non-secret environment variables.
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    /// Secret environment variables (encrypted before persistence).
    #[serde(default)]
    pub secret_env_vars: BTreeMap<String, String>,
    /// Optional ACP Registry agent ID.
    #[serde(default)]
    pub acp_registry_id: Option<String>,
    /// Optional custom ACP command.
    #[serde(default)]
    pub custom_command: Option<String>,
    /// Optional custom ACP arguments.
    #[serde(default)]
    pub custom_args: Vec<String>,
    /// Optional default model ID.
    #[serde(default)]
    pub default_model_id: Option<String>,
    /// Optional list of configured models.
    #[serde(default)]
    pub custom_models: Vec<ProviderModelOption>,
    /// Whether the instance starts enabled (defaults to `true`).
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Whether this instance becomes the user's default workspace AI provider.
    #[serde(default)]
    pub is_default_for_workspace_ai: bool,
}

impl fmt::Debug for CreateProviderInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secret_keys: Vec<&str> = self.secret_env_vars.keys().map(String::as_str).collect();
        f.debug_struct("CreateProviderInstance")
            .field("slug", &self.slug)
            .field("display_name", &self.display_name)
            .field("provider_kind", &self.provider_kind)
            .field("harness", &self.harness)
            .field("api_protocol", &self.api_protocol)
            .field("base_url", &self.base_url)
            .field("has_api_key", &self.api_key.is_some())
            .field("secret_env_keys", &secret_keys)
            .field("enabled", &self.enabled)
            .field(
                "is_default_for_workspace_ai",
                &self.is_default_for_workspace_ai,
            )
            .finish()
    }
}

/// Partial update payload for `PATCH /providers/{id}`.
#[derive(Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProviderInstance {
    /// Updated slug.
    #[serde(default)]
    pub slug: Option<String>,
    /// Updated display name.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Updated provider kind.
    #[serde(default)]
    pub provider_kind: Option<ProviderKind>,
    /// Updated harness (can be switched freely across built-in/registry/custom harnesses).
    #[serde(default)]
    pub harness: Option<HarnessKind>,
    /// Updated API protocol.
    #[serde(default)]
    pub api_protocol: Option<ApiProtocol>,
    /// Updated base URL. Pass `Some("")` or set `clear_base_url: true` to clear.
    #[serde(default)]
    pub base_url: Option<String>,
    /// Explicitly clear the stored `base_url`.
    #[serde(default)]
    pub clear_base_url: bool,
    /// Updated API key. Omit to keep existing key; pass `Some("")` or set
    /// `clear_api_key: true` to remove it.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Explicitly clear the stored API key.
    #[serde(default)]
    pub clear_api_key: bool,
    /// Replace non-secret environment variables when provided.
    #[serde(default)]
    pub env_vars: Option<BTreeMap<String, String>>,
    /// Merge secret environment variables (empty value removes that key).
    #[serde(default)]
    pub secret_env_vars: Option<BTreeMap<String, String>>,
    /// Remove specific secret environment variable keys.
    #[serde(default)]
    pub remove_secret_env_keys: Option<Vec<String>>,
    /// Updated ACP Registry agent ID (empty string clears).
    #[serde(default)]
    pub acp_registry_id: Option<String>,
    /// Updated custom ACP command (empty string clears).
    #[serde(default)]
    pub custom_command: Option<String>,
    /// Updated custom ACP arguments.
    #[serde(default)]
    pub custom_args: Option<Vec<String>>,
    /// Updated default model ID (empty string clears).
    #[serde(default)]
    pub default_model_id: Option<String>,
    /// Updated list of custom model options.
    #[serde(default)]
    pub custom_models: Option<Vec<ProviderModelOption>>,
    /// Enable or disable the provider instance.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Mark or unmark as the user's default workspace AI provider.
    #[serde(default)]
    pub is_default_for_workspace_ai: Option<bool>,
}

impl fmt::Debug for UpdateProviderInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secret_keys: Option<Vec<&str>> = self
            .secret_env_vars
            .as_ref()
            .map(|map| map.keys().map(String::as_str).collect());
        f.debug_struct("UpdateProviderInstance")
            .field("slug", &self.slug)
            .field("display_name", &self.display_name)
            .field("provider_kind", &self.provider_kind)
            .field("harness", &self.harness)
            .field("api_protocol", &self.api_protocol)
            .field("base_url", &self.base_url)
            .field("clear_base_url", &self.clear_base_url)
            .field("has_api_key", &self.api_key.is_some())
            .field("clear_api_key", &self.clear_api_key)
            .field("secret_env_keys", &secret_keys)
            .field("remove_secret_env_keys", &self.remove_secret_env_keys)
            .field("enabled", &self.enabled)
            .field(
                "is_default_for_workspace_ai",
                &self.is_default_for_workspace_ai,
            )
            .finish()
    }
}

/// Request payload for `POST /providers/discover-models` (unsaved provider).
#[derive(Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverModelsInput {
    /// Endpoint base URL to probe.
    pub base_url: String,
    /// Wire API protocol to use when probing.
    pub api_protocol: ApiProtocol,
    /// Optional API key for authenticated `/v1/models` endpoints.
    #[serde(default)]
    pub api_key: Option<String>,
}

impl fmt::Debug for DiscoverModelsInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiscoverModelsInput")
            .field("base_url", &self.base_url)
            .field("api_protocol", &self.api_protocol)
            .field("has_api_key", &self.api_key.is_some())
            .finish()
    }
}

/// One model discovered from a provider's `/models` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModelOption {
    /// Model identifier returned by the upstream endpoint.
    pub id: String,
    /// Optional human-readable display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Optional owner/organization label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

/// Response payload for model discovery endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModelsResponse {
    /// Concrete endpoint URL that answered the discovery probe.
    pub endpoint: String,
    /// Wire API protocol used for discovery.
    pub protocol: ApiProtocol,
    /// Discovered models, deduplicated in upstream order.
    pub models: Vec<DiscoveredModelOption>,
}

/// One agent entry in the ACP Registry catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryAgentSummary {
    /// Stable registry agent ID (e.g. `antigravity-acp`, `claude-acp`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Latest registry version string.
    pub version: String,
    /// Optional description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional source repository URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Optional project website URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    /// Optional icon URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional SPDX license string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    /// Distribution channels supported by this entry (`binary`, `npx`, `uvx`).
    #[serde(default)]
    pub distributions: Vec<String>,
}

/// Response returned by `GET /providers/acp-registry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AcpRegistryCatalogResponse {
    /// Registry index version.
    pub version: String,
    /// Available ACP Registry agents.
    pub agents: Vec<AcpRegistryAgentSummary>,
}

/// Decrypted provider configuration payload synced over TLS to a paired
/// `macrod` daemon via `GET /runtime/providers`.
///
/// Field names align with `coding_agent_worker::providers::ProviderSyncEntry`
/// while carrying pre-resolved harness environment variables.
#[derive(Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeProviderConfig {
    /// Provider slug (matches `macrod` `ProviderSyncEntry.id`).
    pub id: String,
    /// Database UUIDv7 identifier of the instance.
    pub instance_id: Uuid,
    /// Display name.
    pub display_name: String,
    /// Provider kind.
    pub provider_kind: ProviderKind,
    /// ACP harness kind.
    pub harness: HarnessKind,
    /// Wire API protocol.
    pub api_protocol: ApiProtocol,
    /// Optional endpoint base URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Decrypted API key, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Fully resolved environment variables for launching the harness (protocol
    /// defaults + non-secret overrides + decrypted secret overrides).
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    /// Model IDs configured on this provider.
    #[serde(default)]
    pub models: Vec<String>,
    /// Default model ID, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Whether this provider is enabled.
    pub enabled: bool,
    /// Whether this provider is marked as default for workspace AI.
    pub is_default_for_workspace_ai: bool,
}

impl fmt::Debug for RuntimeProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeProviderConfig")
            .field("id", &self.id)
            .field("instance_id", &self.instance_id)
            .field("display_name", &self.display_name)
            .field("provider_kind", &self.provider_kind)
            .field("harness", &self.harness)
            .field("api_protocol", &self.api_protocol)
            .field("base_url", &self.base_url)
            .field("has_api_key", &self.api_key.is_some())
            .field("env_var_keys", &self.env_vars.keys().collect::<Vec<_>>())
            .field("models", &self.models)
            .field("default_model", &self.default_model)
            .field("enabled", &self.enabled)
            .field(
                "is_default_for_workspace_ai",
                &self.is_default_for_workspace_ai,
            )
            .finish()
    }
}

impl From<&DecryptedProviderInstance> for RuntimeProviderConfig {
    fn from(decrypted: &DecryptedProviderInstance) -> Self {
        let mut models = Vec::with_capacity(decrypted.instance.custom_models.len() + 1);
        let mut seen = HashSet::new();
        if let Some(default_model) = &decrypted.instance.default_model_id
            && seen.insert(default_model.clone())
        {
            models.push(default_model.clone());
        }
        for model in &decrypted.instance.custom_models {
            if seen.insert(model.id.clone()) {
                models.push(model.id.clone());
            }
        }
        Self {
            id: decrypted.instance.slug.clone(),
            instance_id: decrypted.instance.id,
            display_name: decrypted.instance.display_name.clone(),
            provider_kind: decrypted.instance.provider_kind,
            harness: decrypted.instance.harness.clone(),
            api_protocol: decrypted.instance.api_protocol,
            base_url: decrypted.instance.base_url.clone(),
            api_key: decrypted
                .secrets
                .api_key
                .as_ref()
                .map(|key| key.as_str().to_owned()),
            env_vars: resolve_harness_env(decrypted),
            models,
            default_model: decrypted.instance.default_model_id.clone(),
            enabled: decrypted.instance.enabled,
            is_default_for_workspace_ai: decrypted.instance.is_default_for_workspace_ai,
        }
    }
}

/// Response returned by `GET /runtime/providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeProvidersResponse {
    /// Active default provider slug, if one is marked as default for workspace AI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_provider: Option<String>,
    /// Enabled provider configurations ready for `macrod` sync.
    pub providers: Vec<RuntimeProviderConfig>,
}

/// Resolved provider target for routing a workspace AI request.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedWorkspaceAiProvider {
    /// Provider slug (`<slug>/<model_id>`).
    pub slug: String,
    /// Full routed model identifier `<slug>/<model_id>`.
    pub routed_model: String,
    /// Wire API protocol.
    pub api_protocol: ApiProtocol,
    /// Resolved base URL (instance `base_url` or protocol default).
    pub base_url: String,
    /// Plaintext API key (empty string when the endpoint needs no key).
    pub api_key: Zeroizing<String>,
}

impl fmt::Debug for ResolvedWorkspaceAiProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedWorkspaceAiProvider")
            .field("slug", &self.slug)
            .field("routed_model", &self.routed_model)
            .field("api_protocol", &self.api_protocol)
            .field("base_url", &self.base_url)
            .field("has_api_key", &(!self.api_key.is_empty()))
            .finish()
    }
}

pub use super::helpers::{
    built_in_harnesses, mask_api_key, normalize_custom_models, normalize_slug_from_display_name,
    resolve_harness_env, validate_base_url, validate_display_name, validate_env_var_key,
    validate_slug,
};

fn default_true() -> bool {
    true
}
