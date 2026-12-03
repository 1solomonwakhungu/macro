//! Focused, comment-preserving edits to `macrod.toml`.

use std::path::{Path, PathBuf};

use rootcause::prelude::ResultExt as _;
use toml_edit::{DocumentMut, Item, value};

use super::agent_catalog::{DetectedAgent, name_for};
use crate::config::{Config, HarnessCredentials};
use crate::providers::{HarnessKind, ProviderInstanceConfig};

#[cfg(test)]
mod test;

mod environment {
    macro_env_var::maybe_env_var! {
        pub struct DevMode;
    }
}

const DEFAULT_CONFIG: &str = include_str!("../../default.macrod.toml");
const DEV_API_URL: &str = "https://dev-gateway.macro.com/agent-harness";
const DEV_STORAGE_URL: &str = "https://dev-gateway.macro.com/dss";
const DEV_WEB_URL: &str = "https://dev.macro.com/app";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deployment {
    Production,
    Development,
}

/// User-facing settings shown by the Config tab and Quickstart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// Installed ACP agent to launch.
    Agent,
    /// Directory sessions run in.
    Workspace,
    /// Native model override; empty uses the installed agent's default.
    HerdrModel,
    /// Optional arguments passed to the native agent.
    HerdrArguments,
    /// Location of managed clones and worktrees.
    HerdrStorage,
    /// Whether newly launched sessions take focus.
    HerdrFocus,
}

impl Setting {
    /// Display label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Workspace => "Workspace",
            Self::HerdrModel => "Model",
            Self::HerdrArguments => "Extra args",
            Self::HerdrStorage => "Storage",
            Self::HerdrFocus => "Open sessions",
        }
    }

    /// Whether the setting only applies to an agent running in herdr.
    pub fn is_herdr(self) -> bool {
        matches!(
            self,
            Self::HerdrModel | Self::HerdrArguments | Self::HerdrStorage | Self::HerdrFocus
        )
    }
}

/// Settings in keyboard navigation order. Machine-local only: the runtime's
/// name, ownership, and permission bypass are set on the web.
pub const SETTINGS: &[Setting] = &[Setting::Agent, Setting::Workspace];

/// Settings relevant to the currently selected agent.
pub fn settings(config: &Config) -> &'static [Setting] {
    if config
        .harness
        .args
        .first()
        .is_some_and(|arg| arg == "herdr-acp")
    {
        &[
            Setting::Agent,
            Setting::Workspace,
            Setting::HerdrModel,
            Setting::HerdrArguments,
            Setting::HerdrStorage,
            Setting::HerdrFocus,
        ]
    } else {
        SETTINGS
    }
}

/// The config document being viewed and edited.
pub struct ConfigForm {
    path: PathBuf,
    doc: DocumentMut,
}

impl ConfigForm {
    /// Load an existing config as an editable document.
    pub fn load(path: &Path) -> rootcause::Result<Self> {
        let raw = std::fs::read_to_string(path)
            .context(format!("failed to read config at {}", path.display()))?;
        let doc = raw
            .parse::<DocumentMut>()
            .context(format!("invalid TOML at {}", path.display()))?;
        Ok(Self {
            path: path.to_owned(),
            doc,
        })
    }

    /// Create a config from embedded defaults, selecting dev when `DEV_MODE` is present.
    pub fn create(path: &Path, agent: &DetectedAgent, workspace: &Path) -> rootcause::Result<()> {
        let deployment = if environment::DevMode::new().is_some() {
            Deployment::Development
        } else {
            Deployment::Production
        };
        Self::create_for_deployment(path, agent, workspace, deployment)
    }

