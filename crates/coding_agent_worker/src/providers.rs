//! T3 Code-style multi-instance provider configurations, harness routing,
//! environment variable resolution, and live model discovery.
//!
//! Each configured provider (`[[providers]]` in `macrod.toml`) pairs an
//! optional custom endpoint URL and API key with a selectable ACP harness.
//! When a user defines a custom provider without explicitly choosing a harness,
//! it defaults to [`HarnessKind::ClaudeCode`].

#[cfg(test)]
mod test;

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use zeroize::Zeroizing;

use crate::acp_registry;
use crate::config::Harness;
use crate::tui::agent_catalog::{self, AdapterInstall, AgentKind, Availability, CommandLookup};

/// Anthropic API version header sent when probing Anthropic-compatible endpoints.
const ANTHROPIC_VERSION: &str = "2023-06-01";

const DISCOVERY_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DISCOVERY_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Errors returned while validating, resolving, or probing provider configs.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider id `{id}` is invalid: use lowercase letters, digits, `-`, and `_`")]
    InvalidId { id: String },
    #[error("duplicate provider id `{id}`")]
    DuplicateId { id: String },
    #[error("provider `{id}` must have a non-empty display name")]
    EmptyDisplayName { id: String },
    #[error("provider `{id}` has invalid base_url `{url}`: {reason}")]
    InvalidBaseUrl {
        id: String,
        url: String,
        reason: &'static str,
    },
    #[error("provider `{id}` has an invalid harness configuration: {reason}")]
    InvalidHarness { id: String, reason: &'static str },
    #[error("active provider `{id}` was not found in [[providers]]")]
    NotFound { id: String },
    #[error("provider `{id}` is disabled")]
    Disabled { id: String },
    #[error("harness `{harness}` is not installed (missing: {missing})")]
    HarnessUnavailable {
        harness: &'static str,
        missing: String,
    },
    #[error(
        "ACP Registry agent `{agent_id}` is not installed; run `macrod registry install {agent_id}`"
    )]
    RegistryAgentNotInstalled { agent_id: String },
    #[error("could not build HTTP client: {0}")]
    HttpClient(#[source] reqwest::Error),
    #[error("model discovery request to `{endpoint}` failed: {source}")]
    Http {
        endpoint: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("model discovery endpoint `{endpoint}` rejected credentials (HTTP {status})")]
    Unauthorized { endpoint: String, status: u16 },
    #[error("model discovery failed for `{base_url}`: {details}")]
    DiscoveryFailed { base_url: String, details: String },
}

/// Plaintext API key held in memory with redacted `Debug` output and zeroize on drop.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretApiKey(Zeroizing<String>);

impl SecretApiKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Masked hint for UI display (last 4 chars when long enough, never the full secret).
    pub fn preview(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() >= 8 {
            let suffix: String = chars[chars.len() - 4..].iter().collect();
            format!("••••{suffix}")
        } else {
            "••••".to_owned()
        }
    }
}

impl fmt::Debug for SecretApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("\"[REDACTED]\"")
    }
}

/// Which ACP harness launches for a configured provider.
///
/// Defaults to [`HarnessKind::ClaudeCode`] whenever omitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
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
        agent_id: String,
    },
    CustomAcp {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
}

impl HarnessKind {
    /// Matching built-in preset kind, if this harness is a first-class preset.
    pub fn agent_kind(&self) -> Option<AgentKind> {
        match self {
            Self::ClaudeCode => Some(AgentKind::ClaudeCode),
            Self::Antigravity => Some(AgentKind::Antigravity),
            Self::Codex => Some(AgentKind::Codex),
            Self::OpenCode => Some(AgentKind::OpenCode),
            Self::Hermes => Some(AgentKind::Hermes),
            Self::Pi => Some(AgentKind::Pi),
            Self::AcpRegistry { .. } | Self::CustomAcp { .. } => None,
        }
    }
}

/// Accepts either shorthand strings (`"claude-code"`, `"antigravity"`, ...) or
/// internally tagged objects (`{ "kind": "acp-registry", "agent_id": "..." }`).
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

