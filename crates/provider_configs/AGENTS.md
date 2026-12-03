# provider_configs

## What it is

Per-user AI provider and harness configurations for Macro: built-in CLI harnesses (Claude Code, Antigravity CLI, Codex, OpenCode, Hermes, Pi, Cursor), ACP Registry agents, and custom provider URL + API key endpoints. Stores secrets encrypted at rest (AWS KMS or local AES-256-GCM), resolves harness environment variables, performs SSRF-safe model discovery, and caches the ACP Registry catalog.

## Start here

- `src/domain/models.rs`: Wire-aligned provider/harness enums, redacted `ProviderInstanceView`, `DecryptedProviderInstance`, built-in harness catalog, and `resolve_harness_env`.
- `src/domain/ports.rs`: Hexagonal port traits (`ProviderConfigRepo`, `ProviderSecretCipher`, `ModelDiscovery`, `AcpRegistryCatalog`, `ProviderConfigService`).
- `src/domain/service.rs`: Validation, slug generation, ownership-scoped CRUD, secret preservation on partial updates, and workspace AI provider resolution.
- `src/outbound/cipher.rs`: `KmsProviderSecretCipher` (reusing `cursor_api_key::cipher::KmsCiphertexts`), `LocalProviderSecretCipher` (AES-256-GCM + HKDF + AAD), `HybridProviderSecretCipher`, and `InMemoryProviderSecretCipher`.
- `src/outbound/pg_store.rs`: Compile-time SQLx persistence over `user_provider_instances`.
- `src/outbound/model_discovery.rs`: SSRF-safe `/v1/models` probe with DNS-pinning resolver and bounded body reads.
- `src/outbound/acp_registry.rs`: Cached ACP Registry HTTP client with built-in fallback snapshot.

## Scope

- Owns: `user_provider_instances` storage, secret encryption/decryption, validation, model discovery, and ACP Registry catalog caching.
- Not here: HTTP routes → `services/authentication_service` (`/providers`) and `services/agent_harness_service` (`/runtime/providers`); model execution → `crates/agent`.

## Boundaries

- Depends on: `cursor_api_key` (KMS seam), `macro_user_id`.
- Used by: `services/authentication_service`, `services/agent_harness_service`.

## Checks

- `cargo test -p provider_configs` (with `DATABASE_URL` set and `SQLX_OFFLINE` unset)
- `SQLX_OFFLINE=true cargo check -p provider_configs`

## Gotchas

- Never expose plaintext secrets in `ProviderInstanceView`, logs, or `Debug` output; all secrets are zeroized on drop via `Zeroizing<String>`.
- `RuntimeProviderConfig.env_vars` carries only explicit user `env_vars` + `secret_env_vars` (never duplicating `api_key`-derived protocol auth vars; `macrod` derives those at launch time).
- `HybridProviderSecretCipher::encrypt` prefers AWS KMS (v1) whenever configured and falls back to local AES-256-GCM (v2) only when KMS is absent; decryption dispatches on `encryption_version`.
- Custom provider instances default to `HarnessKind::ClaudeCode` when `harness` is omitted.
- `HttpModelDiscovery` blocks private/loopback/link-local/metadata/IPv4-compatible/NAT64/6to4 IPs and disables proxy env vars (`.no_proxy()`) unless `allow_private_hosts` is explicitly enabled.

## Related

- Rules: `.agents/rules/rust/architecture.md`, `.agents/rules/rust/security.md`, `.agents/rules/rust/db.md` · Skills: `cloud-storage-hexagonal-architecture`, `query-writing`