    fn create_for_deployment(
        path: &Path,
        agent: &DetectedAgent,
        workspace: &Path,
        deployment: Deployment,
    ) -> rootcause::Result<()> {
        if !workspace.is_absolute() || !workspace.is_dir() {
            rootcause::bail!("the Quickstart workspace must be an existing absolute directory");
        }
        let doc = DEFAULT_CONFIG
            .parse::<DocumentMut>()
            .expect("the embedded macrod config template must be valid TOML");
        let mut form = Self {
            path: path.to_owned(),
            doc,
        };
        form.apply_agent(agent);
        form.set_string("workspace", "path", &workspace.to_string_lossy());
        if deployment == Deployment::Development {
            form.set_string("macro", "api_url", DEV_API_URL);
            form.set_string("macro", "storage_url", DEV_STORAGE_URL);
            form.set_string("macro", "web_url", DEV_WEB_URL);
        }
        form.save()
    }

    /// Display a user-facing setting from the validated config.
    pub fn display(&self, setting: Setting, config: &Config) -> String {
        match setting {
            Setting::Agent => name_for(&config.harness)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Custom ({})", config.harness.command)),
            Setting::Workspace => config.workspace.path.display().to_string(),
            Setting::HerdrModel => config
                .herdr
                .model
                .clone()
                .unwrap_or_else(|| "Agent default".to_owned()),
            Setting::HerdrArguments => shell_words::join(&config.herdr.arguments),
            Setting::HerdrStorage => config
                .herdr
                .storage_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "Automatic (~/.macrod/herdr)".to_owned()),
            Setting::HerdrFocus => if config.herdr.focus {
                "Foreground"
            } else {
                "Background"
            }
            .to_owned(),
        }
    }

    /// Current editable text for a setting that accepts typed input.
    pub fn edit_value(&self, setting: Setting) -> String {
        match setting {
            Setting::Workspace => self.string("workspace", "path").unwrap_or_default(),
            Setting::HerdrModel => self.string("herdr", "model").unwrap_or_default(),
            Setting::HerdrStorage => self.string("herdr", "storage_path").unwrap_or_default(),
            Setting::HerdrArguments => shell_words::join(
                self.doc
                    .get("herdr")
                    .and_then(|section| section.get("arguments"))
                    .and_then(Item::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(toml_edit::Value::as_str),
            ),
            Setting::Agent | Setting::HerdrFocus => String::new(),
        }
    }

    /// Apply typed input to a text setting.
    pub fn apply_text(&mut self, setting: Setting, input: &str) -> Result<(), String> {
        let input = input.trim();
        match setting {
            Setting::Workspace => {
                if input.is_empty() {
                    return Err("Workspace must not be empty".to_owned());
                }
                if !Path::new(input).is_absolute() {
                    return Err("Workspace must be an absolute path".to_owned());
                }
                if !Path::new(input).is_dir() {
                    return Err("Workspace must be an existing directory".to_owned());
                }
                self.set_string("workspace", "path", input);
            }
            Setting::HerdrModel | Setting::HerdrStorage => {
                let key = if setting == Setting::HerdrModel {
                    "model"
                } else {
                    "storage_path"
                };
                if input.is_empty() {
                    self.remove("herdr", key);
                } else {
                    if setting == Setting::HerdrStorage && !Path::new(input).is_absolute() {
                        return Err(
                            "Storage must be an absolute path, or empty for automatic".to_owned()
                        );
                    }
                    self.set_string("herdr", key, input);
                }
            }
            Setting::HerdrArguments => {
                let words = shell_words::split(input).map_err(|error| error.to_string())?;
                let mut args = toml_edit::Array::new();
                for word in words {
                    args.push(word);
                }
                self.doc["herdr"].or_insert(toml_edit::table())["arguments"] = value(args);
            }
            Setting::Agent | Setting::HerdrFocus => {
                return Err(format!("{} is selected rather than typed", setting.label()));
            }
        }
        Ok(())
    }

    /// Apply a detected agent's concrete launch specification.
    pub fn apply_agent(&mut self, agent: &DetectedAgent) {
        let current = self
            .doc
            .get("harness")
            .and_then(|section| section.get("args"))
            .and_then(Item::as_array)
            .map(|args| {
                args.iter()
                    .filter_map(toml_edit::Value::as_str)
                    .collect::<Vec<_>>()
            });
        if current.as_deref()
            != Some(
                agent
                    .launch
                    .args
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .as_slice(),
            )
        {
            self.remove("herdr", "model");
            self.remove("herdr", "arguments");
        }
        self.set_string("harness", "command", &agent.launch.command);
        let mut args = toml_edit::Array::new();
        for arg in &agent.launch.args {
            args.push(arg.as_str());
        }
        let section = self.doc["harness"].or_insert(toml_edit::table());
        section["args"] = value(args);
        // Replaced, not merged: the previous agent's variables name its CLI,
        // not this one's.
        if agent.launch.env.is_empty() {
            if let Some(table) = section.as_table_like_mut() {
                table.remove("env");
            }
        } else {
            let mut env = toml_edit::InlineTable::new();
            for (name, path) in &agent.launch.env {
                env.insert(name, path.as_str().into());
            }
            section["env"] = value(env);
        }
    }

    /// Apply Quickstart values to this document without replacing other settings.
    pub fn apply_quickstart(&mut self, agent: &DetectedAgent, workspace: &Path) {
        self.apply_agent(agent);
        self.set_string("workspace", "path", &workspace.to_string_lossy());
    }

    /// Toggle whether a new native session takes focus.
    pub fn toggle_herdr_focus(&mut self, config: &Config) {
        self.doc["herdr"].or_insert(toml_edit::table())["focus"] = value(!config.herdr.focus);
    }

    /// Point the daemon at a deployment's agent-harness, storage, and web URLs.
    pub fn set_deployment_urls(&mut self, api_url: &str, storage_url: &str, web_url: &str) {
        self.set_string("macro", "api_url", api_url);
        self.set_string("macro", "storage_url", storage_url);
        self.set_string("macro", "web_url", web_url);
    }

    /// Set the computer-reachable egress base from enrollment.
    pub fn set_egress_url(&mut self, url: &str) {
        self.set_string("macro", "egress_url", url);
    }

    /// Persist the credential minted by pairing in this config document.
    pub fn persist_credentials(
        &mut self,
        credentials: &HarnessCredentials,
    ) -> rootcause::Result<()> {
        self.set_string(
            "credentials",
            "harness_id",
            &credentials.harness_id.to_string(),
        );
        self.set_string("credentials", "token", &credentials.token);
        match credentials.pairing_id {
            Some(pairing_id) => {
                self.set_string("credentials", "pairing_id", &pairing_id.to_string())
            }
            None => self.remove("credentials", "pairing_id"),
        }
        self.save()
    }

    /// Load an existing config as an editable document, or initialize from the
    /// embedded defaults when the file does not exist yet.
    pub fn load_or_default(path: &Path) -> rootcause::Result<Self> {
        if path.exists() {
            return Self::load(path);
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).context(format!(
                "could not create the config directory at {}",
                parent.display()
            ))?;
        }
        let doc = DEFAULT_CONFIG
            .parse::<DocumentMut>()
            .expect("the embedded macrod config template must be valid TOML");
        let mut form = Self {
            path: path.to_owned(),
            doc,
        };
        if environment::DevMode::new().is_some() {
            form.set_deployment_urls(DEV_API_URL, DEV_STORAGE_URL, DEV_WEB_URL);
        }
        Ok(form)
    }

    /// Persist `active_provider` and `[[providers]]` comment-preservingly,
    /// validating the complete config before writing with 0600 permissions.
    pub fn set_providers(
        &mut self,
        active_provider: Option<&str>,
        providers: &[ProviderInstanceConfig],
    ) -> rootcause::Result<()> {
        match active_provider {
            Some(id) => {
                self.doc["active_provider"] = value(id);
            }
            None => {
                self.doc.remove("active_provider");
            }
        }

        if providers.is_empty() {
            self.doc.remove("providers");
        } else {
            let mut tables = toml_edit::ArrayOfTables::new();
            for provider in providers {
                let mut table = toml_edit::Table::new();
                table["id"] = value(provider.id.as_str());
                table["display_name"] = value(provider.display_name.as_str());
                table["harness"] = value(harness_inline_table(&provider.harness));
                table["api_protocol"] = value(provider.api_protocol.as_ref());
                if let Some(base_url) = &provider.base_url {
                    table["base_url"] = value(base_url.as_str());
                }
                if let Some(api_key) = &provider.api_key {
                    table["api_key"] = value(api_key.as_str());
                }
                if !provider.env_vars.is_empty() {
                    let mut env_table = toml_edit::InlineTable::new();
                    for (key, val) in &provider.env_vars {
                        env_table.insert(key, val.as_str().into());
                    }
                    table["env_vars"] = value(env_table);
                }
                if !provider.models.is_empty() {
                    let mut models = toml_edit::Array::new();
                    for model in &provider.models {
                        models.push(model.as_str());
                    }
                    table["models"] = value(models);
                }
                if let Some(default_model) = &provider.default_model {
                    table["default_model"] = value(default_model.as_str());
                }
                table["enabled"] = value(provider.enabled);
                tables.push(table);
            }
            self.doc["providers"] = Item::ArrayOfTables(tables);
        }

        self.save()
    }

    /// Clear any persisted `active_provider` selection without deleting saved
    /// `[[providers]]` entries.
    pub fn clear_active_provider(&mut self) {
        self.doc.remove("active_provider");
    }

    /// Remove the embedded credential while preserving the rest of the file.
    pub fn clear_credentials(&mut self) -> rootcause::Result<()> {
        self.doc.remove("credentials");
        self.save()
    }

    /// Remove keys older releases wrote that macrod no longer reads: `[identity]`
    /// and `scope` in `[credentials]` (now set on the web), and the webhook
    /// `[server]` table. Setup runs where no one can edit the file by hand, so
    /// it drops them instead of failing on them.
    pub fn drop_retired_settings(&mut self) {
        self.doc.remove("identity");
        self.doc.remove("server");
        self.remove("credentials", "scope");
    }

    /// Validate the complete document and write it out.
    pub fn save(&self) -> rootcause::Result<()> {
        let rendered = self.doc.to_string();
        toml::from_str::<Config>(&rendered)
            .context("the edited config would not load; the value was rejected before writing")?;
        write_sensitive(&self.path, rendered.as_bytes())
            .context(format!("failed to write config at {}", self.path.display()))?;
        Ok(())
    }

    fn string(&self, section: &str, key: &str) -> Option<String> {
        self.doc
            .get(section)
            .and_then(|section| section.get(key))
            .and_then(Item::as_str)
            .map(str::to_owned)
    }

    fn set_string(&mut self, section: &str, key: &str, input: &str) {
        let section = self.doc[section].or_insert(toml_edit::table());
        section[key] = value(input);
    }

    fn remove(&mut self, section: &str, key: &str) {
        if let Some(table) = self.doc.get_mut(section).and_then(Item::as_table_like_mut) {
            table.remove(key);
        }
    }
}

