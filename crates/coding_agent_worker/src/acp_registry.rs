//! Official ACP Registry discovery and local provisioning.
//!
//! Reads the ACP Registry index (`registry.json`) and installs agents under
//! `~/.macrod/tools/<agent-id>/<version>/`:
//! - `binary`: downloads the current platform's archive, verifies its mandatory
//!   SHA-256 digest before extracting anything, extracts with strict path
//!   traversal and symlink checks, and records the launch command.
//! - `npx`: installs the pinned npm package into the tool directory via
//!   `npm install --prefix`, resolving the installed binary directly.
//! - `uvx`: verifies `uvx` is on `PATH` and records a `uvx <package>` launch
//!   specification.

mod archive;
#[cfg(test)]
mod test;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::config::macrod_directory;

/// Official ACP Registry index URL.
pub const DEFAULT_REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

/// Subdirectory under `~/.macrod` where installed registry agents live.
const TOOLS_DIR: &str = "tools";

/// Receipt written inside `<tools>/<agent-id>/<version>/` once installation
/// succeeds, making subsequent listings and `macrod service` resolution fast.
const INSTALL_MANIFEST: &str = ".macrod-installed.json";

/// Maximum size for the registry index JSON document (8 MiB).
const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;

/// Maximum size for a downloaded binary archive (256 MiB).
const MAX_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const INDEX_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(5 * 60);

mod environment {
    macro_env_var::maybe_env_var! {
        pub struct MacrodAcpRegistryUrl;
    }
}

/// Errors returned by ACP Registry discovery or installation.
#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("invalid registry or archive URL `{url}`: {reason}")]
    InvalidUrl { url: String, reason: &'static str },
    #[error("could not build HTTP client: {0}")]
    HttpClient(#[source] reqwest::Error),
    #[error("HTTP request to `{url}` failed: {source}")]
    Http {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("request to `{url}` returned HTTP {status}")]
    BadStatus { url: String, status: u16 },
    #[error("response from `{url}` exceeded the {limit} byte size limit")]
    ResponseTooLarge { url: String, limit: usize },
    #[error("could not parse ACP Registry index: {0}")]
    InvalidIndex(#[source] serde_json::Error),
    #[error("agent `{agent_id}` was not found in the ACP Registry")]
    AgentNotFound { agent_id: String },
    #[error("agent `{agent_id}` has no supported distribution for platform `{platform}`")]
    UnsupportedPlatform { agent_id: String, platform: String },
    #[error("invalid {label} `{value}` in registry metadata")]
    InvalidPathSegment { label: &'static str, value: String },
    #[error("invalid package specifier `{package}`: {reason}")]
    InvalidPackageSpec {
        package: String,
        reason: &'static str,
    },
    #[error("binary distribution for `{agent_id}` is missing a required SHA-256 checksum")]
    MissingChecksum { agent_id: String },
    #[error("binary distribution for `{agent_id}` has a malformed SHA-256 checksum")]
    MalformedChecksum { agent_id: String },
    #[error("SHA-256 mismatch for `{agent_id}`: expected {expected}, got {actual}")]
    ChecksumMismatch {
        agent_id: String,
        expected: String,
        actual: String,
    },
    #[error("archive extraction failed: {0}")]
    Archive(#[from] archive::ArchiveError),
    #[error("installed archive for `{agent_id}` does not contain command `{cmd}`")]
    MissingCommand { agent_id: String, cmd: String },
    #[error("npm install failed for `{package}`: {details}")]
    NpmInstall { package: String, details: String },
    #[error("`uvx` is not installed on PATH (required for `{agent_id}`)")]
    UvxNotFound { agent_id: String },
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Top-level ACP Registry index (`registry.json`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RegistryIndex {
    pub version: String,
    #[serde(default)]
    pub agents: Vec<RegistryAgent>,
}

/// One agent entry in the ACP Registry.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RegistryAgent {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub distribution: RegistryDistribution,
}

/// Available distribution methods for one registry agent.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct RegistryDistribution {
    #[serde(default)]
    pub npx: Option<NpxDistribution>,
    #[serde(default)]
    pub uvx: Option<UvxDistribution>,
    #[serde(default)]
    pub binary: Option<BTreeMap<String, BinaryDistribution>>,
}

/// An npm-distributed ACP agent (`npx`).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NpxDistribution {
    pub package: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// A Python `uvx`-distributed ACP agent.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UvxDistribution {
    pub package: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// A platform-specific prebuilt binary archive.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BinaryDistribution {
    pub archive: String,
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Optional during deserialization so unrelated entries don't break index
    /// parsing, but strictly mandatory during installation.
    #[serde(default)]
    pub sha256: Option<String>,
}

/// Resolved, locally provisioned ACP Registry agent.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct InstalledRegistryAgent {
    pub id: String,
    pub version: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub install_dir: String,
}

/// JSON output of `macrod registry list`.
#[derive(Debug, Clone, Serialize)]
pub struct RegistryListOutput {
    pub version: String,
    pub agents: Vec<RegistryAgentStatus>,
}

/// One registry agent decorated with local installation status.
#[derive(Debug, Clone, Serialize)]
pub struct RegistryAgentStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub repository: Option<String>,
    pub website: Option<String>,
    pub icon: Option<String>,
    pub license: Option<String>,
    pub distributions: Vec<&'static str>,
    pub installed: bool,
    pub installed_version: Option<String>,
    pub install_dir: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
}

/// Default local directory where ACP Registry tools are installed (`~/.macrod/tools`).
pub fn default_tools_root() -> rootcause::Result<PathBuf> {
    macrod_directory()
        .map(|directory| directory.join(TOOLS_DIR))
        .ok_or_else(|| {
            rootcause::report!("no home directory: set HOME (or USERPROFILE on Windows)")
        })
}

/// ACP Registry platform key for the current OS and architecture.
pub fn current_platform_key() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-aarch64",
        ("macos", "x86_64") => "darwin-x86_64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        ("windows", "x86_64") => "windows-x86_64",
        ("windows", "aarch64") => "windows-aarch64",
        _ => "unsupported",
    }
}

