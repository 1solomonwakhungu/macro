//! Axum extractors for chat inbound handlers.

use std::marker::PhantomData;
use std::sync::Arc;

use crate::domain::ports::ModelAccessService;
use crate::domain::service::ModelAccessServiceImpl;
use axum::extract::{FromRef, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::IntoResponse;
use macro_authorization::{
    ActingUser, MacroAuthorizationExtractor, MacroAuthorizationRejection,
    MacroAuthorizationService, MacroAuthorizationState,
};
use roles_and_permissions::domain::port::UserRolesAndPermissionsService;

/// Axum sub-state carrying the roles-and-permissions service retained for
/// router state compatibility.
pub struct UserPermissionsState<P>(pub Arc<P>);

impl<P> Clone for UserPermissionsState<P> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

/// Axum extractor granting every authenticated user access to every chat model.
#[derive(Debug, Clone, Copy)]
pub struct ChatModelAccess<Auth, P> {
    professional: bool,
    _marker: PhantomData<fn() -> (Auth, P)>,
}

impl<Auth, P> ChatModelAccess<Auth, P> {
    /// Whether the user holds full model access (always `true`).
    pub fn professional(&self) -> bool {
        self.professional
    }

    /// Whether the user may use the provider-qualified model identified by
    /// `model_id` (always `true`).
    pub fn has_access(&self, model_id: &str) -> bool {
        ModelAccessServiceImpl.has_access(self.professional, model_id)
    }

    /// The default model for this user.
    pub fn best_model(&self) -> &'static str {
        ModelAccessServiceImpl.best_model(self.professional)
    }
}

/// Error returned when [`ChatModelAccess`] cannot be extracted.
pub enum ChatModelAccessRejection {
    /// The caller's credentials were rejected by the authorization service.
    Unauthorized(MacroAuthorizationRejection),
    /// The caller's permissions could not be loaded.
    PermissionsLookup,
}

impl IntoResponse for ChatModelAccessRejection {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Unauthorized(rejection) => rejection.into_response(),
            Self::PermissionsLookup => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "unable to load user permissions",
            )
                .into_response(),
        }
    }
}

impl<S, Auth, P> FromRequestParts<S> for ChatModelAccess<Auth, P>
where
    MacroAuthorizationState<Auth>: FromRef<S>,
    Auth: MacroAuthorizationService,
    UserPermissionsState<P>: FromRef<S>,
    P: UserRolesAndPermissionsService,
    S: Send + Sync + 'static,
{
    type Rejection = ChatModelAccessRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let _user =
            MacroAuthorizationExtractor::<Auth, ActingUser>::from_request_parts(parts, state)
                .await
                .map_err(ChatModelAccessRejection::Unauthorized)?;

        Ok(ChatModelAccess {
            professional: true,
            _marker: PhantomData,
        })
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::domain::models::{FREE_MODEL, PAID_DEFAULT_MODEL};

    fn access() -> ChatModelAccess<(), ()> {
        ChatModelAccess {
            professional: true,
            _marker: PhantomData,
        }
    }

    #[test]
    fn every_authenticated_user_has_full_model_access() {
        let acc = access();
        assert!(acc.professional());
        assert_eq!(acc.best_model(), PAID_DEFAULT_MODEL);
        assert!(acc.has_access(FREE_MODEL));
        assert!(acc.has_access("anthropic/claude-haiku-5-5"));
        assert!(acc.has_access("anthropic/claude-opus-5-5"));
        assert!(acc.has_access("anthropic/claude-sonnet-5-5"));
        assert!(acc.has_access("openai/gpt-6.2-sol"));
    }
}
