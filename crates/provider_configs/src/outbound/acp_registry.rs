//! Cached HTTP client for the official ACP Registry catalog with a curated
//! built-in fallback snapshot.

#[cfg(test)]
mod test;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use serde::Deserialize;
use tokio::sync::RwLock;

use crate::domain::models::{
    AcpRegistryAgentSummary, AcpRegistryCatalogResponse, ProviderConfigError,
};
use crate::domain::ports::AcpRegistryCatalog;

/// Official ACP Registry JSON index URL.
pub const DEFAULT_ACP_REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// In-memory cache TTL for fetched registry catalogs (15 minutes).
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(15 * 60);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REGISTRY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct RawRegistryIndex {
    version: String,
    #[serde(default)]
    agents: Vec<RawRegistryAgent>,
}

#[derive(Deserialize)]
struct RawRegistryAgent {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    website: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    distribution: RawRegistryDistribution,
}

#[derive(Default, Deserialize)]
struct RawRegistryDistribution {
    #[serde(default)]
    binary: Option<BTreeMap<String, serde_json::Value>>,
    #[serde(default)]
    npx: Option<serde_json::Value>,
    #[serde(default)]
    uvx: Option<serde_json::Value>,
}

struct CachedCatalog {
    fetched_at: Instant,
    catalog: AcpRegistryCatalogResponse,
}

/// Cached ACP Registry adapter implementing [`AcpRegistryCatalog`].
#[derive(Clone)]
pub struct CachedAcpRegistryClient {
    http: reqwest::Client,
    registry_url: String,
    ttl: Duration,
    cache: Arc<RwLock<Option<CachedCatalog>>>,
}

impl CachedAcpRegistryClient {
    /// Construct a client targeting [`DEFAULT_ACP_REGISTRY_URL`] with a 15m TTL.
    pub fn new() -> Result<Self, ProviderConfigError> {
        Self::with_url(DEFAULT_ACP_REGISTRY_URL, DEFAULT_CACHE_TTL)
    }

    /// Construct a client targeting a custom `registry_url` and cache TTL.
    pub fn with_url(
        registry_url: impl Into<String>,
        ttl: Duration,
    ) -> Result<Self, ProviderConfigError> {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .map_err(|err| {
                ProviderConfigError::Internal(rootcause::Report::new(err).into_dynamic())
            })?;

        Ok(Self {
            http,
            registry_url: registry_url.into(),
            ttl,
            cache: Arc::new(RwLock::new(None)),
        })
    }

