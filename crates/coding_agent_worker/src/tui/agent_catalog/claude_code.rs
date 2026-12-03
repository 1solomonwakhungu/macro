use std::path::PathBuf;

use super::npm_adapter::NpmAdapter;
use super::{AgentKind, AgentPreset, Availability, CommandLookup};
use crate::config::Harness;

const ADAPTER: NpmAdapter = NpmAdapter {
    package: "@agentclientprotocol/claude-agent-acp@0.73.0",
    bin: "claude-agent-acp",
    cli: "claude",
    cli_path_env: "CLAUDE_CODE_EXECUTABLE",
    cli_spawned_by_node: true,
};

pub(super) struct ClaudeCode;

impl AgentPreset for ClaudeCode {
    fn kind(&self) -> AgentKind {
        AgentKind::ClaudeCode
    }

    fn name(&self) -> &'static str {
        "Claude Code"
    }

    fn detect(&self, commands: &dyn CommandLookup) -> Availability {
        ADAPTER.detect(self, commands)
    }

    fn recognizes(&self, harness: &Harness) -> bool {
        ADAPTER.recognizes(harness)
    }

    fn binary_path(&self, commands: &dyn CommandLookup) -> Option<PathBuf> {
        commands.resolve("claude").map(std::path::Path::to_path_buf)
    }

    fn default_launch(&self) -> (&'static str, &'static [&'static str]) {
        ("claude-agent-acp", &[])
    }

    fn diagnostic_note(&self, installed: bool) -> Option<&'static str> {
        if installed {
            Some("via npm ACP adapter")
        } else {
            Some("Install Claude Code (`claude`) and `npm`")
        }
    }
}
