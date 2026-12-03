//! Model access for the in-memory runtime.
//!
//! All models supported by the runtime are open to every authenticated owner
//! without plan gating; when an agent runs on its own API key, only models from
//! that key's provider can be routed to it.

use agent_api_keys::domain::ModelProvider;
use async_trait::async_trait;
use chat::domain::models::current_model;
use model_owner::Owner;
use roles_and_permissions::domain::port::UserRolesAndPermissionsService;

/// Model entitlement resolved for a session owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelAccess {
    /// Legacy variant; permits all models.
    Free,
    /// Every model supported by the in-memory engine is available.
    Paid,
}

impl ModelAccess {
    /// Whether the owner may use a model; runtime support is checked separately.
    pub fn allows(self, _model: &str) -> bool {
        true
    }

    /// Upgrade a retired persisted/default model to its current replacement.
    pub fn default_model(self, configured: &str) -> &str {
        current_model(configured)
    }

    /// The supported models this owner may select.
    pub fn models<'a>(self, supported: &[&'a str]) -> Vec<&'a str> {
        supported.to_vec()
    }
}

/// The models a session may run: every supported model on Macro, or the agent
/// key's provider's models when the session's agent runs on its own key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionModels {
    access: ModelAccess,
    agent_key: Option<ModelProvider>,
}

impl SessionModels {
    /// Models from `access`, or from the `agent_key` provider when the
    /// session's agent has a usable key.
    #[must_use]
    pub fn new(access: ModelAccess, agent_key: Option<ModelProvider>) -> Self {
        Self { access, agent_key }
    }

    /// The provider of the agent's key the session's turns run on, if any.
    #[must_use]
    pub fn agent_key(self) -> Option<ModelProvider> {
        self.agent_key
    }

    /// Whether the session may run `model`; runtime support is checked
    /// separately.
    #[must_use]
    pub fn allows(self, model: &str) -> bool {
        match self.agent_key {
            Some(provider) => ModelProvider::of_model(model) == Some(provider),
            None => self.access.allows(model),
        }
    }

    /// Keep a persisted/default model the session may run, upgrading a retired
    /// model to its replacement. With an agent API key, a model from another
    /// provider moves to the first `supported` model the key can run. Keep a
    /// saved Gemini 4 selection until the user can change it explicitly, since
    /// its history is provider-specific.
    #[must_use]
    pub fn default_model<'a>(self, configured: &'a str, supported: &[&'a str]) -> &'a str {
        let configured = current_model(configured);
        if agent::requires_gemini_4_client(configured) {
            return configured;
        }
        match self.agent_key {
            Some(_) if self.allows(configured) => configured,
            Some(_) => supported
                .iter()
                .copied()
                .find(|model| self.allows(model))
                .unwrap_or(configured),
            None => self.access.default_model(configured),
        }
    }

    /// The supported models the session may select.
    #[must_use]
    pub fn models<'a>(self, supported: &[&'a str]) -> Vec<&'a str> {
        supported
            .iter()
            .copied()
            .filter(|model| self.allows(model))
            .collect()
    }
}

/// Failure to resolve or enforce model access.
#[derive(Debug, Clone, Copy, thiserror::Error)]
pub enum ModelAccessError {
    /// Permissions could not be resolved for an owner.
    #[error("unable to load model permissions")]
    Unavailable,
    /// The requested model is forbidden for this session.
    #[error("this model is not available for this session")]
    Forbidden,
}

/// Resolves current access at discovery, handshake, model changes, and execution.
#[async_trait]
pub trait InMemModelAccess: Send + Sync + 'static {
    /// Resolve access for a trusted owner.
    async fn access(&self, owner: &Owner) -> Result<ModelAccess, ModelAccessError>;
}

/// In-memory model policy granting every owner full model access.
pub struct PermissionModelAccess<P> {
    _permissions: P,
}

impl<P> PermissionModelAccess<P> {
    /// Construct the policy.
    pub fn new(permissions: P) -> Self {
        Self {
            _permissions: permissions,
        }
    }
}

#[async_trait]
impl<P: UserRolesAndPermissionsService> InMemModelAccess for PermissionModelAccess<P> {
    async fn access(&self, _owner: &Owner) -> Result<ModelAccess, ModelAccessError> {
        Ok(ModelAccess::Paid)
    }
}

#[cfg(test)]
mod test;
