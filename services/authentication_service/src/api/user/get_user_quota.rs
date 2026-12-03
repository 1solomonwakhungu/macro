use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use user_quota::UserQuota;

use crate::api::{context::ApiContext, permissions_extractor::DbPermissionsExtractor};

use model::response::ErrorResponse;

/// Retrieves the user's quota.
/// Always returns `NO_CONTENT` because quotas are disabled for all users.
#[utoipa::path(
        get,
        path = "/user/quota",
        operation_id = "get_user_quota",
        responses(
            (status = 200, body=UserQuota),
            (status = 204),
            (status = 401, body=String),
            (status = 500, body=ErrorResponse),
        ),
    )]
#[tracing::instrument(skip(_ctx, db_permissions), fields(user_id=?db_permissions.authorization.authorization.user.user_context.user_id))]
pub async fn handler(
    State(_ctx): State<ApiContext>,
    db_permissions: DbPermissionsExtractor,
) -> Result<Response, Response> {
    let _ = &db_permissions;
    Ok(StatusCode::NO_CONTENT.into_response())
}