    async fn fetch_remote(&self) -> Option<AcpRegistryCatalogResponse> {
        let response = self
            .http
            .get(&self.registry_url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .inspect_err(|error| {
                tracing::warn!(error = ?error, "failed to fetch ACP Registry index");
            })
            .ok()?;

        if !response.status().is_success() {
            tracing::warn!(
                status = response.status().as_u16(),
                "ACP Registry returned non-success status"
            );
            return None;
        }

        if let Some(content_length) = response.content_length()
            && content_length > MAX_REGISTRY_BYTES as u64
        {
            tracing::warn!(content_length, "ACP Registry index exceeded byte limit");
            return None;
        }

        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .inspect_err(|error| {
                    tracing::warn!(error = ?error, "failed reading ACP Registry response");
                })
                .ok()?;
            if bytes.len().saturating_add(chunk.len()) > MAX_REGISTRY_BYTES {
                tracing::warn!("ACP Registry index stream exceeded byte limit");
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }

        let parsed: RawRegistryIndex = serde_json::from_slice(&bytes)
            .inspect_err(|error| {
                tracing::warn!(error = ?error, "failed to parse ACP Registry JSON");
            })
            .ok()?;

        let agents = parsed
            .agents
            .into_iter()
            .map(|agent| {
                let mut distributions = Vec::new();
                if agent.distribution.binary.is_some() {
                    distributions.push("binary".to_owned());
                }
                if agent.distribution.npx.is_some() {
                    distributions.push("npx".to_owned());
                }
                if agent.distribution.uvx.is_some() {
                    distributions.push("uvx".to_owned());
                }
                AcpRegistryAgentSummary {
                    id: agent.id,
                    name: agent.name,
                    version: agent.version,
                    description: agent.description,
                    repository: agent.repository,
                    website: agent.website,
                    icon: agent.icon,
                    license: agent.license,
                    distributions,
                }
            })
            .collect();

        Some(AcpRegistryCatalogResponse {
            version: parsed.version,
            agents,
        })
    }
}

#[async_trait::async_trait]
impl AcpRegistryCatalog for CachedAcpRegistryClient {
    async fn catalog(&self) -> AcpRegistryCatalogResponse {
        {
            let guard = self.cache.read().await;
            if let Some(entry) = guard.as_ref()
                && entry.fetched_at.elapsed() < self.ttl
            {
                return entry.catalog.clone();
            }
        }

        if let Some(fresh) = self.fetch_remote().await {
            let mut guard = self.cache.write().await;
            *guard = Some(CachedCatalog {
                fetched_at: Instant::now(),
                catalog: fresh.clone(),
            });
            return fresh;
        }

        let guard = self.cache.read().await;
        if let Some(stale) = guard.as_ref() {
            return stale.catalog.clone();
        }
        fallback_catalog()
    }
}

/// Curated built-in ACP Registry snapshot used when the live CDN cannot be
/// reached (e.g. air-gapped or offline self-hosted deployments).
#[must_use]
pub fn fallback_catalog() -> AcpRegistryCatalogResponse {
    AcpRegistryCatalogResponse {
        version: "fallback-v1".to_owned(),
        agents: vec![
            AcpRegistryAgentSummary {
                id: "antigravity-acp".to_owned(),
                name: "Antigravity CLI".to_owned(),
                version: "latest".to_owned(),
                description: Some("Google Antigravity coding agent (`agy acp`).".to_owned()),
                repository: None,
                website: Some("https://antigravity.google".to_owned()),
                icon: None,
                license: None,
                distributions: vec!["binary".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "claude-acp".to_owned(),
                name: "Claude Code (ACP)".to_owned(),
                version: "latest".to_owned(),
                description: Some("Anthropic Claude Code ACP adapter.".to_owned()),
                repository: Some("https://github.com/zed-industries/claude-agent-acp".to_owned()),
                website: Some("https://claude.ai/code".to_owned()),
                icon: None,
                license: Some("Apache-2.0".to_owned()),
                distributions: vec!["npx".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "codex-acp".to_owned(),
                name: "Codex (ACP)".to_owned(),
                version: "latest".to_owned(),
                description: Some("OpenAI Codex CLI ACP adapter.".to_owned()),
                repository: Some("https://github.com/zed-industries/codex-acp".to_owned()),
                website: Some("https://openai.com/codex".to_owned()),
                icon: None,
                license: Some("Apache-2.0".to_owned()),
                distributions: vec!["npx".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "opencode".to_owned(),
                name: "OpenCode".to_owned(),
                version: "latest".to_owned(),
                description: Some("Open-source terminal AI coding agent over ACP.".to_owned()),
                repository: Some("https://github.com/anomalyco/opencode".to_owned()),
                website: Some("https://opencode.ai".to_owned()),
                icon: None,
                license: Some("MIT".to_owned()),
                distributions: vec!["binary".to_owned(), "npx".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "pi-acp".to_owned(),
                name: "Pi (ACP)".to_owned(),
                version: "latest".to_owned(),
                description: Some("Pi coding agent ACP adapter.".to_owned()),
                repository: None,
                website: None,
                icon: None,
                license: Some("MIT".to_owned()),
                distributions: vec!["npx".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "cursor".to_owned(),
                name: "Cursor Agent".to_owned(),
                version: "latest".to_owned(),
                description: Some("Cursor CLI agent over ACP.".to_owned()),
                repository: None,
                website: Some("https://cursor.com".to_owned()),
                icon: None,
                license: None,
                distributions: vec!["binary".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "gemini".to_owned(),
                name: "Gemini CLI".to_owned(),
                version: "latest".to_owned(),
                description: Some("Google Gemini CLI over ACP.".to_owned()),
                repository: Some("https://github.com/google-gemini/gemini-cli".to_owned()),
                website: None,
                icon: None,
                license: Some("Apache-2.0".to_owned()),
                distributions: vec!["npx".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "goose".to_owned(),
                name: "Goose".to_owned(),
                version: "latest".to_owned(),
                description: Some("Block's open-source developer agent over ACP.".to_owned()),
                repository: Some("https://github.com/block/goose".to_owned()),
                website: None,
                icon: None,
                license: Some("Apache-2.0".to_owned()),
                distributions: vec!["binary".to_owned()],
            },
            AcpRegistryAgentSummary {
                id: "kiro".to_owned(),
                name: "Kiro CLI".to_owned(),
                version: "latest".to_owned(),
                description: Some("Kiro coding agent over ACP.".to_owned()),
                repository: None,
                website: Some("https://kiro.dev".to_owned()),
                icon: None,
                license: None,
                distributions: vec!["binary".to_owned()],
            },
        ],
    }
}
