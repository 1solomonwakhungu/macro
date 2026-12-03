use std::path::PathBuf;

use super::{AgentKind, AgentPreset, Availability, CommandLookup, direct, is_launch};
use crate::config::Harness;

pub(super) struct Hermes;

impl AgentPreset for Hermes {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }

    fn name(&self) -> &'static str {
        "Hermes Agent"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        if commands.resolve("hermes").is_some() {
            direct(self, commands, "hermes", ["acp"])
        } else {
            direct(self, commands, "hermes-acp", [])
        }
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        is_launch(harness, "hermes", &["acp"]) || is_launch(harness, "hermes-acp", &[])
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands
            .resolve("hermes")
            .or_else(|| commands.resolve("hermes-acp"))
            .map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("hermes", &["acp"])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("Native stdio ACP server")
        } else {
            Some("Install Hermes (`hermes` or `hermes-acp`) on PATH")
        }
    }
}
