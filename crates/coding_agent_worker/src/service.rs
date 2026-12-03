//! Headless mode for embedders: the serving core without the terminal panel.
//!
//! The Macro desktop app bundles macrod and manages it as a child process.
//! `macrod service` is the contract between them: setup flags configure
//! `macrod.toml` (the same `~/.macrod/macrod.toml` the TUI uses, or the
//! `--profile` it names, locked while serving) without a TUI, state changes
//! stream to stdout as one JSON object per line, and the process shuts down
//! on SIGTERM, Ctrl-C, or stdin closing (the embedder exited), unless
//! `--ignore-stdin-eof` is set for a system service. `macrod detect-agents`
//! and `macrod inspect`
//! are the matching one-shot queries.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rootcause::prelude::ResultExt as _;
use serde::Serialize;
use tokio::io::AsyncReadExt as _;

use crate::acp_registry;
use crate::config::{self, Config, ConfigLock, HarnessCredentials};
use crate::daemon::Daemon;
use crate::outbound::pairing::{ClaimStatus, PairingClient, machine_name};
use crate::profiles::{ConfigSelection, ProfileName};
use crate::providers::{
    self, ProviderError, ProviderInstanceConfig, ProvidersListOutput, ProvidersSyncPayload,
};
use crate::tui::agent_catalog::{self, CommandLookup, DetectedAgent, PathCommands};
use crate::tui::config_form::{ConfigForm, Setting};

#[cfg(test)]
mod test;

/// How often the serving core's liveness is re-checked once running.
const DAEMON_WATCH: Duration = Duration::from_secs(5);

/// Everything `macrod service` accepts. Runtime settings (name, ownership,
/// permission bypass) are set on the web, never here.
pub struct ServiceOptions {
    /// Keep running without an embedder holding stdin open.
    pub ignore_stdin_eof: bool,
    /// Config file; absent uses `profile`, or else the default config the
    /// TUI also uses.
    pub config: Option<PathBuf>,
    /// Named profile, `~/.macrod/profiles/<name>.toml`.
    pub profile: Option<ProfileName>,
    /// Agent preset id from `detect-agents` to configure.
    pub agent: Option<String>,
    /// Workspace directory sessions run in; created when missing.
    pub workspace: Option<PathBuf>,
    /// Configured provider instance id from `[[providers]]` to activate.
    pub provider: Option<String>,
    /// Path to a JSON file containing a `ProviderInstanceConfig`.
    pub provider_json: Option<PathBuf>,
}

impl ServiceOptions {
    /// Whether any setup flag was passed, i.e. the config should be (re)written.
    fn wants_setup(&self) -> bool {
        self.agent.is_some() || self.workspace.is_some()
    }
}