fn harness_inline_table(harness: &HarnessKind) -> toml_edit::InlineTable {
    let mut table = toml_edit::InlineTable::new();
    match harness {
        HarnessKind::ClaudeCode => {
            table.insert("kind", "claude-code".into());
        }
        HarnessKind::Antigravity => {
            table.insert("kind", "antigravity".into());
        }
        HarnessKind::Codex => {
            table.insert("kind", "codex".into());
        }
        HarnessKind::OpenCode => {
            table.insert("kind", "opencode".into());
        }
        HarnessKind::Hermes => {
            table.insert("kind", "hermes".into());
        }
        HarnessKind::Pi => {
            table.insert("kind", "pi".into());
        }
        HarnessKind::AcpRegistry { agent_id } => {
            table.insert("kind", "acp-registry".into());
            table.insert("agent_id", agent_id.as_str().into());
        }
        HarnessKind::CustomAcp { command, args } => {
            table.insert("kind", "custom-acp".into());
            table.insert("command", command.as_str().into());
            if !args.is_empty() {
                let mut array = toml_edit::Array::new();
                for arg in args {
                    array.push(arg.as_str());
                }
                table.insert("args", toml_edit::Value::Array(array));
            }
        }
    }
    table
}

fn write_sensitive(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(0o600);
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    let mut file = options.open(path)?;
    file.write_all(contents)
}
