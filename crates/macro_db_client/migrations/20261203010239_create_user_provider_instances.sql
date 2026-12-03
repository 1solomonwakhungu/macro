-- The foreign key to "User" briefly locks it against writes; don't queue
-- behind a long transaction.
SET LOCAL lock_timeout = '5s';

-- User-configured AI provider instances (built-in CLI harnesses, ACP Registry
-- agents, and custom provider URL + API key endpoints). Secrets are stored
-- exclusively as ciphertext (AWS KMS or local AES-256-GCM) bound to both
-- `user_id` and `id`. Rows are deleted when the owning user is deleted.
CREATE TABLE IF NOT EXISTS user_provider_instances (
    id UUID PRIMARY KEY,
    user_id TEXT NOT NULL REFERENCES "User"(id) ON DELETE CASCADE,
    slug TEXT NOT NULL,
    display_name TEXT NOT NULL,
    provider_kind TEXT NOT NULL,
    harness JSONB NOT NULL,
    api_protocol TEXT NOT NULL,
    base_url TEXT,
    secrets_ciphertext BYTEA,
    encryption_version SMALLINT,
    kms_key_id TEXT,
    api_key_hint TEXT,
    env_vars JSONB NOT NULL DEFAULT '{}'::jsonb,
    secret_env_keys TEXT[] NOT NULL DEFAULT '{}',
    acp_registry_id TEXT,
    custom_command TEXT,
    custom_args TEXT[] NOT NULL DEFAULT '{}',
    default_model_id TEXT,
    custom_models JSONB NOT NULL DEFAULT '[]'::jsonb,
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    is_default_for_workspace_ai BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT user_provider_instances_slug_not_empty CHECK (slug <> ''),
    CONSTRAINT user_provider_instances_display_name_not_empty CHECK (display_name <> ''),
    CONSTRAINT user_provider_instances_secrets_consistent CHECK (
        (secrets_ciphertext IS NULL AND encryption_version IS NULL AND kms_key_id IS NULL)
        OR (
            secrets_ciphertext IS NOT NULL
            AND octet_length(secrets_ciphertext) > 0
            AND encryption_version IS NOT NULL
            AND encryption_version > 0
            AND kms_key_id IS NOT NULL
            AND kms_key_id <> ''
        )
    ),
    CONSTRAINT user_provider_instances_user_slug_unique UNIQUE (user_id, slug)
);

CREATE INDEX IF NOT EXISTS user_provider_instances_user_created_idx
    ON user_provider_instances (user_id, created_at, id);

CREATE UNIQUE INDEX IF NOT EXISTS user_provider_instances_user_default_workspace_ai_uq
    ON user_provider_instances (user_id)
    WHERE is_default_for_workspace_ai = TRUE;
