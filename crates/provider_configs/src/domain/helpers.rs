//! Pure validation, catalog, and harness environment resolution helpers for
//! provider configurations.

use std::collections::{BTreeMap, HashSet};

use super::models::{
    ApiProtocol, BuiltInHarnessDescriptor, DecryptedProviderInstance, HarnessKind,
    MAX_DISPLAY_NAME_CHARS, MAX_SLUG_LEN, ProviderConfigError, ProviderModelOption,
};

/// Static catalog of all 7 built-in harnesses supported by Macro.
#[must_use]
pub fn built_in_harnesses() -> Vec<BuiltInHarnessDescriptor> {
    vec![
        BuiltInHarnessDescriptor {
            id: "claude-code".to_owned(),
            display_name: "Claude Code".to_owned(),
            description:
                "Anthropic's Claude Code CLI over ACP; default harness for custom endpoints."
                    .to_owned(),
            cli_binary: "claude".to_owned(),
            default_protocol: ApiProtocol::Anthropic,
            auth_hint: "Sign in with `claude login` or supply ANTHROPIC_AUTH_TOKEN / custom URL."
                .to_owned(),
            supports_custom_endpoint: true,
        },
        BuiltInHarnessDescriptor {
            id: "antigravity".to_owned(),
            display_name: "Antigravity CLI".to_owned(),
            description: "Google Antigravity agent CLI (`agy acp`) with multi-provider support."
                .to_owned(),
            cli_binary: "agy".to_owned(),
            default_protocol: ApiProtocol::Google,
            auth_hint: "Sign in with `agy` or supply an API key and optional custom base URL."
                .to_owned(),
            supports_custom_endpoint: true,
        },
        BuiltInHarnessDescriptor {
            id: "codex".to_owned(),
            display_name: "Codex".to_owned(),
            description:
                "OpenAI Codex CLI over ACP with OpenAI Responses and compatible endpoints."
                    .to_owned(),
            cli_binary: "codex".to_owned(),
            default_protocol: ApiProtocol::OpenAiResponses,
            auth_hint: "Sign in with `codex login` or supply OPENAI_API_KEY / custom base URL."
                .to_owned(),
            supports_custom_endpoint: true,
        },
        BuiltInHarnessDescriptor {
            id: "opencode".to_owned(),
            display_name: "OpenCode".to_owned(),
            description: "Open-source OpenCode CLI supporting 75+ model providers over ACP."
                .to_owned(),
            cli_binary: "opencode".to_owned(),
            default_protocol: ApiProtocol::OpenAiCompatible,
            auth_hint: "Configure provider credentials in OpenCode or pass custom URL + API key."
                .to_owned(),
            supports_custom_endpoint: true,
        },
        BuiltInHarnessDescriptor {
            id: "hermes".to_owned(),
            display_name: "Hermes".to_owned(),
            description: "Nous Research Hermes agent CLI over ACP.".to_owned(),
            cli_binary: "hermes".to_owned(),
            default_protocol: ApiProtocol::OpenAiCompatible,
            auth_hint: "Configure Hermes credentials or pass custom URL + API key.".to_owned(),
            supports_custom_endpoint: true,
        },
        BuiltInHarnessDescriptor {
            id: "pi".to_owned(),
            display_name: "Pi".to_owned(),
            description: "Lightweight Pi coding agent CLI over ACP.".to_owned(),
            cli_binary: "pi".to_owned(),
            default_protocol: ApiProtocol::OpenAiCompatible,
            auth_hint: "Configure Pi provider credentials or pass custom URL + API key.".to_owned(),
            supports_custom_endpoint: true,
        },
        BuiltInHarnessDescriptor {
            id: "cursor".to_owned(),
            display_name: "Cursor".to_owned(),
            description: "Cursor Agent CLI and cloud sessions authenticated with a Cursor API key."
                .to_owned(),
            cli_binary: "cursor".to_owned(),
            default_protocol: ApiProtocol::OpenAiCompatible,
            auth_hint: "Authenticate with a Cursor API key (`crsr_...` / `grok_...`).".to_owned(),
            supports_custom_endpoint: false,
        },
    ]
}

/// Map a decrypted provider instance to the exact environment variables
/// expected by its chosen harness and wire protocol.
///
/// Explicit non-secret `env_vars` overrides are applied after protocol
/// defaults, and explicit `secret_env_vars` overrides are applied last so user
/// overrides always win. Matches `coding_agent_worker::providers::resolve_provider_env`.
#[must_use]
pub fn resolve_harness_env(decrypted: &DecryptedProviderInstance) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let base_url = decrypted
        .instance
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty());
    let api_key = decrypted
        .secrets
        .api_key
        .as_deref()
        .map(|key| key.trim())
        .filter(|key| !key.is_empty());

    match &decrypted.instance.harness {
        HarnessKind::ClaudeCode => {
            if let Some(url) = base_url {
                env.insert("ANTHROPIC_BASE_URL".to_owned(), url.to_owned());
                env.insert(
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(),
                    "1".to_owned(),
                );
            }
            if let Some(key) = api_key {
                env.insert("ANTHROPIC_AUTH_TOKEN".to_owned(), key.to_owned());
                // Clear ANTHROPIC_API_KEY so Claude Code uses ANTHROPIC_AUTH_TOKEN
                // without conflicting with a host environment key.
                env.insert("ANTHROPIC_API_KEY".to_owned(), String::new());
                env.insert(
                    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_owned(),
                    "1".to_owned(),
                );
            }
        }
        HarnessKind::Codex => {
            if let Some(url) = base_url {
                env.insert("OPENAI_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("OPENAI_API_KEY".to_owned(), key.to_owned());
            }
        }
        HarnessKind::Antigravity => {
            if let Some(url) = base_url {
                env.insert("ANTIGRAVITY_API_BASE_URL".to_owned(), url.to_owned());
            }
            apply_protocol_env(&mut env, decrypted.instance.api_protocol, base_url, api_key);
        }
        HarnessKind::OpenCode
        | HarnessKind::Hermes
        | HarnessKind::Pi
        | HarnessKind::AcpRegistry { .. }
        | HarnessKind::CustomAcp { .. } => {
            apply_protocol_env(&mut env, decrypted.instance.api_protocol, base_url, api_key);
        }
    }

    for (name, value) in &decrypted.instance.env_vars {
        env.insert(name.clone(), value.clone());
    }
    for (name, value) in &decrypted.secrets.secret_env_vars {
        env.insert(name.clone(), value.as_str().to_owned());
    }

    env
}

