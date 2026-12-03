#![deny(missing_docs)]
//! Per-user AI provider and harness configurations.
//!
//! Stores built-in CLI harnesses (Claude Code, Antigravity CLI, Codex,
//! OpenCode, Hermes, Pi, Cursor), ACP Registry agents, and custom provider
//! URL and API key instances. Secrets are encrypted at rest with AWS KMS or
//! local AES-256-GCM bound to both the owning user and the instance ID,
//! redacted in `Debug` output, and zeroized on drop.

/// Domain models, port traits, validation, and use-case orchestration.
pub mod domain;
/// Outbound adapters for encryption, PostgreSQL persistence, SSRF-safe model
/// discovery, and cached ACP Registry lookup.
pub mod outbound;