/// Wire API protocol spoken by a custom provider endpoint.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    strum::Display,
    strum::EnumString,
    strum::AsRefStr,
)]
pub enum ApiProtocol {
    #[serde(rename = "anthropic")]
    #[strum(to_string = "anthropic")]
    Anthropic,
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
    #[serde(rename = "google", alias = "gemini")]
    #[strum(to_string = "google", serialize = "gemini")]
    Google,
}

impl ApiProtocol {
    /// Choose the natural API protocol when the user does not specify one.
    pub fn default_for_harness(harness: &HarnessKind) -> Self {
        match harness {
            HarnessKind::ClaudeCode => Self::Anthropic,
            HarnessKind::Antigravity => Self::Google,
            HarnessKind::Codex
            | HarnessKind::OpenCode
            | HarnessKind::Hermes
            | HarnessKind::Pi
            | HarnessKind::AcpRegistry { .. }
            | HarnessKind::CustomAcp { .. } => Self::OpenAiCompatible,
        }
    }
}

/// One configured provider instance (`[[providers]]` in `macrod.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderInstanceConfig {
    pub id: String,
    pub display_name: String,
    pub harness: HarnessKind,
    pub api_protocol: ApiProtocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<SecretApiKey>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProviderInstanceConfig {
    id: String,
    #[serde(alias = "displayName")]
    display_name: String,
    #[serde(default)]
    harness: HarnessKind,
    #[serde(default, alias = "apiProtocol")]
    api_protocol: Option<ApiProtocol>,
    #[serde(default, alias = "baseUrl")]
    base_url: Option<String>,
    #[serde(default, alias = "apiKey")]
    api_key: Option<SecretApiKey>,
    #[serde(default, alias = "envVars")]
    env_vars: BTreeMap<String, String>,
    #[serde(default)]
    models: Vec<String>,
    #[serde(default, alias = "defaultModel")]
    default_model: Option<String>,
    #[serde(default = "default_true")]
    enabled: bool,
}

impl<'de> Deserialize<'de> for ProviderInstanceConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawProviderInstanceConfig::deserialize(deserializer)?;
        let api_protocol = raw
            .api_protocol
            .unwrap_or_else(|| ApiProtocol::default_for_harness(&raw.harness));
        let api_key = raw.api_key.filter(|key| !key.as_str().is_empty());
        let base_url = raw
            .base_url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty());
        Ok(Self {
            id: raw.id,
            display_name: raw.display_name,
            harness: raw.harness,
            api_protocol,
            base_url,
            api_key,
            env_vars: raw.env_vars,
            models: raw.models,
            default_model: raw.default_model,
            enabled: raw.enabled,
        })
    }
}

