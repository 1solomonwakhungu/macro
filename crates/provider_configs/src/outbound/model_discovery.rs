//! SSRF-safe HTTP model discovery adapter (`/v1/models`).
//!
//! Enforces SSRF protection both for literal IP hosts and at DNS resolution
//! time (via a custom `reqwest::dns::Resolve` implementation that blocks DNS
//! rebinding), disables redirects, applies strict connect/request timeouts, and
//! caps response body reads at 2 MiB.

#[cfg(test)]
mod test;

use std::collections::HashSet;
use std::error::Error as StdError;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

use crate::domain::models::{
    ApiProtocol, DiscoveredModelOption, DiscoveredModelsResponse, ProviderConfigError,
    validate_base_url,
};
use crate::domain::ports::ModelDiscovery;

/// Anthropic API version header sent when probing Anthropic-compatible endpoints.
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Maximum body size accepted from a `/models` discovery response (2 MiB).
const MAX_DISCOVERY_BODY_BYTES: usize = 2 * 1024 * 1024;

const DISCOVERY_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DISCOVERY_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Custom error emitted by [`SsrfSafeResolver`] when DNS returns a blocked IP.
#[derive(Debug)]
struct BlockedIpError(&'static str);

impl fmt::Display for BlockedIpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl StdError for BlockedIpError {}

/// DNS resolver installed on `reqwest::Client` that rejects private, loopback,
/// link-local, metadata, unspecified, and multicast addresses unless
/// `allow_private_hosts` is enabled.
struct SsrfSafeResolver {
    allow_private_hosts: bool,
}

impl Resolve for SsrfSafeResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        let allow_private = self.allow_private_hosts;
        Box::pin(async move {
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|err| Box::new(err) as Box<dyn StdError + Send + Sync>)?
                .collect();

            if resolved.is_empty() {
                return Err(Box::new(BlockedIpError("host resolved to no addresses"))
                    as Box<dyn StdError + Send + Sync>);
            }

            if !allow_private && resolved.iter().any(|addr| is_disallowed_ip(addr.ip())) {
                return Err(Box::new(BlockedIpError(
                    "resolved address is private, loopback, link-local, or reserved",
                )) as Box<dyn StdError + Send + Sync>);
            }

            let addrs: Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

/// Returns `true` when `ip` is not safe for public outbound model discovery
/// (loopback, RFC1918 private, link-local / cloud metadata, CGNAT, unspecified,
/// broadcast, multicast, documentation, reserved, or IPv4-mapped private IPv6).
#[must_use]
pub fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_disallowed_ipv4(v4),
        IpAddr::V6(v6) => is_disallowed_ipv6(v6),
    }
}

fn is_disallowed_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    let is_cgnat = octets[0] == 100 && (octets[1] & 0xc0) == 64;
    let is_ietf_protocol = octets[0] == 192 && octets[1] == 0 && octets[2] == 0;
    let is_benchmark = octets[0] == 198 && (octets[1] & 0xfe) == 18;
    let is_reserved = octets[0] >= 240;
    let is_zero_net = octets[0] == 0;

    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || is_zero_net
        || is_cgnat
        || is_ietf_protocol
        || is_benchmark
        || is_reserved
}

fn is_disallowed_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_disallowed_ipv4(mapped);
    }
    let segments = ip.segments();
    let is_ipv4_compatible = segments[0..6] == [0, 0, 0, 0, 0, 0];
    let is_nat64_well_known = segments[0] == 0x0064
        && segments[1] == 0xff9b
        && segments[2] == 0
        && segments[3] == 0
        && segments[4] == 0
        && segments[5] == 0;
    let is_nat64_local = segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 0x0001;
    let is_6to4 = segments[0] == 0x2002;
    let is_unique_local = (segments[0] & 0xfe00) == 0xfc00;
    let is_link_local = (segments[0] & 0xffc0) == 0xfe80;
    let is_site_local = (segments[0] & 0xffc0) == 0xfec0;
    let is_documentation = segments[0] == 0x2001 && segments[1] == 0x0db8;

    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_ipv4_compatible
        || is_nat64_well_known
        || is_nat64_local
        || is_6to4
        || is_unique_local
        || is_link_local
        || is_site_local
        || is_documentation
}