/// Pick the binary distribution for `platform` from a registry target map.
pub fn select_binary_target<'a>(
    targets: &'a BTreeMap<String, BinaryDistribution>,
    platform: &str,
) -> Option<&'a BinaryDistribution> {
    targets.get(platform)
}

/// Verify `bytes` matches `expected_hex` (case-insensitive 64-char SHA-256 hex).
pub fn verify_sha256(
    agent_id: &str,
    bytes: &[u8],
    expected_hex: Option<&str>,
) -> Result<(), RegistryError> {
    let raw = expected_hex
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RegistryError::MissingChecksum {
            agent_id: agent_id.to_owned(),
        })?;

    if !lazy_regex::regex_is_match!(r"^[0-9a-fA-F]{64}$", raw) {
        return Err(RegistryError::MalformedChecksum {
            agent_id: agent_id.to_owned(),
        });
    }

    let expected = raw.to_ascii_lowercase();
    let actual = hex::encode(Sha256::digest(bytes));
    if expected == actual {
        Ok(())
    } else {
        Err(RegistryError::ChecksumMismatch {
            agent_id: agent_id.to_owned(),
            expected,
            actual,
        })
    }
}

/// Look up an already-installed ACP Registry agent under `tools_root`.
pub fn find_installed_agent(tools_root: &Path, agent_id: &str) -> Option<InstalledRegistryAgent> {
    validate_path_segment("agent id", agent_id).ok()?;
    let agent_dir = tools_root.join(agent_id);
    let entries = std::fs::read_dir(agent_dir).ok()?;

    let mut manifests = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path().join(INSTALL_MANIFEST);
        if let Some(installed) = read_verified_manifest(&path) {
            manifests.push(installed);
        }
    }

    // Prefer the highest version numerically (e.g. `0.10.0` > `0.9.0`).
    manifests.sort_by(|left, right| compare_versions(&left.version, &right.version));
    manifests.pop()
}

