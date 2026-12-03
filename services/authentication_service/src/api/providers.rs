//! Per-user AI provider and harness configuration HTTP endpoints.
//!
//! Mounted under `/providers` (and `/auth/providers` via the gateway prefix).
//! Every operation is strictly scoped to the authenticated `MacroUserId` via
//! `MacroAuthorizationExtractor<AuthorizationService, UserOnly>`. Responses
//! never expose plaintext API keys or secret environment variable values.

pub mod dto;
#[cfg(test)]
mod test;

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post},
};
use macro_authorization::{MacroAuthorizationExtractor, MacroAuthorizationState, UserOnly};
use provider_configs::domain::{ProviderConfigError, ProviderConfigService};
use uuid::Uuid;

use self::dto::{
    AcpRegistryCatalogResponse, CreateProviderInstance, DiscoverModelsInput,
    DiscoveredModelsResponse, ListProvidersResponse, ProviderInstanceView, UpdateProviderInstance,
};
use crate::api::context::{ApiContext, AuthorizationService};

type Caller = MacroAuthorizationExtractor<AuthorizationService, UserOnly>;

/// Routes for user AI provider configurations, mounted under `/providers`.
pub fn router() -> Router<ApiContext> {
    routes::<ApiContext>()
}

fn routes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<dyn ProviderConfigService>: FromRef<S>,
    MacroAuthorizationState<AuthorizationService>: FromRef<S>,
{
    Router::new()
        .route("/", get(list_providers).post(create_provider))
        .route("/discover-models", post(discover_models_unsaved))
        .route("/acp-registry", get(list_acp_registry))
        .route("/{id}", patch(update_provider).delete(delete_provider))
        .route("/{id}/discover-models", post(discover_models_for_instance))
}

/// HTTP error wrapper around [`ProviderConfigError`] that never leaks secrets.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ProviderApiError(#[from] ProviderConfigError);

impl IntoResponse for ProviderApiError {
    fn into_response(self) -> Response {
        let (status, message) = match &self.0 {
            ProviderConfigError::InvalidSlug(_)
            | ProviderConfigError::InvalidDisplayName
            | ProviderConfigError::InvalidBaseUrl(_)
            | ProviderConfigError::InvalidHarness(_)
            | ProviderConfigError::InvalidEnvVarKey(_)
            | ProviderConfigError::InvalidModelId
            | ProviderConfigError::MissingBaseUrl
            | ProviderConfigError::DiscoveryBlocked(_)
            | ProviderConfigError::TooManyInstances { .. } => {
                (StatusCode::BAD_REQUEST, self.0.to_string())
            }
            ProviderConfigError::NotFound => (StatusCode::NOT_FOUND, self.0.to_string()),
            ProviderConfigError::DuplicateSlug(_) => (StatusCode::CONFLICT, self.0.to_string()),
            ProviderConfigError::DiscoveryRejected { .. }
            | ProviderConfigError::DiscoveryFailed(_) => {
                (StatusCode::BAD_GATEWAY, self.0.to_string())
            }
            ProviderConfigError::Cipher
            | ProviderConfigError::Storage(_)
            | ProviderConfigError::Internal(_) => {
                tracing::error!(error = ?self.0, "provider configuration operation failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal provider configuration error".to_owned(),
                )
            }
        };

        (
            status,
            Json(model::response::ErrorResponse {
                message: message.into(),
            }),
        )
            .into_response()
    }
}

/// List built-in CLI harnesses and the authenticated user's configured provider
/// instances (with secrets redacted).
#[utoipa::path(
    get,
    path = "/providers",
    operation_id = "list_providers",
    responses(
        (status = 200, body = ListProvidersResponse),
        (status = 401, body = String),
        (status = 500, body = model::response::ErrorResponse),
    )
)]
#[tracing::instrument(skip_all, err)]
pub async fn list_providers(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    caller: Caller,
) -> Result<Json<ListProvidersResponse>, ProviderApiError> {
    let response = providers
        .list_for_user(&caller.authorization.macro_user_id)
        .await?;
    Ok(Json(response.into()))
}

/// Create a new AI provider instance owned by the authenticated user.
///
/// Defaults `harness` to `claude-code` when omitted (including for
/// `custom-provider` instances). Enforces per-user slug uniqueness (`409`).
#[utoipa::path(
    post,
    path = "/providers",
    operation_id = "create_provider",
    request_body = CreateProviderInstance,
    responses(
        (status = 201, body = ProviderInstanceView),
        (status = 400, body = model::response::ErrorResponse),
        (status = 401, body = String),
        (status = 409, body = model::response::ErrorResponse),
        (status = 500, body = model::response::ErrorResponse),
    )
)]
// Request body is skipped: it may contain API keys and secret env vars.
#[tracing::instrument(skip_all, err)]
pub async fn create_provider(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    caller: Caller,
    Json(input): Json<CreateProviderInstance>,
) -> Result<(StatusCode, Json<ProviderInstanceView>), ProviderApiError> {
    let created = providers
        .create(&caller.authorization.macro_user_id, input.into())
        .await?;
    Ok((StatusCode::CREATED, Json(created.into())))
}

