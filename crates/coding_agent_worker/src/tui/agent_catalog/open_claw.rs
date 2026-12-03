use std::path::PathBuf;

use super::{AgentKind, AgentPreset, Availability, CommandLookup, direct, is_launch};
use crate::config::Harness;

pub(super) struct OpenClaw;

impl AgentPreset for OpenClaw {
    fn kind(&self) -> AgentKind {
        AgentKind::OpenClaw
    }

    fn name(&self) -> &'static str {
        "OpenClaw"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        direct(self, commands, "openclaw", ["acp"])
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        is_launch(harness, "openclaw", &["acp"])
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands
            .resolve("openclaw")
            .map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("openclaw", &["acp"])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("Native stdio ACP server")
        } else {
            Some("Install OpenClaw (`openclaw`) so `openclaw acp` is on PATH")
        }
    }
}