/// Compare version strings by numeric dot-separated segments (`0.10.0` > `0.9.0`),
/// treating release versions as newer than prereleases on the same core version.
pub(crate) fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    fn split_version(raw: &str) -> (&str, Option<&str>) {
        let stripped = raw.strip_prefix(['v', 'V']).unwrap_or(raw);
        let without_build = stripped.split_once('+').map_or(stripped, |(base, _)| base);
        match without_build.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (without_build, None),
        }
    }

    let (left_core, left_pre) = split_version(left);
    let (right_core, right_pre) = split_version(right);

    let core_order = compare_dot_segments(left_core, right_core);
    if core_order != std::cmp::Ordering::Equal {
        return core_order;
    }

    match (left_pre, right_pre) {
        (None, Some(_)) => return std::cmp::Ordering::Greater,
        (Some(_), None) => return std::cmp::Ordering::Less,
        (Some(l_pre), Some(r_pre)) => {
            let pre_order = compare_dot_segments(l_pre, r_pre);
            if pre_order != std::cmp::Ordering::Equal {
                return pre_order;
            }
        }
        (None, None) => {}
    }

    left.cmp(right)
}

fn compare_dot_segments(left: &str, right: &str) -> std::cmp::Ordering {
    let mut left_parts = left.split('.');
    let mut right_parts = right.split('.');
    loop {
        match (left_parts.next(), right_parts.next()) {
            (Some(l), Some(r)) => {
                let order = match (l.parse::<u64>(), r.parse::<u64>()) {
                    (Ok(l_num), Ok(r_num)) => l_num.cmp(&r_num),
                    _ => l.cmp(r),
                };
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
            }
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (None, None) => return std::cmp::Ordering::Equal,
        }
    }
}

/// HTTP client for discovering and installing ACP Registry agents.
pub struct AcpRegistryClient {
    http: reqwest::Client,
    registry_url: String,
}

impl AcpRegistryClient {
    /// Construct a client targeting `registry_url`, falling back to
    /// `MACROD_ACP_REGISTRY_URL` and then [`DEFAULT_REGISTRY_URL`].
    pub fn new(registry_url: Option<&str>) -> Result<Self, RegistryError> {
        let env_override = environment::MacrodAcpRegistryUrl::new();
        let resolved = registry_url
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .or_else(|| {
                env_override
                    .as_ref()
                    .and_then(|var| var.value())
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
            })
            .unwrap_or(DEFAULT_REGISTRY_URL);

        validate_http_url(resolved)?;

        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .no_hickory_dns()
            .build()
            .map_err(RegistryError::HttpClient)?;

        Ok(Self {
            http,
            registry_url: resolved.to_owned(),
        })
    }

    /// Fetch and parse the ACP Registry index.
    pub async fn fetch_index(&self) -> Result<RegistryIndex, RegistryError> {
        let bytes = self
            .download_bounded(&self.registry_url, INDEX_TIMEOUT, MAX_INDEX_BYTES)
            .await?;
        serde_json::from_slice(&bytes).map_err(RegistryError::InvalidIndex)
    }

    /// List every registry agent alongside its local installation state.
    pub async fn list(&self, tools_root: &Path) -> Result<RegistryListOutput, RegistryError> {
        let index = self.fetch_index().await?;
        let agents = index
            .agents
            .into_iter()
            .map(|agent| {
                let installed = find_installed_agent(tools_root, &agent.id);
                let mut distributions = Vec::new();
                if agent.distribution.binary.is_some() {
                    distributions.push("binary");
                }
                if agent.distribution.npx.is_some() {
                    distributions.push("npx");
                }
                if agent.distribution.uvx.is_some() {
                    distributions.push("uvx");
                }

                RegistryAgentStatus {
                    id: agent.id,
                    name: agent.name,
                    version: agent.version,
                    description: agent.description,
                    repository: agent.repository,
                    website: agent.website,
                    icon: agent.icon,
                    license: agent.license,
                    distributions,
                    installed: installed.is_some(),
                    installed_version: installed.as_ref().map(|item| item.version.clone()),
                    install_dir: installed.as_ref().map(|item| item.install_dir.clone()),
                    command: installed.as_ref().map(|item| item.command.clone()),
                    args: installed.map_or_else(Vec::new, |item| item.args),
                }
            })
            .collect();

        Ok(RegistryListOutput {
            version: index.version,
            agents,
        })
    }

    /// Install `agent_id` for the current platform under `tools_root`.
    pub async fn install(
        &self,
        agent_id: &str,
        tools_root: &Path,
    ) -> Result<InstalledRegistryAgent, RegistryError> {
        let uvx_path = crate::executable::find(&crate::executable::search_paths(), "uvx");
        self.install_for_platform(agent_id, tools_root, current_platform_key(), uvx_path)
            .await
    }