/// One state change, written to stdout as a single JSON line.
#[derive(Debug, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    /// The config loaded; emitted once at startup and after a setup rewrite.
    Config {
        path: String,
        agent_id: Option<&'static str>,
        agent_name: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        provider_id: Option<String>,
        workspace: String,
        paired: bool,
        web_url: String,
    },
    /// A chosen agent's npm ACP adapter is installing.
    InstallingAdapter { package: &'static str },
    /// The adapter install finished.
    AdapterInstalled { package: &'static str },
    /// A pairing is open and waiting for web approval.
    Pairing {
        code: String,
        url: String,
        expires_at: chrono::DateTime<chrono::Utc>,
    },
    /// The pairing was approved and the credential persisted.
    Paired { harness_id: String },
    /// The serving core is up on the stored credential.
    Running { harness_id: String },
    /// The service is exiting on an error; the message is user-facing.
    Fatal { message: String },
}

fn emit(event: &Event) {
    use std::io::Write as _;

    let line = serde_json::to_string(event).expect("service events are plain data");
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

/// Report a fatal error as the last event before a non-zero exit.
pub fn emit_fatal(message: &str) {
    emit(&Event::Fatal {
        message: fatal_root_message(message),
    });
}

/// Reports render as decorated multi-line trees; an embedder shows one plain
/// sentence, so keep the root message alone.
fn fatal_root_message(message: &str) -> String {
    message
        .lines()
        .map(|line| line.trim().trim_start_matches('●').trim())
        .find(|line| !line.is_empty() && !line.starts_with('╰'))
        .unwrap_or(message)
        .to_owned()
}

/// Run headless until signaled or the monitored stdin closes.
pub async fn run(options: ServiceOptions) -> rootcause::Result<()> {
    let selection = ConfigSelection::resolve(options.config.clone(), options.profile.clone())?;
    let path = selection.path.clone();
    // Held until exit: the TUI shares this config, and one harness must not
    // be served twice.
    let _lock: ConfigLock = config::lock(&path)?;
    let shutdown = shutdown_requested(options.ignore_stdin_eof);
    tokio::pin!(shutdown);

    let daemon = tokio::select! {
        daemon = start(&selection, &options) => daemon?,
        () = &mut shutdown => return Ok(()),
    };

    loop {
        tokio::select! {
            () = &mut shutdown => break,
            () = tokio::time::sleep(DAEMON_WATCH) => {
                if !daemon.is_running() {
                    let logs = daemon.operational_logs().clone();
                    daemon.stop().await;
                    logs.flush().await;
                    rootcause::bail!("the serving core stopped unexpectedly");
                }
            }
        }
    }
    let logs = daemon.operational_logs().clone();
    daemon.stop().await;
    logs.flush().await;
    Ok(())
}

/// Configure, install, pair, and start the serving core.
async fn start(selection: &ConfigSelection, options: &ServiceOptions) -> rootcause::Result<Daemon> {
    let path = selection.path.as_path();
    if !path.exists() && !options.wants_setup() {
        rootcause::bail!(
            "no config at {}; pass --agent and --workspace to create one",
            path.display()
        );
    }
    if options.wants_setup() {
        let agent = options.agent.as_deref().map(installed_agent).transpose()?;
        configure(path, options, agent)?;
    }

    let config = Config::load(path)?;
    let commands = PathCommands::discover();
    let tools_root = acp_registry::default_tools_root().ok();
    let active_provider = select_active_provider(&config, options)?;

    let (resolved_provider, agent_id, agent_name, pending_install) = match &active_provider {
        Some(provider) => {
            let resolved =
                providers::resolve_provider_harness(provider, &commands, tools_root.as_deref())?;
            (
                Some(resolved.harness),
                resolved.agent_id,
                resolved.agent_name,
                resolved.pending_install,
            )
        }
        None => {
            let agent = agent_catalog::detected_for(&config.harness, &commands);
            let pending = agent
                .as_ref()
                .and_then(DetectedAgent::pending_install)
                .cloned();
            (
                None,
                agent.as_ref().map(|agent| agent.kind.id()),
                agent.as_ref().map(|agent| agent.name),
                pending,
            )
        }
    };

    emit(&Event::Config {
        path: path.display().to_string(),
        agent_id,
        agent_name,
        provider_id: active_provider.as_ref().map(|provider| provider.id.clone()),
        workspace: config.workspace.path.display().to_string(),
        paired: config
            .credentials
            .as_ref()
            .is_some_and(HarnessCredentials::is_valid),
        web_url: config.macro_api.web_url.clone(),
    });

    if let Some(install) = pending_install {
        emit(&Event::InstallingAdapter {
            package: install.package,
        });
        install
            .run()
            .await
            .map_err(|message| rootcause::report!("{message}"))?;
        emit(&Event::AdapterInstalled {
            package: install.package,
        });
    }

    let credentials = match config
        .credentials
        .clone()
        .filter(HarnessCredentials::is_valid)
    {
        Some(credentials) => credentials,
        None => pair(selection, &config).await?,
    };
    // Pairing persisted into the file; serve what is actually on disk, with
    // the active provider's harness & resolved environment applied on top.
    let mut config = Config::load(path)?;
    if let Some(harness) = resolved_provider {
        config.harness = harness;
    }
    let harness_id = credentials.harness_id.to_string();
    let daemon = Daemon::start(config, credentials, path, None).await?;
    crate::update::log::startup(
        daemon.operational_logs(),
        crate::telemetry::operational::Mode::Service,
        false,
        false,
        None,
    );
    emit(&Event::Running { harness_id });
    Ok(daemon)
}

/// Pick the active provider instance from `--provider-json`, `--provider`, or
/// `active_provider` in `macrod.toml`.
pub(crate) fn select_active_provider(
    config: &Config,
    options: &ServiceOptions,
) -> rootcause::Result<Option<ProviderInstanceConfig>> {
    if let Some(json_path) = &options.provider_json {
        let raw = std::fs::read_to_string(json_path).context(format!(
            "failed to read provider JSON at {}",
            json_path.display()
        ))?;
        let provider: ProviderInstanceConfig = serde_json::from_str(&raw)
            .context(format!("invalid provider JSON at {}", json_path.display()))?;
        provider.validate()?;
        if !provider.enabled {
            return Err(ProviderError::Disabled { id: provider.id }.into());
        }
        return Ok(Some(provider));
    }

    let requested_id = options
        .provider
        .as_deref()
        .or(config.active_provider.as_deref());
    let Some(id) = requested_id else {
        return Ok(None);
    };

    let provider = config
        .providers
        .iter()
        .find(|candidate| candidate.id == id)
        .ok_or_else(|| ProviderError::NotFound { id: id.to_owned() })?;
    provider.validate()?;
    if !provider.enabled {
        return Err(ProviderError::Disabled {
            id: provider.id.clone(),
        }
        .into());
    }
    Ok(Some(provider.clone()))
}

/// Open one pairing and poll it to a claimed credential.
///
/// One code per invocation on purpose: an expired or consumed pairing ends the
/// process, and the embedder decides whether to start over.
async fn pair(
    selection: &ConfigSelection,
    config: &Config,
) -> rootcause::Result<HarnessCredentials> {
    let client = PairingClient::new(config);
    let created = client
        .start(selection.pairing_name(&machine_name()))
        .await?;
    emit(&Event::Pairing {
        code: created.code.clone(),
        url: config.macro_api.pairing_approval_url(&created.code),
        expires_at: created.expires_at,
    });
    let interval = Duration::from_secs(created.poll_interval_seconds.max(1));
    loop {
        tokio::time::sleep(interval).await;
        if created.expires_at <= chrono::Utc::now() {
            rootcause::bail!("the pairing code expired before it was approved");
        }
        match client
            .claim(created.pairing_id, &created.device_secret)
            .await?
        {
            ClaimStatus::Pending => {}
            ClaimStatus::Claimed(credentials) => {
                ConfigForm::load(&selection.path)?.persist_credentials(&credentials)?;
                emit(&Event::Paired {
                    harness_id: credentials.harness_id.to_string(),
                });
                return Ok(credentials);
            }
            ClaimStatus::Gone(reason) => rootcause::bail!("{reason}"),
        }
    }
}

/// Create or edit the config from setup flags, comment-preservingly.
/// `agent` is the resolved launch for `options.agent`, when one was named.
pub(crate) fn configure(
    path: &Path,
    options: &ServiceOptions,
    agent: Option<DetectedAgent>,
) -> rootcause::Result<()> {
    if let Some(workspace) = &options.workspace {
        std::fs::create_dir_all(workspace).context(format!(
            "could not create the workspace at {}",
            workspace.display()
        ))?;
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).context(format!(
            "could not create the config directory at {}",
            parent.display()
        ))?;
    }

    if !path.exists() {
        let agent = agent
            .as_ref()
            .ok_or_else(|| rootcause::report!("creating a config needs --agent"))?;
        let workspace = options
            .workspace
            .as_deref()
            .ok_or_else(|| rootcause::report!("creating a config needs --workspace"))?;
        return ConfigForm::create(path, agent, workspace);
    }
    let mut form = ConfigForm::load(path)?;
    form.drop_retired_settings();
    if let Some(agent) = &agent {
        form.apply_agent(agent);
        if options.provider.is_none() && options.provider_json.is_none() {
            form.clear_active_provider();
        }
    }
    if let Some(workspace) = &options.workspace {
        form.apply_text(Setting::Workspace, &workspace.to_string_lossy())
            .map_err(|message| rootcause::report!("{message}"))?;
    }
    form.save()
}

pub(crate) fn installed_agent(id: &str) -> rootcause::Result<DetectedAgent> {
    let commands = PathCommands::discover();
    agent_catalog::discover(&commands)
        .into_iter()
        .find(|agent| agent.kind.id() == id)
        .ok_or_else(|| {
            rootcause::report!(
                "agent `{id}` is not installed on this machine; run `macrod detect-agents`"
            )
        })
}

/// Resolve when the embedder or operator asks the service to stop: SIGTERM,
/// Ctrl-C, or stdin reaching EOF (the embedding process exited).
async fn shutdown_requested(ignore_stdin_eof: bool) {
    let stdin_eof = stdin_closed(tokio::io::stdin(), ignore_stdin_eof);
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("installing a SIGTERM handler never fails");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
            () = stdin_eof => {}
        }
    }
    #[cfg(not(unix))]
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = stdin_eof => {}
    }
}

