//! SSRF-hardened URL validation and DNS-pinning HTTP client builder for
//! user-configured custom model provider endpoints.

use std::error::Error as StdError;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use rig_core::http_client::ReqwestClient;
use url::{Host, Url};

use crate::AgentError;

#[derive(Debug)]
struct BlockedIpError(&'static str);

impl fmt::Display for BlockedIpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl StdError for BlockedIpError {}

/// DNS resolver that resolves hostnames via `tokio::net::lookup_host`, pins
/// the validated addresses on the connection, and rejects private, loopback,
/// link-local, metadata, or reserved addresses when `allow_private_hosts` is
/// `false`.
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
                    "custom provider resolved to a blocked private, loopback, link-local, or reserved IP",
                )) as Box<dyn StdError + Send + Sync>);
            }

            let addrs: Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

pub(crate) fn is_disallowed_ip(ip: IpAddr) -> bool {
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

/// Validate a custom provider base URL and block literal private/loopback/
/// link-local/metadata hosts when `allow_private_hosts` is `false`.
pub(crate) fn validate_custom_base_url(
    provider: &str,
    raw: &str,
    allow_private_hosts: bool,
) -> Result<String, AgentError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = Url::parse(trimmed).map_err(|_| {
        AgentError::Other(anyhow::anyhow!(
            "custom provider `{provider}` requires a valid http:// or https:// base_url"
        ))
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AgentError::Other(anyhow::anyhow!(
            "custom provider `{provider}` requires an http:// or https:// base_url"
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AgentError::Other(anyhow::anyhow!(
            "custom provider `{provider}` base_url must not contain userinfo credentials"
        )));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AgentError::Other(anyhow::anyhow!(
            "custom provider `{provider}` base_url must not contain a query string or fragment"
        )));
    }
    if !allow_private_hosts {
        match parsed.host() {
            Some(Host::Ipv4(v4)) if is_disallowed_ipv4(v4) => {
                return Err(AgentError::Other(anyhow::anyhow!(
                    "custom provider `{provider}` target IPv4 address is blocked"
                )));
            }
            Some(Host::Ipv6(v6)) if is_disallowed_ipv6(v6) => {
                return Err(AgentError::Other(anyhow::anyhow!(
                    "custom provider `{provider}` target IPv6 address is blocked"
                )));
            }
            Some(Host::Domain(domain)) => {
                let lower = domain.trim_end_matches('.').to_ascii_lowercase();
                if lower == "localhost"
                    || lower.ends_with(".localhost")
                    || lower.ends_with(".local")
                    || lower.ends_with(".internal")
                {
                    return Err(AgentError::Other(anyhow::anyhow!(
                        "custom provider `{provider}` target hostname is blocked"
                    )));
                }
            }
            Some(_) => {}
            None => {
                return Err(AgentError::Other(anyhow::anyhow!(
                    "custom provider `{provider}` base_url must include a host"
                )));
            }
        }
    } else if parsed.host().is_none() {
        return Err(AgentError::Other(anyhow::anyhow!(
            "custom provider `{provider}` base_url must include a host"
        )));
    }

    Ok(trimmed.to_owned())
}

/// Build an HTTP client for user-configured custom provider endpoints with no
/// automatic retries or redirects, a DNS-pinning SSRF resolver, and `.no_proxy()`
/// whenever `allow_private_hosts` is `false`.
pub(crate) fn build_custom_provider_http_client(
    allow_private_hosts: bool,
) -> Result<ReqwestClient, AgentError> {
    let mut builder = ReqwestClient::builder()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .dns_resolver(Arc::new(SsrfSafeResolver {
            allow_private_hosts,
        }));
    if !allow_private_hosts {
        // Prevent ambient HTTP_PROXY/HTTPS_PROXY variables from bypassing
        // SsrfSafeResolver and reaching internal/metadata endpoints via proxy.
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|error| AgentError::from(rig_core::http_client::Error::Instance(Box::new(error))))
}