fn apply_protocol_env(
    env: &mut BTreeMap<String, String>,
    protocol: ApiProtocol,
    base_url: Option<&str>,
    api_key: Option<&str>,
) {
    match protocol {
        ApiProtocol::Anthropic => {
            if let Some(url) = base_url {
                env.insert("ANTHROPIC_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("ANTHROPIC_AUTH_TOKEN".to_owned(), key.to_owned());
                env.insert("ANTHROPIC_API_KEY".to_owned(), key.to_owned());
            }
        }
        ApiProtocol::OpenAiCompatible | ApiProtocol::OpenAiResponses => {
            if let Some(url) = base_url {
                env.insert("OPENAI_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("OPENAI_API_KEY".to_owned(), key.to_owned());
            }
        }
        ApiProtocol::Google => {
            if let Some(url) = base_url {
                env.insert("GOOGLE_GEMINI_BASE_URL".to_owned(), url.to_owned());
            }
            if let Some(key) = api_key {
                env.insert("GEMINI_API_KEY".to_owned(), key.to_owned());
                env.insert("GOOGLE_API_KEY".to_owned(), key.to_owned());
            }
        }
    }
}

/// Mask a plaintext API key into a safe display hint (`••••abcd` or `••••`).
#[must_use]
pub fn mask_api_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() >= 8 {
        let suffix: String = chars[chars.len() - 4..].iter().collect();
        format!("••••{suffix}")
    } else {
        "••••".to_owned()
    }
}

/// Validate a provider slug (`1..=64` chars, `[a-z0-9][a-z0-9_-]*`).
pub fn validate_slug(slug: &str) -> Result<String, ProviderConfigError> {
    let trimmed = slug.trim();
    if !lazy_regex::regex_is_match!(r"^[a-z0-9][a-z0-9_-]{0,63}$", trimmed) {
        return Err(ProviderConfigError::InvalidSlug(trimmed.to_owned()));
    }
    Ok(trimmed.to_owned())
}

/// Derive a valid slug from a display name when the caller omits `slug`.
#[must_use]
pub fn normalize_slug_from_display_name(display_name: &str) -> String {
    let mut slug = String::new();
    let mut last_sep = false;

    for ch in display_name.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            slug.push(lower);
            last_sep = false;
        } else if (lower == '-' || lower == '_' || lower.is_ascii_whitespace() || !lower.is_ascii())
            && !slug.is_empty()
            && !last_sep
        {
            slug.push('-');
            last_sep = true;
        }
        if slug.len() >= MAX_SLUG_LEN {
            break;
        }
    }

    let trimmed = slug.trim_matches(|ch| ch == '-' || ch == '_');
    if trimmed.is_empty() {
        "provider".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Validate a trimmed display name (1..=120 characters).
pub fn validate_display_name(raw: &str) -> Result<String, ProviderConfigError> {
    let trimmed = raw.trim();
    let chars = trimmed.chars().count();
    if chars == 0 || chars > MAX_DISPLAY_NAME_CHARS {
        return Err(ProviderConfigError::InvalidDisplayName);
    }
    Ok(trimmed.to_owned())
}

/// Validate an optional `http://` or `https://` base URL with a non-empty host
/// and no embedded credentials, query string, or fragment.
pub fn validate_base_url(raw: &str) -> Result<String, ProviderConfigError> {
    let trimmed = raw.trim();
    let parsed = url::Url::parse(trimmed).map_err(|_| {
        ProviderConfigError::InvalidBaseUrl("must be a valid http:// or https:// URL")
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ProviderConfigError::InvalidBaseUrl(
            "scheme must be http or https",
        ));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(ProviderConfigError::InvalidBaseUrl(
            "URL must include a host",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ProviderConfigError::InvalidBaseUrl(
            "URL must not contain userinfo credentials",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(ProviderConfigError::InvalidBaseUrl(
            "URL must not contain a query string or fragment",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate environment variable names (non-empty, no `=`, `\0`, or whitespace).
pub fn validate_env_var_key(key: &str) -> Result<String, ProviderConfigError> {
    let trimmed = key.trim();
    if trimmed.is_empty()
        || trimmed.contains('=')
        || trimmed.contains('\0')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(ProviderConfigError::InvalidEnvVarKey(key.to_owned()));
    }
    Ok(trimmed.to_owned())
}

/// Normalize and deduplicate a list of model options, rejecting empty IDs.
pub fn normalize_custom_models(
    models: Vec<ProviderModelOption>,
) -> Result<Vec<ProviderModelOption>, ProviderConfigError> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::with_capacity(models.len());

    for option in models {
        let id = option.id.trim().to_owned();
        if id.is_empty() {
            return Err(ProviderConfigError::InvalidModelId);
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = option
            .label
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        normalized.push(ProviderModelOption { id, label });
    }

    Ok(normalized)
}