async fn stdin_closed(mut stdin: impl tokio::io::AsyncRead + Unpin, ignore_eof: bool) {
    if ignore_eof {
        std::future::pending::<()>().await;
    }
    let mut buffer = [0u8; 256];
    loop {
        match stdin.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

/// The `detect-agents` answer: installed agents in product-preference order,
/// plus full T3-style diagnostics for every built-in preset.
#[derive(Debug, Serialize)]
struct DetectedAgents {
    agents: Vec<DetectedAgentReport>,
    all_presets: Vec<PresetDiagnosticReport>,
}

/// One installed agent, as reported to an embedder.
#[derive(Debug, Serialize)]
struct DetectedAgentReport {
    /// Stable preset id, accepted by `service --agent`.
    id: &'static str,
    /// Human-readable name.
    name: &'static str,
    /// Short explanation for adapter-backed launchers.
    note: Option<&'static str>,
    /// Whether selecting this agent still downloads an ACP adapter first.
    needs_install: bool,
}

/// Diagnostic view of one built-in preset, installed or not.
#[derive(Debug, Serialize)]
struct PresetDiagnosticReport {
    id: &'static str,
    name: &'static str,
    installed: bool,
    missing: Vec<&'static str>,
    binary_path: Option<String>,
    note: Option<&'static str>,
    needs_install: bool,
    is_default: bool,
    supports_custom_provider: bool,
    launch_command: String,
    launch_args: Vec<String>,
}

/// The ACP agents installed on this machine, as a JSON document.
pub fn detect_agents_json() -> String {
    let commands = PathCommands::discover();
    detect_agents_json_with(&commands)
}

pub(crate) fn detect_agents_json_with(commands: &dyn CommandLookup) -> String {
    let agents = agent_catalog::discover(commands)
        .into_iter()
        .map(|agent| DetectedAgentReport {
            id: agent.kind.id(),
            name: agent.name,
            note: agent.note,
            needs_install: agent.pending_install().is_some(),
        })
        .collect();
    let all_presets = agent_catalog::inspect_presets(commands)
        .into_iter()
        .map(|preset| PresetDiagnosticReport {
            id: preset.kind.id(),
            name: preset.name,
            installed: preset.installed,
            missing: preset.missing,
            binary_path: preset
                .binary_path
                .map(|path| path.to_string_lossy().into_owned()),
            note: preset.note,
            needs_install: preset.needs_install,
            is_default: preset.is_default,
            supports_custom_provider: preset.supports_custom_provider,
            launch_command: preset.launch_command,
            launch_args: preset.launch_args,
        })
        .collect();
    serde_json::to_string(&DetectedAgents {
        agents,
        all_presets,
    })
    .expect("agent reports are plain data")
}

/// List configured providers from `macrod.toml` as redacted JSON.
pub fn providers_list_json(
    config: Option<PathBuf>,
    profile: Option<ProfileName>,
) -> rootcause::Result<String> {
    let path = ConfigSelection::resolve(config, profile)?.path;
    providers_list_json_at(&path)
}

pub(crate) fn providers_list_json_at(path: &Path) -> rootcause::Result<String> {
    let output = if path.exists() {
        let config = Config::load(path)?;
        ProvidersListOutput {
            active_provider: config.active_provider,
            providers: config
                .providers
                .iter()
                .map(ProviderInstanceConfig::summary)
                .collect(),
        }
    } else {
        ProvidersListOutput {
            active_provider: None,
            providers: Vec::new(),
        }
    };
    Ok(serde_json::to_string(&output).expect("provider list is plain data"))
}

/// Persist `[[providers]]` and `active_provider` from a JSON stdin payload
/// into `macrod.toml` (with 0600 permissions on Unix) and return the redacted
/// JSON summary.
pub fn providers_set_json(
    config: Option<PathBuf>,
    profile: Option<ProfileName>,
    stdin_json: &str,
) -> rootcause::Result<String> {
    let path = ConfigSelection::resolve(config, profile)?.path;
    providers_set_json_at(&path, stdin_json)
}

pub(crate) fn providers_set_json_at(path: &Path, stdin_json: &str) -> rootcause::Result<String> {
    let payload: ProvidersSyncPayload =
        serde_json::from_str(stdin_json).context("invalid providers JSON payload on stdin")?;

    let (existing_active, existing_providers) = if path.exists() {
        let existing = Config::load(path)?;
        (existing.active_provider, existing.providers)
    } else {
        (None, Vec::new())
    };

    let (active_provider, providers) = providers::merge_and_validate_providers(
        existing_active.as_deref(),
        &existing_providers,
        payload,
    )?;

    let mut form = ConfigForm::load_or_default(path)?;
    form.set_providers(active_provider.as_deref(), &providers)?;

    let output = ProvidersListOutput {
        active_provider,
        providers: providers
            .iter()
            .map(ProviderInstanceConfig::summary)
            .collect(),
    };
    Ok(serde_json::to_string(&output).expect("provider list is plain data"))
}

/// The `inspect` answer: the service config's state, without running anything.
#[derive(Debug, Serialize)]
struct Inspection {
    config_path: String,
    exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    paired: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    harness_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_id: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_name: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    active_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    web_url: Option<String>,
}

/// Inspect the config `--config` or `--profile` names (else the default one)
/// as a JSON document.
pub fn inspect_json(
    config: Option<PathBuf>,
    profile: Option<ProfileName>,
) -> rootcause::Result<String> {
    let path = ConfigSelection::resolve(config, profile)?.path;
    let mut inspection = Inspection {
        config_path: path.display().to_string(),
        exists: path.exists(),
        error: None,
        paired: false,
        harness_id: None,
        agent_id: None,
        agent_name: None,
        active_provider: None,
        workspace: None,
        web_url: None,
    };
    if inspection.exists {
        match Config::load(&path) {
            Ok(config) => {
                let commands = PathCommands::discover();
                let agent = agent_catalog::detected_for(&config.harness, &commands);
                let credentials = config
                    .credentials
                    .as_ref()
                    .filter(|credentials| credentials.is_valid());
                inspection.paired = credentials.is_some();
                inspection.harness_id =
                    credentials.map(|credentials| credentials.harness_id.to_string());
                inspection.agent_id = agent.as_ref().map(|agent| agent.kind.id());
                inspection.agent_name = agent.as_ref().map(|agent| agent.name);
                inspection.active_provider = config.active_provider;
                inspection.workspace = Some(config.workspace.path.display().to_string());
                inspection.web_url = Some(config.macro_api.web_url.clone());
            }
            Err(error) => inspection.error = Some(format!("{error}")),
        }
    }
    Ok(serde_json::to_string(&inspection).expect("inspections are plain data"))
}
