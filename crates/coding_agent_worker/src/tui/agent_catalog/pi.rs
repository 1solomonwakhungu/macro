use std::path::PathBuf;

use super::npm_adapter::NpmAdapter;
use super::{AgentKind, AgentPreset, Availability, CommandLookup};
use crate::config::Harness;

const ADAPTER: NpmAdapter = NpmAdapter {
    package: "pi-acp@0.0.35",
    bin: "pi-acp",
    cli: "pi",
    cli_path_env: "PI_PATH",
    cli_spawned_by_node: true,
};

pub(super) struct Pi;

impl AgentPreset for Pi {
    fn kind(&self) -> AgentKind {
        AgentKind::Pi
    }

    fn name(&self) -> &'static str {
        "Pi"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        ADAPTER.detect(self, commands)
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        ADAPTER.recognizes(harness)
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands.resolve("pi").map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("pi-acp", &[])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("via npm ACP adapter")
        } else {
            Some("Install `pi` CLI and `npm` to launch via `pi-acp`")
        }
    }
}
