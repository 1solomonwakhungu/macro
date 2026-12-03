//! PostgreSQL repository adapter over `user_provider_instances`.
//!
//! Uses compile-time `sqlx::query!` / `sqlx::query_scalar!` macros exclusively,
//! scopes every query to `user_id`, bounds list queries, and executes multi-row
//! reads/writes under a `5s` `SET LOCAL statement_timeout`. Never decrypts secrets.

#[cfg(test)]
mod test;

use std::collections::BTreeMap;
use std::str::FromStr as _;

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::domain::models::{
    ApiProtocol, EncryptedProviderSecrets, HarnessKind, ProviderConfigError, ProviderInstanceView,
    ProviderKind, ProviderModelOption, StoredProviderInstance,
};
use crate::domain::ports::ProviderConfigRepo;

/// Hard upper bound on list queries per user (above `MAX_INSTANCES_PER_USER`).
const LIST_LIMIT: i64 = 200;

/// Postgres unique violation SQLSTATE code.
const PG_UNIQUE_VIOLATION: &str = "23505";

/// Constraint name for per-user unique provider slug.
const USER_SLUG_UNIQUE_CONSTRAINT: &str = "user_provider_instances_user_slug_unique";

/// PostgreSQL adapter implementing [`ProviderConfigRepo`].
#[derive(Clone)]
pub struct PgProviderConfigRepo {
    pool: PgPool,
}

