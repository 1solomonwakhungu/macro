use std::path::PathBuf;

use super::{AgentKind, AgentPreset, Availability, CommandLookup, direct, is_launch};
use crate::config::Harness;

pub(super) struct OpenCode;

impl AgentPreset for OpenCode {
    fn kind(&self) -> AgentKind {
        AgentKind::OpenCode
    }

    fn name(&self) -> &'static str {
        "OpenCode"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        direct(self, commands, "opencode", ["acp"])
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        is_launch(harness, "opencode", &["acp"])
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands
            .resolve("opencode")
            .map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("opencode", &["acp"])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("Native stdio ACP server")
        } else {
            Some("Install OpenCode (`opencode`) so `opencode acp` is on PATH")
        }
    }
}
