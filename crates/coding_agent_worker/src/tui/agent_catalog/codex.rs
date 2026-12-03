use std::path::PathBuf;

use super::npm_adapter::NpmAdapter;
use super::{AgentKind, AgentPreset, Availability, CommandLookup};
use crate::config::Harness;

const ADAPTER: NpmAdapter = NpmAdapter {
    package: "@agentclientprotocol/codex-acp@1.8.0",
    bin: "codex-acp",
    cli: "codex",
    cli_path_env: "CODEX_PATH",
    cli_spawned_by_node: false,
};

pub(super) struct Codex;

impl AgentPreset for Codex {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn name(&self) -> &'static str {
        "Codex CLI"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        ADAPTER.detect(self, commands)
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        ADAPTER.recognizes(harness)
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands.resolve("codex").map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("codex-acp", &[])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("via npm ACP adapter")
        } else {
            Some("Install Codex CLI (`codex`) and `npm`")
        }
    }
}