impl PgProviderConfigRepo {
    /// Wrap a `PgPool`.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

struct RawRow {
    id: Uuid,
    user_id: String,
    slug: String,
    display_name: String,
    provider_kind: String,
    harness: serde_json::Value,
    api_protocol: String,
    base_url: Option<String>,
    secrets_ciphertext: Option<Vec<u8>>,
    encryption_version: Option<i16>,
    kms_key_id: Option<String>,
    api_key_hint: Option<String>,
    env_vars: serde_json::Value,
    secret_env_keys: Vec<String>,
    acp_registry_id: Option<String>,
    custom_command: Option<String>,
    custom_args: Vec<String>,
    default_model_id: Option<String>,
    custom_models: serde_json::Value,
    enabled: bool,
    is_default_for_workspace_ai: bool,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn storage_err(err: impl std::error::Error + Send + Sync + 'static) -> ProviderConfigError {
    ProviderConfigError::Storage(rootcause::Report::new(err).into_dynamic())
}

fn decode_row(row: RawRow) -> Result<StoredProviderInstance, ProviderConfigError> {
    let provider_kind = ProviderKind::from_str(&row.provider_kind).map_err(storage_err)?;
    let harness: HarnessKind = serde_json::from_value(row.harness).map_err(storage_err)?;
    let api_protocol = ApiProtocol::from_str(&row.api_protocol).map_err(storage_err)?;
    let env_vars: BTreeMap<String, String> =
        serde_json::from_value(row.env_vars).map_err(storage_err)?;
    let custom_models: Vec<ProviderModelOption> =
        serde_json::from_value(row.custom_models).map_err(storage_err)?;

    let encrypted_secrets = match (
        row.secrets_ciphertext,
        row.encryption_version,
        row.kms_key_id,
    ) {
        (Some(ciphertext), Some(encryption_version), Some(kms_key_id)) => {
            Some(EncryptedProviderSecrets {
                ciphertext,
                encryption_version,
                kms_key_id,
            })
        }
        (None, None, None) => None,
        _ => {
            return Err(ProviderConfigError::Storage(
                rootcause::report!("inconsistent encrypted secrets columns").into_dynamic(),
            ));
        }
    };

    let has_api_key = row.api_key_hint.is_some();

    Ok(StoredProviderInstance {
        user_id: row.user_id,
        view: ProviderInstanceView {
            id: row.id,
            slug: row.slug,
            display_name: row.display_name,
            provider_kind,
            harness,
            api_protocol,
            base_url: row.base_url,
            has_api_key,
            api_key_hint: row.api_key_hint,
            env_vars,
            secret_env_keys: row.secret_env_keys,
            acp_registry_id: row.acp_registry_id,
            custom_command: row.custom_command,
            custom_args: row.custom_args,
            default_model_id: row.default_model_id,
            custom_models,
            enabled: row.enabled,
            is_default_for_workspace_ai: row.is_default_for_workspace_ai,
            created_at: row.created_at,
            updated_at: row.updated_at,
        },
        encrypted_secrets,
    })
}

fn map_write_error(err: sqlx::Error, slug: &str) -> ProviderConfigError {
    if let sqlx::Error::Database(ref db_err) = err
        && db_err.code().as_deref() == Some(PG_UNIQUE_VIOLATION)
        && db_err.constraint() == Some(USER_SLUG_UNIQUE_CONSTRAINT)
    {
        return ProviderConfigError::DuplicateSlug(slug.to_owned());
    }
    storage_err(err)
}

#[async_trait::async_trait]
impl ProviderConfigRepo for PgProviderConfigRepo {
    async fn list_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError> {
        let mut tx = self.pool.begin().await.map_err(storage_err)?;
        sqlx::query!("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;

        let rows = sqlx::query_as!(
            RawRow,
            r#"
            SELECT
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            FROM user_provider_instances
            WHERE user_id = $1
            ORDER BY created_at ASC, id ASC
            LIMIT $2
            "#,
            user_id,
            LIST_LIMIT,
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_err)?;

        tx.commit().await.map_err(storage_err)?;
        rows.into_iter().map(decode_row).collect()
    }

    async fn list_enabled_by_user(
        &self,
        user_id: &str,
    ) -> Result<Vec<StoredProviderInstance>, ProviderConfigError> {
        let mut tx = self.pool.begin().await.map_err(storage_err)?;
        sqlx::query!("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;

        let rows = sqlx::query_as!(
            RawRow,
            r#"
            SELECT
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            FROM user_provider_instances
            WHERE user_id = $1 AND enabled = TRUE
            ORDER BY created_at ASC, id ASC
            LIMIT $2
            "#,
            user_id,
            LIST_LIMIT,
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_err)?;

        tx.commit().await.map_err(storage_err)?;
        rows.into_iter().map(decode_row).collect()
    }

    async fn get_by_id(
        &self,
        user_id: &str,
        id: Uuid,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let row = sqlx::query_as!(
            RawRow,
            r#"
            SELECT
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            FROM user_provider_instances
            WHERE id = $1 AND user_id = $2
            "#,
            id,
            user_id,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(decode_row).transpose()
    }

    async fn get_by_slug(
        &self,
        user_id: &str,
        slug: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let row = sqlx::query_as!(
            RawRow,
            r#"
            SELECT
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            FROM user_provider_instances
            WHERE user_id = $1 AND slug = $2
            "#,
            user_id,
            slug,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(decode_row).transpose()
    }

    async fn get_default_for_workspace_ai(
        &self,
        user_id: &str,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let row = sqlx::query_as!(
            RawRow,
            r#"
            SELECT
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            FROM user_provider_instances
            WHERE user_id = $1 AND is_default_for_workspace_ai = TRUE AND enabled = TRUE
            LIMIT 1
            "#,
            user_id,
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(storage_err)?;

        row.map(decode_row).transpose()
    }

    async fn count_by_user(&self, user_id: &str) -> Result<usize, ProviderConfigError> {
        let mut tx = self.pool.begin().await.map_err(storage_err)?;
        sqlx::query!("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;

        let count = sqlx::query_scalar!(
            r#"
            SELECT COUNT(*) AS "count!"
            FROM user_provider_instances
            WHERE user_id = $1
            "#,
            user_id,
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(storage_err)?;

        tx.commit().await.map_err(storage_err)?;
        Ok(usize::try_from(count).unwrap_or(usize::MAX))
    }

    async fn insert(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<StoredProviderInstance, ProviderConfigError> {
        let harness_json = serde_json::to_value(&record.view.harness).map_err(storage_err)?;
        let env_vars_json = serde_json::to_value(&record.view.env_vars).map_err(storage_err)?;
        let custom_models_json =
            serde_json::to_value(&record.view.custom_models).map_err(storage_err)?;

        let (ciphertext, encryption_version, kms_key_id) = match &record.encrypted_secrets {
            Some(enc) => (
                Some(enc.ciphertext.as_slice()),
                Some(enc.encryption_version),
                Some(enc.kms_key_id.as_str()),
            ),
            None => (None, None, None),
        };

        let mut tx = self.pool.begin().await.map_err(storage_err)?;
        sqlx::query!("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;

        if record.view.is_default_for_workspace_ai {
            sqlx::query!(
                r#"
                UPDATE user_provider_instances
                SET is_default_for_workspace_ai = FALSE, updated_at = NOW()
                WHERE user_id = $1 AND is_default_for_workspace_ai = TRUE
                "#,
                &record.user_id,
            )
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;
        }

        let row = sqlx::query_as!(
            RawRow,
            r#"
            INSERT INTO user_provider_instances (
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai
            )
            VALUES (
                $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11,
                $12, $13, $14, $15, $16, $17, $18, $19, $20, $21
            )
            RETURNING
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            "#,
            record.view.id,
            &record.user_id,
            &record.view.slug,
            &record.view.display_name,
            record.view.provider_kind.as_ref(),
            harness_json,
            record.view.api_protocol.as_ref(),
            record.view.base_url.as_deref(),
            ciphertext,
            encryption_version,
            kms_key_id,
            record.view.api_key_hint.as_deref(),
            env_vars_json,
            &record.view.secret_env_keys,
            record.view.acp_registry_id.as_deref(),
            record.view.custom_command.as_deref(),
            &record.view.custom_args,
            record.view.default_model_id.as_deref(),
            custom_models_json,
            record.view.enabled,
            record.view.is_default_for_workspace_ai,
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(|err| map_write_error(err, &record.view.slug))?;

        tx.commit().await.map_err(storage_err)?;
        decode_row(row)
    }

    async fn update(
        &self,
        record: &StoredProviderInstance,
    ) -> Result<Option<StoredProviderInstance>, ProviderConfigError> {
        let harness_json = serde_json::to_value(&record.view.harness).map_err(storage_err)?;
        let env_vars_json = serde_json::to_value(&record.view.env_vars).map_err(storage_err)?;
        let custom_models_json =
            serde_json::to_value(&record.view.custom_models).map_err(storage_err)?;

        let (ciphertext, encryption_version, kms_key_id) = match &record.encrypted_secrets {
            Some(enc) => (
                Some(enc.ciphertext.as_slice()),
                Some(enc.encryption_version),
                Some(enc.kms_key_id.as_str()),
            ),
            None => (None, None, None),
        };

        let mut tx = self.pool.begin().await.map_err(storage_err)?;
        sqlx::query!("SET LOCAL statement_timeout = '5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;

        if record.view.is_default_for_workspace_ai {
            sqlx::query!(
                r#"
                UPDATE user_provider_instances
                SET is_default_for_workspace_ai = FALSE, updated_at = NOW()
                WHERE user_id = $1 AND is_default_for_workspace_ai = TRUE AND id <> $2
                "#,
                &record.user_id,
                record.view.id,
            )
            .execute(&mut *tx)
            .await
            .map_err(storage_err)?;
        }

        let row = sqlx::query_as!(
            RawRow,
            r#"
            UPDATE user_provider_instances
            SET
                slug = $3,
                display_name = $4,
                provider_kind = $5,
                harness = $6,
                api_protocol = $7,
                base_url = $8,
                secrets_ciphertext = $9,
                encryption_version = $10,
                kms_key_id = $11,
                api_key_hint = $12,
                env_vars = $13,
                secret_env_keys = $14,
                acp_registry_id = $15,
                custom_command = $16,
                custom_args = $17,
                default_model_id = $18,
                custom_models = $19,
                enabled = $20,
                is_default_for_workspace_ai = $21,
                updated_at = NOW()
            WHERE id = $1 AND user_id = $2
            RETURNING
                id,
                user_id,
                slug,
                display_name,
                provider_kind,
                harness,
                api_protocol,
                base_url,
                secrets_ciphertext,
                encryption_version,
                kms_key_id,
                api_key_hint,
                env_vars,
                secret_env_keys,
                acp_registry_id,
                custom_command,
                custom_args,
                default_model_id,
                custom_models,
                enabled,
                is_default_for_workspace_ai,
                created_at,
                updated_at
            "#,
            record.view.id,
            &record.user_id,
            &record.view.slug,
            &record.view.display_name,
            record.view.provider_kind.as_ref(),
            harness_json,
            record.view.api_protocol.as_ref(),
            record.view.base_url.as_deref(),
            ciphertext,
            encryption_version,
            kms_key_id,
            record.view.api_key_hint.as_deref(),
            env_vars_json,
            &record.view.secret_env_keys,
            record.view.acp_registry_id.as_deref(),
            record.view.custom_command.as_deref(),
            &record.view.custom_args,
            record.view.default_model_id.as_deref(),
            custom_models_json,
            record.view.enabled,
            record.view.is_default_for_workspace_ai,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|err| map_write_error(err, &record.view.slug))?;

        let Some(row) = row else {
            // Roll back any preceding default-clearing UPDATE when the target
            // row does not exist or belongs to a different user.
            return Ok(None);
        };

        tx.commit().await.map_err(storage_err)?;
        decode_row(row).map(Some)
    }

    async fn delete(&self, user_id: &str, id: Uuid) -> Result<bool, ProviderConfigError> {
        let result = sqlx::query!(
            r#"
            DELETE FROM user_provider_instances
            WHERE id = $1 AND user_id = $2
            "#,
            id,
            user_id,
        )
        .execute(&self.pool)
        .await
        .map_err(storage_err)?;

        Ok(result.rows_affected() > 0)
    }
}