impl ProviderInstanceConfig {
    /// Validate provider id, display name, optional HTTP(S) base URL, and harness spec.
    pub fn validate(&self) -> Result<(), ProviderError> {
        if !lazy_regex::regex_is_match!(r"^[a-z0-9][a-z0-9_-]{0,63}$", &self.id) {
            return Err(ProviderError::InvalidId {
                id: self.id.clone(),
            });
        }
        if self.display_name.trim().is_empty() {
            return Err(ProviderError::EmptyDisplayName {
                id: self.id.clone(),
            });
        }
        if let Some(base_url) = &self.base_url {
            validate_provider_url(&self.id, base_url)?;
        }
        match &self.harness {
            HarnessKind::AcpRegistry { agent_id } if agent_id.trim().is_empty() => {
                return Err(ProviderError::InvalidHarness {
                    id: self.id.clone(),
                    reason: "acp-registry harness requires a non-empty agent_id",
                });
            }
            HarnessKind::CustomAcp { command, .. } if command.trim().is_empty() => {
                return Err(ProviderError::InvalidHarness {
                    id: self.id.clone(),
                    reason: "custom-acp harness requires a non-empty command",
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Build a redacted summary safe to return over stdout/IPC without leaking `api_key`.
    pub fn summary(&self) -> ProviderSummary {
        ProviderSummary {
            id: self.id.clone(),
            display_name: self.display_name.clone(),
            harness: self.harness.clone(),
            api_protocol: self.api_protocol,
            base_url: self.base_url.clone(),
            has_api_key: self.api_key.is_some(),
            api_key_preview: self.api_key.as_ref().map(SecretApiKey::preview),
            env_vars: self.env_vars.clone(),
            models: self.models.clone(),
            default_model: self.default_model.clone(),
            enabled: self.enabled,
        }
    }
}

/// Redacted view of a provider configuration emitted by `macrod providers list/set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProviderSummary {
    pub id: String,
    pub display_name: String,
    pub harness: HarnessKind,
    pub api_protocol: ApiProtocol,
    pub base_url: Option<String>,
    pub has_api_key: bool,
    pub api_key_preview: Option<String>,
    pub env_vars: BTreeMap<String, String>,
    pub models: Vec<String>,
    pub default_model: Option<String>,
    pub enabled: bool,
}

/// JSON output of `macrod providers list` and `macrod providers set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProvidersListOutput {
    pub active_provider: Option<String>,
    pub providers: Vec<ProviderSummary>,
}

/// Input entry accepted by `macrod providers set` over stdin.
///
/// Leaving `api_key` absent preserves an existing provider's stored key;
/// sending `api_key: ""` or `clear_api_key: true` clears it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSyncEntry {
    pub id: String,
    #[serde(alias = "displayName")]
    pub display_name: String,
    #[serde(default)]
    pub harness: HarnessKind,
    #[serde(default, alias = "apiProtocol")]
    pub api_protocol: Option<ApiProtocol>,
    #[serde(default, alias = "baseUrl")]
    pub base_url: Option<String>,
    #[serde(default, alias = "apiKey")]
    pub api_key: Option<String>,
    #[serde(default, alias = "clearApiKey")]
    pub clear_api_key: bool,
    #[serde(default, alias = "envVars")]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default, alias = "defaultModel")]
    pub default_model: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Stdin JSON payload accepted by `macrod providers set`.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum ProvidersSyncPayload {
    Object {
        #[serde(default, alias = "activeProvider")]
        active_provider: Option<String>,
        providers: Vec<ProviderSyncEntry>,
    },
    List(Vec<ProviderSyncEntry>),
}

/// Merge incoming sync payload with existing saved providers (preserving
/// unchanged API keys) and validate the complete set.
pub fn merge_and_validate_providers(
    existing_active: Option<&str>,
    existing: &[ProviderInstanceConfig],
    payload: ProvidersSyncPayload,
) -> Result<(Option<String>, Vec<ProviderInstanceConfig>), ProviderError> {
    let existing_by_id: BTreeMap<&str, &ProviderInstanceConfig> = existing
        .iter()
        .map(|provider| (provider.id.as_str(), provider))
        .collect();

    let (requested_active, entries) = match payload {
        ProvidersSyncPayload::Object {
            active_provider,
            providers,
        } => (
            active_provider
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty()),
            providers,
        ),
        ProvidersSyncPayload::List(providers) => (existing_active.map(str::to_owned), providers),
    };

    let mut seen_ids = HashSet::new();
    let mut merged = Vec::with_capacity(entries.len());

    for entry in entries {
        if !seen_ids.insert(entry.id.clone()) {
            return Err(ProviderError::DuplicateId { id: entry.id });
        }

        let api_key = if entry.clear_api_key {
            None
        } else {
            match entry.api_key {
                Some(key) if key.is_empty() => None,
                Some(key) => Some(SecretApiKey::new(key)),
                None => existing_by_id
                    .get(entry.id.as_str())
                    .and_then(|previous| previous.api_key.clone()),
            }
        };

        let api_protocol = entry
            .api_protocol
            .unwrap_or_else(|| ApiProtocol::default_for_harness(&entry.harness));
        let base_url = entry
            .base_url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty());

        let provider = ProviderInstanceConfig {
            id: entry.id,
            display_name: entry.display_name,
            harness: entry.harness,
            api_protocol,
            base_url,
            api_key,
            env_vars: entry.env_vars,
            models: entry.models,
            default_model: entry.default_model,
            enabled: entry.enabled,
        };
        provider.validate()?;
        merged.push(provider);
    }

    let active_provider = match requested_active {
        Some(active_id) => {
            let found = merged
                .iter()
                .find(|provider| provider.id == active_id)
                .ok_or_else(|| ProviderError::NotFound {
                    id: active_id.clone(),
                })?;
            if !found.enabled {
                return Err(ProviderError::Disabled { id: active_id });
            }
            Some(active_id)
        }
        None => None,
    };

    Ok((active_provider, merged))
}

/// Map a provider configuration to the exact environment variables expected by
/// its chosen harness and protocol. Explicit `env_vars` overrides are applied
/// last so user overrides always win.
pub fn resolve_provider_env(instance: &ProviderInstanceConfig) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let base_url = instance
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty());
    let api_key = instance
        .api_key
        .as_ref()
        .map(SecretApiKey::as_str)
        .filter(|key| !key.is_empty());

    match &instance.harness {
        HarnessKind::ClaudeCode => {
            if let Some(url) = base_url {
                env.insert("ANTHROPIC_BASE_URL".to_owned(), url.to_owned());
                env.insert(
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(),
                    "1".to_owned(),
                );
            }
            if let Some(key) = api_key {
                env.insert("ANTHROPIC_AUTH_TOKEN".to_owned(), key.to_owned());
                // T3 Code convention: clear ANTHROPIC_API_KEY so Claude Code uses
                // ANTHROPIC_AUTH_TOKEN without conflicting with a host key.
                env.insert("ANTHROPIC_API_KEY".to_owned(), String::new());
                env.insert(
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(),
                    "1".to_owned(),
                );
            }
        }
        HarnessKind::Codex => {
            if let Some(url) = base_url {
                env.insert("OPENAI_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("OPENAI_API_KEY".to_owned(), key.to_owned());
            }
        }
        HarnessKind::Antigravity => {
            if let Some(url) = base_url {
                env.insert("ANTIGRAVITY_API_BASE_URL".to_owned(), url.to_owned());
            }
            apply_protocol_env(&mut env, instance.api_protocol, base_url, api_key);
        }
        HarnessKind::OpenCode
        | HarnessKind::Hermes
        | HarnessKind::Pi
        | HarnessKind::AcpRegistry { .. }
        | HarnessKind::CustomAcp { .. } => {
            apply_protocol_env(&mut env, instance.api_protocol, base_url, api_key);
        }
    }

    // Explicit user overrides always win over derived variables.
    for (name, value) in &instance.env_vars {
        env.insert(name.clone(), value.clone());
    }

    env
}