    /// Install `agent_id` for an explicit `platform` key and `uvx` probe result.
    pub async fn install_for_platform(
        &self,
        agent_id: &str,
        tools_root: &Path,
        platform: &str,
        uvx_path: Option<PathBuf>,
    ) -> Result<InstalledRegistryAgent, RegistryError> {
        validate_path_segment("agent id", agent_id)?;

        let index = self.fetch_index().await?;
        let agent = index
            .agents
            .into_iter()
            .find(|candidate| candidate.id == agent_id)
            .ok_or_else(|| RegistryError::AgentNotFound {
                agent_id: agent_id.to_owned(),
            })?;

        validate_path_segment("agent id", &agent.id)?;
        validate_path_segment("agent version", &agent.version)?;

        let install_dir = tools_root.join(&agent.id).join(&agent.version);
        if let Some(existing) = read_verified_manifest(&install_dir.join(INSTALL_MANIFEST)) {
            return Ok(existing);
        }

        if let Some(binary) = agent
            .distribution
            .binary
            .as_ref()
            .and_then(|targets| select_binary_target(targets, platform))
        {
            return self
                .install_binary(&agent, binary, tools_root, &install_dir)
                .await;
        }

        if let Some(npx) = &agent.distribution.npx {
            return install_npx(&agent, npx, tools_root, &install_dir).await;
        }

        if let Some(uvx) = &agent.distribution.uvx {
            return install_uvx(&agent, uvx, &install_dir, uvx_path);
        }

        Err(RegistryError::UnsupportedPlatform {
            agent_id: agent.id,
            platform: platform.to_owned(),
        })
    }

    async fn install_binary(
        &self,
        agent: &RegistryAgent,
        binary: &BinaryDistribution,
        tools_root: &Path,
        install_dir: &Path,
    ) -> Result<InstalledRegistryAgent, RegistryError> {
        validate_http_url(&binary.archive)?;

        // Fail fast on missing/malformed SHA-256 before downloading anything.
        let expected_sha256 = binary
            .sha256
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RegistryError::MissingChecksum {
                agent_id: agent.id.clone(),
            })?;
        if !lazy_regex::regex_is_match!(r"^[0-9a-fA-F]{64}$", expected_sha256) {
            return Err(RegistryError::MalformedChecksum {
                agent_id: agent.id.clone(),
            });
        }

        let archive_bytes = self
            .download_bounded(&binary.archive, DOWNLOAD_TIMEOUT, MAX_ARCHIVE_BYTES)
            .await?;

        verify_sha256(&agent.id, &archive_bytes, Some(expected_sha256))?;

        let agent_root = tools_root.join(&agent.id);
        std::fs::create_dir_all(&agent_root)?;
        let staging_dir = agent_root.join(format!(
            ".staging-{}-{}",
            agent.version,
            uuid::Uuid::now_v7()
        ));

        let result = (|| -> Result<InstalledRegistryAgent, RegistryError> {
            archive::extract_archive(&archive_bytes, &binary.archive, &staging_dir)?;

            let staged_cmd = archive::resolve_safe_relative_path(&staging_dir, &binary.cmd)?
                .ok_or_else(|| RegistryError::MissingCommand {
                    agent_id: agent.id.clone(),
                    cmd: binary.cmd.clone(),
                })?;

            let metadata = std::fs::symlink_metadata(&staged_cmd).map_err(|_| {
                RegistryError::MissingCommand {
                    agent_id: agent.id.clone(),
                    cmd: binary.cmd.clone(),
                }
            })?;
            if !metadata.is_file() {
                return Err(RegistryError::MissingCommand {
                    agent_id: agent.id.clone(),
                    cmd: binary.cmd.clone(),
                });
            }

            #[cfg(unix)]
            ensure_executable(&staged_cmd)?;

            let final_cmd = archive::resolve_safe_relative_path(install_dir, &binary.cmd)?
                .ok_or_else(|| RegistryError::MissingCommand {
                    agent_id: agent.id.clone(),
                    cmd: binary.cmd.clone(),
                })?;

            let installed = InstalledRegistryAgent {
                id: agent.id.clone(),
                version: agent.version.clone(),
                command: final_cmd.to_string_lossy().into_owned(),
                args: binary.args.clone(),
                env: binary.env.clone(),
                install_dir: install_dir.to_string_lossy().into_owned(),
            };
            write_manifest(&staging_dir.join(INSTALL_MANIFEST), &installed)?;
            commit_staging_dir(&staging_dir, install_dir)?;
            Ok(installed)
        })();