/// Update an existing AI provider instance owned by the authenticated user.
///
/// Supports freely switching `harness`, changing `baseUrl` / `apiProtocol`,
/// updating or clearing `apiKey` / `secretEnvVars`, updating models, toggling
/// `enabled`, and changing `isDefaultForWorkspaceAi`.
#[utoipa::path(
    patch,
    path = "/providers/{id}",
    operation_id = "update_provider",
    params(("id" = Uuid, Path, description = "Provider instance UUID")),
    request_body = UpdateProviderInstance,
    responses(
        (status = 200, body = ProviderInstanceView),
        (status = 400, body = model::response::ErrorResponse),
        (status = 401, body = String),
        (status = 404, body = model::response::ErrorResponse),
        (status = 409, body = model::response::ErrorResponse),
        (status = 500, body = model::response::ErrorResponse),
    )
)]
// Request body is skipped: it may contain API keys and secret env vars.
#[tracing::instrument(skip_all, err, fields(provider_id = %id))]
pub async fn update_provider(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateProviderInstance>,
) -> Result<Json<ProviderInstanceView>, ProviderApiError> {
    let updated = providers
        .update(&caller.authorization.macro_user_id, id, input.into())
        .await?;
    Ok(Json(updated.into()))
}

/// Delete an owned AI provider instance.
#[utoipa::path(
    delete,
    path = "/providers/{id}",
    operation_id = "delete_provider",
    params(("id" = Uuid, Path, description = "Provider instance UUID")),
    responses(
        (status = 204, description = "Provider instance deleted"),
        (status = 401, body = String),
        (status = 404, body = model::response::ErrorResponse),
        (status = 500, body = model::response::ErrorResponse),
    )
)]
#[tracing::instrument(skip_all, err, fields(provider_id = %id))]
pub async fn delete_provider(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ProviderApiError> {
    providers
        .delete(&caller.authorization.macro_user_id, id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Discover models advertised by a saved provider instance using its stored
/// base URL, wire protocol, and decrypted API key.
#[utoipa::path(
    post,
    path = "/providers/{id}/discover-models",
    operation_id = "discover_provider_models",
    params(("id" = Uuid, Path, description = "Provider instance UUID")),
    responses(
        (status = 200, body = DiscoveredModelsResponse),
        (status = 400, body = model::response::ErrorResponse),
        (status = 401, body = String),
        (status = 404, body = model::response::ErrorResponse),
        (status = 502, body = model::response::ErrorResponse),
    )
)]
#[tracing::instrument(skip_all, err, fields(provider_id = %id))]
pub async fn discover_models_for_instance(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<DiscoveredModelsResponse>, ProviderApiError> {
    let discovered = providers
        .discover_models_for_instance(&caller.authorization.macro_user_id, id)
        .await?;
    Ok(Json(discovered.into()))
}

/// Discover models from an unsaved custom URL, protocol, and optional API key
/// before creating a provider instance.
#[utoipa::path(
    post,
    path = "/providers/discover-models",
    operation_id = "discover_unsaved_provider_models",
    request_body = DiscoverModelsInput,
    responses(
        (status = 200, body = DiscoveredModelsResponse),
        (status = 400, body = model::response::ErrorResponse),
        (status = 401, body = String),
        (status = 502, body = model::response::ErrorResponse),
    )
)]
// Request body is skipped: it may contain an API key.
#[tracing::instrument(skip_all, err)]
pub async fn discover_models_unsaved(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    _caller: Caller,
    Json(input): Json<DiscoverModelsInput>,
) -> Result<Json<DiscoveredModelsResponse>, ProviderApiError> {
    let discovered = providers.discover_models_unsaved(input.into()).await?;
    Ok(Json(discovered.into()))
}

/// Return the cached ACP Registry agent catalog (with built-in snapshot
/// fallback when offline).
#[utoipa::path(
    get,
    path = "/providers/acp-registry",
    operation_id = "list_acp_registry_agents",
    responses(
        (status = 200, body = AcpRegistryCatalogResponse),
        (status = 401, body = String),
    )
)]
#[tracing::instrument(skip_all)]
pub async fn list_acp_registry(
    State(providers): State<Arc<dyn ProviderConfigService>>,
    _caller: Caller,
) -> Json<AcpRegistryCatalogResponse> {
    Json(providers.acp_registry_catalog().await.into())
}