fn apply_protocol_env(
    env: &mut BTreeMap<String, String>,
    protocol: ApiProtocol,
    base_url: Option<&str>,
    api_key: Option<&str>,
) {
    match protocol {
        ApiProtocol::Anthropic => {
            if let Some(url) = base_url {
                env.insert("ANTHROPIC_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("ANTHROPIC_AUTH_TOKEN".to_owned(), key.to_owned());
                env.insert("ANTHROPIC_API_KEY".to_owned(), key.to_owned());
            }
        }
        ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses => {
            if let Some(url) = base_url {
                env.insert("OPENAI_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("OPENAI_API_KEY".to_owned(), key.to_owned());
            }
        }
        ApiProtocol::Google => {
            if let Some(url) = base_url {
                env.insert("GOOGLE_GEMINI_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("GEMINI_API_KEY".to_owned(), key.to_owned());
                env.insert("GOOGLE_API_KEY".to_owned(), key.to_owned());
            }
        }
    }
}

/// Concrete harness command and optional pending npm adapter install resolved
/// from a [`ProviderInstanceConfig`].
#[derive(Debug, Clone)]
pub struct ResolvedProviderHarness {
    pub harness: Harness,
    pub agent_id: Option<&'static str>,
    pub agent_name: Option<&'static str>,
    pub pending_install: Option<AdapterInstall>,
}

/// Resolve a configured provider instance into a launchable [`Harness`] with
/// provider environment variables merged in.
pub fn resolve_provider_harness(
    provider: &ProviderInstanceConfig,
    commands: &dyn CommandLookup,
    tools_root: Option<&Path>,
) -> Result<ResolvedProviderHarness, ProviderError> {
    provider.validate()?;
    if !provider.enabled {
        return Err(ProviderError::Disabled {
            id: provider.id.clone(),
        });
    }

    let (mut harness, agent_id, agent_name, pending_install) = match &provider.harness {
        HarnessKind::AcpRegistry { agent_id } => {
            let installed = tools_root
                .and_then(|root| acp_registry::find_installed_agent(root, agent_id))
                .ok_or_else(|| ProviderError::RegistryAgentNotInstalled {
                    agent_id: agent_id.clone(),
                })?;
            (
                Harness {
                    command: installed.command,
                    args: installed.args,
                    env: installed.env,
                },
                None,
                None,
                None,
            )
        }
        HarnessKind::CustomAcp { command, args } => (
            Harness {
                command: command.clone(),
                args: args.clone(),
                env: BTreeMap::new(),
            },
            Some(AgentKind::Custom.id()),
            Some("Custom command"),
            None,
        ),
        builtin => {
            let kind = builtin
                .agent_kind()
                .ok_or_else(|| ProviderError::InvalidHarness {
                    id: provider.id.clone(),
                    reason: "unsupported built-in harness kind",
                })?;
            match agent_catalog::detect_by_kind(kind, commands) {
                Some(Availability::Available(agent)) => {
                    let pending_install = agent.pending_install().cloned();
                    (
                        Harness {
                            command: agent.launch.command,
                            args: agent.launch.args,
                            env: agent.launch.env,
                        },
                        Some(agent.kind.id()),
                        Some(agent.name),
                        pending_install,
                    )
                }
                Some(Availability::Unavailable { missing }) => {
                    return Err(ProviderError::HarnessUnavailable {
                        harness: kind.id(),
                        missing: missing.join(", "),
                    });
                }
                None => {
                    return Err(ProviderError::HarnessUnavailable {
                        harness: kind.id(),
                        missing: "preset unavailable on this platform".to_owned(),
                    });
                }
            }
        }
    };

    // Merge provider env vars on top of harness defaults (e.g. CLI path env).
    harness.env.extend(resolve_provider_env(provider));

    Ok(ResolvedProviderHarness {
        harness,
        agent_id,
        agent_name,
        pending_install,
    })
}

/// One model discovered from a provider's `/models` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredModel {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

/// JSON output of `macrod discover-models`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscoveredModels {
    pub endpoint: String,
    pub protocol: ApiProtocol,
    pub models: Vec<DiscoveredModel>,
}

/// Build normalized `/models` candidate URLs without introducing a duplicate `/v1`.
pub fn model_discovery_urls(base_url: &str, protocol: ApiProtocol) -> Vec<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    match protocol {
        ApiProtocol::Google => {
            if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                vec![format!("{trimmed}/models")]
            } else {
                vec![
                    format!("{trimmed}/models"),
                    format!("{trimmed}/v1beta/models"),
                    format!("{trimmed}/v1/models"),
                ]
            }
        }
        ApiProtocol::Anthropic | ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses => {
            if trimmed.ends_with("/v1") {
                vec![format!("{trimmed}/models")]
            } else {
                vec![format!("{trimmed}/models"), format!("{trimmed}/v1/models")]
            }
        }
    }
}