        if result.is_err() {
            let _ = std::fs::remove_dir_all(&staging_dir);
        }
        result
    }

    async fn download_bounded(
        &self,
        url: &str,
        timeout: Duration,
        max_bytes: usize,
    ) -> Result<Vec<u8>, RegistryError> {
        let response = self
            .http
            .get(url)
            .timeout(timeout)
            .send()
            .await
            .map_err(|source| RegistryError::Http {
                url: url.to_owned(),
                source,
            })?;

        let status = response.status();
        if !status.is_success() {
            return Err(RegistryError::BadStatus {
                url: url.to_owned(),
                status: status.as_u16(),
            });
        }

        if let Some(content_length) = response.content_length()
            && content_length > max_bytes as u64
        {
            return Err(RegistryError::ResponseTooLarge {
                url: url.to_owned(),
                limit: max_bytes,
            });
        }

        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|source| RegistryError::Http {
                url: url.to_owned(),
                source,
            })?;
            if bytes.len().saturating_add(chunk.len()) > max_bytes {
                return Err(RegistryError::ResponseTooLarge {
                    url: url.to_owned(),
                    limit: max_bytes,
                });
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

async fn install_npx(
    agent: &RegistryAgent,
    npx: &NpxDistribution,
    tools_root: &Path,
    install_dir: &Path,
) -> Result<InstalledRegistryAgent, RegistryError> {
    validate_npm_package_spec(&npx.package)?;

    let agent_root = tools_root.join(&agent.id);
    std::fs::create_dir_all(&agent_root)?;
    let staging_dir = agent_root.join(format!(
        ".staging-{}-{}",
        agent.version,
        uuid::Uuid::now_v7()
    ));
    std::fs::create_dir_all(&staging_dir)?;

    let install_result = async {
        let output = tokio::process::Command::new(crate::executable::launchable(Path::new("npm")))
            .args(["install", "--no-audit", "--no-fund", "--loglevel=error"])
            .arg("--prefix")
            .arg(&staging_dir)
            .arg("--")
            .arg(&npx.package)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|error| RegistryError::NpmInstall {
                package: npx.package.clone(),
                details: format!("could not run npm: {error}"),
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(RegistryError::NpmInstall {
                package: npx.package.clone(),
                details: if stderr.is_empty() {
                    format!("npm exited with {}", output.status)
                } else {
                    stderr
                },
            });
        }

        let bin_name = resolve_npm_bin_name(&staging_dir, &npx.package, &agent.id)?;
        let staged_bin = staging_dir
            .join("node_modules")
            .join(".bin")
            .join(&bin_name);
        if !staged_bin.exists() {
            return Err(RegistryError::MissingCommand {
                agent_id: agent.id.clone(),
                cmd: bin_name,
            });
        }

        let final_bin = install_dir
            .join("node_modules")
            .join(".bin")
            .join(&bin_name);
        let installed = InstalledRegistryAgent {
            id: agent.id.clone(),
            version: agent.version.clone(),
            command: final_bin.to_string_lossy().into_owned(),
            args: npx.args.clone(),
            env: npx.env.clone(),
            install_dir: install_dir.to_string_lossy().into_owned(),
        };
        write_manifest(&staging_dir.join(INSTALL_MANIFEST), &installed)?;
        commit_staging_dir(&staging_dir, install_dir)?;
        Ok(installed)
    }
    .await;

    if install_result.is_err() {
        let _ = std::fs::remove_dir_all(&staging_dir);
    }
    install_result
}

fn install_uvx(
    agent: &RegistryAgent,
    uvx: &UvxDistribution,
    install_dir: &Path,
    uvx_path: Option<PathBuf>,
) -> Result<InstalledRegistryAgent, RegistryError> {
    validate_uvx_package_spec(&uvx.package)?;

    let command = uvx_path
        .map(|path| path.to_string_lossy().into_owned())
        .ok_or_else(|| RegistryError::UvxNotFound {
            agent_id: agent.id.clone(),
        })?;

    std::fs::create_dir_all(install_dir)?;

    let mut args = Vec::with_capacity(1 + uvx.args.len());
    args.push(uvx.package.clone());
    args.extend(uvx.args.iter().cloned());

    let installed = InstalledRegistryAgent {
        id: agent.id.clone(),
        version: agent.version.clone(),
        command,
        args,
        env: uvx.env.clone(),
        install_dir: install_dir.to_string_lossy().into_owned(),
    };
    write_manifest(&install_dir.join(INSTALL_MANIFEST), &installed)?;
    Ok(installed)
}

/// Resolve the installed executable filename under `<prefix>/node_modules/.bin/`.
fn resolve_npm_bin_name(
    prefix: &Path,
    package_spec: &str,
    agent_id: &str,
) -> Result<String, RegistryError> {
    validate_npm_package_spec(package_spec)?;
    validate_path_segment("agent id", agent_id)?;

    let pkg_name = strip_npm_version(package_spec);
    let unscoped = pkg_name.rsplit('/').next().unwrap_or(pkg_name);
    validate_path_segment("npm package name", unscoped)?;
    let bin_dir = prefix.join("node_modules").join(".bin");

    // 1. Inspect the installed package's `package.json` `bin` field.
    let pkg_json_path = prefix
        .join("node_modules")
        .join(pkg_name)
        .join("package.json");
    if let Ok(raw) = std::fs::read_to_string(&pkg_json_path)
        && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(bin_field) = parsed.get("bin")
    {
        if bin_field.is_string() {
            let name = platform_npm_bin_name(unscoped);
            if bin_dir.join(&name).exists() {
                return Ok(name);
            }
        } else if let Some(map) = bin_field.as_object() {
            // Reject any path-traversal or malformed key in `bin` before
            // touching the filesystem.
            for key in map.keys() {
                validate_path_segment("npm binary name", key)?;
            }
            for preferred in [unscoped, agent_id] {
                if map.contains_key(preferred) {
                    let name = platform_npm_bin_name(preferred);
                    if bin_dir.join(&name).exists() {
                        return Ok(name);
                    }
                }
            }
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            for key in keys {
                let name = platform_npm_bin_name(key);
                if bin_dir.join(&name).exists() {
                    return Ok(name);
                }
            }
        }
    }

    // 2. Fallback: look directly in `node_modules/.bin`.
    for preferred in [unscoped, agent_id] {
        let name = platform_npm_bin_name(preferred);
        if bin_dir.join(&name).exists() {
            return Ok(name);
        }
    }

    let mut entries = Vec::new();
    if let Ok(dir) = std::fs::read_dir(&bin_dir) {
        for entry in dir.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && validate_path_segment("npm binary name", name).is_ok()
            {
                #[cfg(windows)]
                if name.ends_with(".cmd") {
                    entries.push(name.to_owned());
                }
                #[cfg(not(windows))]
                if !name.ends_with(".cmd") && !name.ends_with(".ps1") {
                    entries.push(name.to_owned());
                }
            }
        }
    }
    entries.sort();
    entries
        .into_iter()
        .next()
        .ok_or_else(|| RegistryError::MissingCommand {
            agent_id: agent_id.to_owned(),
            cmd: platform_npm_bin_name(unscoped),
        })
}