/// Build normalized `/models` candidate URLs without introducing duplicate
/// `/v1` or `/v1beta` segments.
#[must_use]
pub fn model_discovery_urls(base_url: &str, protocol: ApiProtocol) -> Vec<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    match protocol {
        ApiProtocol::Google => {
            if trimmed.ends_with("/v1beta") || trimmed.ends_with("/v1") {
                vec![format!("{trimmed}/models")]
            } else {
                vec![
                    format!("{trimmed}/v1beta/models"),
                    format!("{trimmed}/v1/models"),
                    format!("{trimmed}/models"),
                ]
            }
        }
        ApiProtocol::Anthropic | ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses => {
            if trimmed.ends_with("/v1") {
                vec![format!("{trimmed}/models")]
            } else {
                vec![format!("{trimmed}/v1/models"), format!("{trimmed}/models")]
            }
        }
    }
}

/// Parse `{ data: [...] }`, `{ models: [...] }`, or a bare JSON array into
/// deduplicated [`DiscoveredModelOption`] entries.
#[must_use]
pub fn parse_models_payload(body: &serde_json::Value) -> Option<Vec<DiscoveredModelOption>> {
    let items = body
        .get("data")
        .and_then(serde_json::Value::as_array)
        .or_else(|| body.get("models").and_then(serde_json::Value::as_array))
        .or_else(|| body.as_array())?;

    let mut seen = HashSet::new();
    let mut models = Vec::with_capacity(items.len());

    for item in items {
        let model = match item {
            serde_json::Value::String(raw_id) => {
                let id = normalize_model_id(raw_id);
                if id.is_empty() {
                    continue;
                }
                DiscoveredModelOption {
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
                DiscoveredModelOption {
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

fn check_literal_host(url: &Url, allow_private_hosts: bool) -> Result<(), ProviderConfigError> {
    if allow_private_hosts {
        return Ok(());
    }
    match url.host() {
        Some(Host::Ipv4(v4)) if is_disallowed_ipv4(v4) => {
            Err(ProviderConfigError::DiscoveryBlocked(
                "private, loopback, link-local, or reserved IPv4 addresses are blocked",
            ))
        }
        Some(Host::Ipv6(v6)) if is_disallowed_ipv6(v6) => {
            Err(ProviderConfigError::DiscoveryBlocked(
                "private, loopback, link-local, or reserved IPv6 addresses are blocked",
            ))
        }
        Some(Host::Domain(domain))
            if {
                let lower = domain.trim_end_matches('.').to_ascii_lowercase();
                lower == "localhost"
                    || lower.ends_with(".localhost")
                    || lower.ends_with(".local")
                    || lower.ends_with(".internal")
            } =>
        {
            Err(ProviderConfigError::DiscoveryBlocked(
                "local or internal hostnames are blocked",
            ))
        }
        Some(_) => Ok(()),
        None => Err(ProviderConfigError::InvalidBaseUrl(
            "URL must include a host",
        )),
    }
}

fn has_blocked_ip_source(err: &(dyn StdError + 'static)) -> Option<&'static str> {
    let mut current: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(source) = current {
        if let Some(blocked) = source.downcast_ref::<BlockedIpError>() {
            return Some(blocked.0);
        }
        current = source.source();
    }
    None
}

/// Reusable SSRF-safe HTTP adapter implementing [`ModelDiscovery`].
#[derive(Clone)]
pub struct HttpModelDiscovery {
    client: reqwest::Client,
    allow_private_hosts: bool,
    max_body_bytes: usize,
}

impl HttpModelDiscovery {
    /// Build a discovery client.
    ///
    /// Pass `allow_private_hosts = false` in production so loopback, private,
    /// link-local, and cloud metadata addresses are blocked. Enable
    /// `allow_private_hosts = true` only for self-hosted LAN gateways or tests.
    pub fn new(allow_private_hosts: bool) -> Result<Self, ProviderConfigError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(DISCOVERY_CONNECT_TIMEOUT)
            .timeout(DISCOVERY_REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(SsrfSafeResolver {
                allow_private_hosts,
            }));
        if !allow_private_hosts {
            // Prevent ambient HTTP_PROXY/HTTPS_PROXY variables from bypassing
            // SsrfSafeResolver and routing discovery traffic through a proxy
            // into private/metadata networks.
            builder = builder.no_proxy();
        }
        let client = builder.build().map_err(|err| {
            ProviderConfigError::Internal(rootcause::Report::new(err).into_dynamic())
        })?;

        Ok(Self {
            client,
            allow_private_hosts,
            max_body_bytes: MAX_DISCOVERY_BODY_BYTES,
        })
    }

    /// Override the maximum response body size in bytes (primarily for tests).
    #[must_use]
    pub fn with_max_body_bytes(mut self, max_body_bytes: usize) -> Self {
        self.max_body_bytes = max_body_bytes;
        self
    }

    async fn read_bounded_body(
        &self,
        response: reqwest::Response,
    ) -> Result<Vec<u8>, ProviderConfigError> {
        if let Some(content_length) = response.content_length()
            && content_length > self.max_body_bytes as u64
        {
            return Err(ProviderConfigError::DiscoveryFailed(format!(
                "response exceeded {} byte limit",
                self.max_body_bytes
            )));
        }

        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| {
                ProviderConfigError::DiscoveryFailed(format!("read failed: {err}"))
            })?;
            if bytes.len().saturating_add(chunk.len()) > self.max_body_bytes {
                return Err(ProviderConfigError::DiscoveryFailed(format!(
                    "response exceeded {} byte limit",
                    self.max_body_bytes
                )));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[async_trait::async_trait]
impl ModelDiscovery for HttpModelDiscovery {
    async fn discover_models(
        &self,
        base_url: &str,
        protocol: ApiProtocol,
        api_key: Option<&str>,
    ) -> Result<DiscoveredModelsResponse, ProviderConfigError> {
        let normalized = validate_base_url(base_url)?;
        let parsed = Url::parse(&normalized).map_err(|_| {
            ProviderConfigError::InvalidBaseUrl("must be a valid http:// or https:// URL")
        })?;
        check_literal_host(&parsed, self.allow_private_hosts)?;

        let api_key = api_key.map(str::trim).filter(|key| !key.is_empty());
        let endpoints = model_discovery_urls(&normalized, protocol);
        let mut last_failure = String::from("no model discovery endpoint responded");

        for endpoint in endpoints {
            let mut request = self
                .client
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

            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    if let Some(reason) = has_blocked_ip_source(&error) {
                        return Err(ProviderConfigError::DiscoveryBlocked(reason));
                    }
                    return Err(ProviderConfigError::DiscoveryFailed(format!(
                        "request to endpoint failed: {error}"
                    )));
                }
            };

            let status = response.status();
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                return Err(ProviderConfigError::DiscoveryRejected {
                    status: status.as_u16(),
                });
            }
            if status.is_redirection() {
                return Err(ProviderConfigError::DiscoveryBlocked(
                    "redirects are not allowed during model discovery",
                ));
            }
            if !status.is_success() {
                last_failure = format!("endpoint returned HTTP {}", status.as_u16());
                continue;
            }

            let body_bytes = self.read_bounded_body(response).await?;
            let body: serde_json::Value = match serde_json::from_slice(&body_bytes) {
                Ok(body) => body,
                Err(err) => {
                    last_failure = format!("endpoint returned invalid JSON: {err}");
                    continue;
                }
            };

            if let Some(models) = parse_models_payload(&body) {
                return Ok(DiscoveredModelsResponse {
                    endpoint,
                    protocol,
                    models,
                });
            }
            last_failure = "endpoint returned JSON without a `data` or `models` array".to_owned();
        }

        Err(ProviderConfigError::DiscoveryFailed(last_failure))
    }
}