/// Probe a custom provider endpoint for available models.
pub async fn discover_models(
    base_url: &str,
    api_key: Option<&str>,
    protocol: ApiProtocol,
) -> Result<DiscoveredModels, ProviderError> {
    validate_provider_url("discover-models", base_url)?;

    let client = reqwest::Client::builder()
        .connect_timeout(DISCOVERY_CONNECT_TIMEOUT)
        .timeout(DISCOVERY_REQUEST_TIMEOUT)
        .no_hickory_dns()
        .build()
        .map_err(ProviderError::HttpClient)?;

    let api_key = api_key.map(str::trim).filter(|key| !key.is_empty());
    let endpoints = model_discovery_urls(base_url, protocol);
    let mut last_failure = String::from("no model discovery endpoint responded");

    for endpoint in endpoints {
        let mut request = client
            .get(&endpoint)
            .header(reqwest::header::ACCEPT, "application/json");
        match protocol {
            ApiProtocol::Anthropic => {
                request = request.header("anthropic-version", ANTHROPIC_VERSION);
                if let Some(key) = api_key {
                    request = request.header("x-api-key", key);
                }
            }
            ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses => {
                if let Some(key) = api_key {
                    request = request.bearer_auth(key);
                }
            }
            ApiProtocol::Google => {
                if let Some(key) = api_key {
                    request = request.header("x-goog-api-key", key);
                }
            }
        }

        let response = request.send().await.map_err(|source| ProviderError::Http {
            endpoint: endpoint.clone(),
            source,
        })?;
        let status = response.status();

        if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
            return Err(ProviderError::Unauthorized {
                endpoint,
                status: status.as_u16(),
            });
        }
        if matches!(
            status,
            reqwest::StatusCode::NOT_FOUND
                | reqwest::StatusCode::METHOD_NOT_ALLOWED
                | reqwest::StatusCode::NOT_IMPLEMENTED
        ) {
            last_failure = format!("{endpoint} returned HTTP {}", status.as_u16());
            continue;
        }
        if !status.is_success() {
            last_failure = format!("{endpoint} returned HTTP {}", status.as_u16());
            continue;
        }

        let body: serde_json::Value = match response.json().await {
            Ok(body) => body,
            Err(error) => {
                last_failure = format!("{endpoint} returned invalid JSON: {error}");
                continue;
            }
        };
        if let Some(models) = parse_models_payload(&body) {
            return Ok(DiscoveredModels {
                endpoint,
                protocol,
                models,
            });
        }
        last_failure = format!("{endpoint} returned JSON with no `data` or `models` array");
    }

    Err(ProviderError::DiscoveryFailed {
        base_url: base_url.to_owned(),
        details: last_failure,
    })
}