fn validate_npm_package_spec(spec: &str) -> Result<(), RegistryError> {
    validate_package_spec_basics(spec)?;
    if spec.contains('\\') {
        return Err(RegistryError::InvalidPackageSpec {
            package: spec.to_owned(),
            reason: "must not contain backslashes",
        });
    }
    let pkg_name = strip_npm_version(spec);
    if pkg_name.is_empty() {
        return Err(RegistryError::InvalidPackageSpec {
            package: spec.to_owned(),
            reason: "package name must not be empty",
        });
    }
    if let Some(scoped) = pkg_name.strip_prefix('@') {
        let Some((scope, name)) = scoped.split_once('/') else {
            return Err(RegistryError::InvalidPackageSpec {
                package: spec.to_owned(),
                reason: "scoped package must be `@scope/name`",
            });
        };
        if name.contains('/') {
            return Err(RegistryError::InvalidPackageSpec {
                package: spec.to_owned(),
                reason: "scoped package must not contain extra path segments",
            });
        }
        validate_path_segment("npm scope", scope)?;
        validate_path_segment("npm package name", name)?;
    } else {
        if pkg_name.contains('/') {
            return Err(RegistryError::InvalidPackageSpec {
                package: spec.to_owned(),
                reason: "unscoped package must not contain path separators",
            });
        }
        validate_path_segment("npm package name", pkg_name)?;
    }
    Ok(())
}

