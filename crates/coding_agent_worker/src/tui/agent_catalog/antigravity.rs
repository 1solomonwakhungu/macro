use std::path::PathBuf;

use super::{AgentKind, AgentPreset, Availability, CommandLookup, direct, is_launch};
use crate::config::Harness;

pub(super) struct Antigravity;

impl AgentPreset for Antigravity {
    fn kind(&self) -> AgentKind {
        AgentKind::Antigravity
    }

    fn name(&self) -> &'static str {
        "Antigravity CLI"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        direct(self, commands, "agy", ["acp"])
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        is_launch(harness, "agy", &["acp"])
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands.resolve("agy").map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("agy", &["acp"])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("Native stdio ACP server")
        } else {
            Some("Install Antigravity CLI (`agy`) so `agy acp` is on PATH")
        }
    }
}