/// Parse `{ data: [...] }`, `{ models: [...] }`, or a bare JSON array into
/// deduplicated [`DiscoveredModel`] items.
pub fn parse_models_payload(body: &serde_json::Value) -> Option<Vec<DiscoveredModel>> {
    let items = body
        .get("data")
        .and_then(serde_json::Value::as_array)
        .or_else(|| body.get("models").and_then(serde_json::Value::as_array))
        .or_else(|| body.as_array())?;

    let mut seen = HashSet::new();
    let mut models = Vec::with_capacity(items.len());

    for item in items {
        let model = match item {
            serde_json::Value::String(id) => {
                let id = normalize_model_id(id);
                if id.is_empty() {
                    continue;
                }
                DiscoveredModel {
                    id,
                    display_name: None,
                    owned_by: None,
                }
            }
            serde_json::Value::Object(map) => {
                let raw_id = map
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| map.get("name").and_then(serde_json::Value::as_str))
                    .or_else(|| map.get("model").and_then(serde_json::Value::as_str));
                let Some(raw_id) = raw_id else {
                    continue;
                };
                let id = normalize_model_id(raw_id);
                if id.is_empty() {
                    continue;
                }
                let display_name = map
                    .get("display_name")
                    .or_else(|| map.get("displayName"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                let owned_by = map
                    .get("owned_by")
                    .or_else(|| map.get("ownedBy"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                DiscoveredModel {
                    id,
                    display_name,
                    owned_by,
                }
            }
            _ => continue,
        };
        if seen.insert(model.id.clone()) {
            models.push(model);
        }
    }

    Some(models)
}

fn normalize_model_id(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("models/")
        .unwrap_or(trimmed)
        .to_owned()
}

fn validate_provider_url(id: &str, url: &str) -> Result<(), ProviderError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| ProviderError::InvalidBaseUrl {
        id: id.to_owned(),
        url: url.to_owned(),
        reason: "must be a valid http:// or https:// URL",
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ProviderError::InvalidBaseUrl {
            id: id.to_owned(),
            url: url.to_owned(),
            reason: "scheme must be http or https",
        });
    }
    if parsed.host_str().is_none() {
        return Err(ProviderError::InvalidBaseUrl {
            id: id.to_owned(),
            url: url.to_owned(),
            reason: "URL must include a host",
        });
    }
    Ok(())
}