fn validate_uvx_package_spec(spec: &str) -> Result<(), RegistryError> {
    validate_package_spec_basics(spec)
}

fn validate_package_spec_basics(spec: &str) -> Result<(), RegistryError> {
    if spec.is_empty() || spec.trim() != spec {
        return Err(RegistryError::InvalidPackageSpec {
            package: spec.to_owned(),
            reason: "package specifier must be non-empty without surrounding whitespace",
        });
    }
    if spec.starts_with('-') {
        return Err(RegistryError::InvalidPackageSpec {
            package: spec.to_owned(),
            reason: "package specifier must not start with `-`",
        });
    }
    if spec
        .bytes()
        .any(|byte| byte == 0 || byte.is_ascii_whitespace() || byte.is_ascii_control())
    {
        return Err(RegistryError::InvalidPackageSpec {
            package: spec.to_owned(),
            reason: "package specifier must not contain whitespace or control characters",
        });
    }
    Ok(())
}

fn platform_npm_bin_name(bin: &str) -> String {
    #[cfg(windows)]
    {
        format!("{bin}.cmd")
    }
    #[cfg(not(windows))]
    {
        bin.to_owned()
    }
}

/// Strip a trailing `@version` from an npm package spec, preserving any `@scope/`.
fn strip_npm_version(package_spec: &str) -> &str {
    if let Some(rest) = package_spec.strip_prefix('@') {
        if let Some(slash) = rest.find('/') {
            let after_scope = &rest[slash + 1..];
            if let Some(at) = after_scope.find('@') {
                return &package_spec[..1 + slash + 1 + at];
            }
        }
        return package_spec;
    }
    package_spec
        .split_once('@')
        .map_or(package_spec, |(name, _)| name)
}

fn validate_path_segment(label: &'static str, value: &str) -> Result<(), RegistryError> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.starts_with('-')
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'+'))
    {
        return Err(RegistryError::InvalidPathSegment {
            label,
            value: value.to_owned(),
        });
    }
    Ok(())
}

fn validate_http_url(url: &str) -> Result<(), RegistryError> {
    let parsed = reqwest::Url::parse(url).map_err(|_| RegistryError::InvalidUrl {
        url: url.to_owned(),
        reason: "must be a valid URL",
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(RegistryError::InvalidUrl {
            url: url.to_owned(),
            reason: "URL scheme must be http or https",
        });
    }
    if parsed.host_str().is_none() {
        return Err(RegistryError::InvalidUrl {
            url: url.to_owned(),
            reason: "URL must include a host",
        });
    }
    Ok(())
}

fn commit_staging_dir(staging_dir: &Path, install_dir: &Path) -> std::io::Result<()> {
    if install_dir.exists() {
        std::fs::remove_dir_all(install_dir)?;
    }
    std::fs::rename(staging_dir, install_dir)
}

fn write_manifest(path: &Path, installed: &InstalledRegistryAgent) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(installed).map_err(std::io::Error::other)?;
    std::fs::write(path, json)
}

fn read_verified_manifest(path: &Path) -> Option<InstalledRegistryAgent> {
    let raw = std::fs::read(path).ok()?;
    let installed: InstalledRegistryAgent = serde_json::from_slice(&raw).ok()?;
    let command_path = Path::new(&installed.command);
    if command_path.is_absolute() && !command_path.is_file() {
        return None;
    }
    Some(installed)
}

#[cfg(unix)]
fn ensure_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let metadata = std::fs::metadata(path)?;
    let mode = metadata.permissions().mode();
    if mode & 0o111 == 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o755))?;
    }
    Ok(())
}
