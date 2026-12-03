//! Paired runtime provider sync endpoint (`GET /runtime/providers`).
//!
//! Authenticated with the same paired harness token header
//! (`x-macro-harness-token`, [`HarnessOnly`]) as `GET /runtime/ws`. Strictly
//! scopes the returned enabled provider configurations (including decrypted
//! API keys and resolved harness environment variables over TLS) to the
//! harness's registered `owner_user_id`.

#[cfg(test)]
mod test;

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{FromRef, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use macro_authorization::{
    HarnessAuthorizationOwner, HarnessOnly, MacroAuthorizationExtractor, MacroAuthorizationService,
    MacroAuthorizationState,
};
use macro_user_id::user_id::MacroUserIdStr;
use provider_configs::domain::{
    ProviderConfigService, RuntimeProviderConfig, RuntimeProvidersResponse,
};

/// State for the `GET /runtime/providers` route.
pub struct RuntimeProvidersState<Auth> {
    providers: Arc<dyn ProviderConfigService>,
    authorization_state: MacroAuthorizationState<Auth>,
}

impl<Auth> RuntimeProvidersState<Auth> {
    /// Construct router state over the provider configuration service and
    /// harness authorizer.
    pub fn new(
        providers: Arc<dyn ProviderConfigService>,
        authorization_state: MacroAuthorizationState<Auth>,
    ) -> Self {
        Self {
            providers,
            authorization_state,
        }
    }
}

impl<Auth> Clone for RuntimeProvidersState<Auth> {
    fn clone(&self) -> Self {
        Self {
            providers: Arc::clone(&self.providers),
            authorization_state: self.authorization_state.clone(),
        }
    }
}

impl<Auth> FromRef<RuntimeProvidersState<Auth>> for MacroAuthorizationState<Auth> {
    fn from_ref(state: &RuntimeProvidersState<Auth>) -> Self {
        state.authorization_state.clone()
    }
}

/// Build the router serving `GET /providers` (mount it under `/runtime`).
pub fn runtime_providers_router<Auth, S>(state: RuntimeProvidersState<Auth>) -> Router<S>
where
    Auth: MacroAuthorizationService,
    S: Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/providers", get(get_runtime_providers::<Auth>))
        .with_state(state)
}

#[tracing::instrument(
    name = "agent.runtime.providers",
    skip_all,
    fields(harness = %caller.authorization.harness_id)
)]
async fn get_runtime_providers<Auth>(
    State(state): State<RuntimeProvidersState<Auth>>,
    caller: MacroAuthorizationExtractor<Auth, HarnessOnly>,
) -> Response
where
    Auth: MacroAuthorizationService,
{
    let HarnessAuthorizationOwner::User { user_id } = &caller.authorization.owner;
    let Ok(owner) = MacroUserIdStr::parse_from_str(user_id) else {
        tracing::error!("harness owner user_id is malformed");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let decrypted = match state
        .providers
        .list_decrypted_enabled_for_user(&owner)
        .await
    {
        Ok(instances) => instances,
        Err(error) => {
            tracing::error!(error = ?error, "failed to load runtime provider configs");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    let active_provider = decrypted
        .iter()
        .find(|item| item.instance.is_default_for_workspace_ai)
        .map(|item| item.instance.slug.clone());
    let providers: Vec<RuntimeProviderConfig> =
        decrypted.iter().map(RuntimeProviderConfig::from).collect();

    let mut response = (
        StatusCode::OK,
        Json(RuntimeProvidersResponse {
            active_provider,
            providers,
        }),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
