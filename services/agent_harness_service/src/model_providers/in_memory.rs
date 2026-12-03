//! In-memory model discovery adapter.

use agent_harness::domain::capability_discovery::{CapabilityProbeError, RawCapabilityProbe};
use agent_inmem::domain::model_access::InMemModelAccess;
use agent_inmem::domain::user_providers::{NoUserProviders, UserProviderResolver};
use macro_user_id::user_id::MacroUserIdStr;
use model_owner::Owner;
use std::sync::Arc;

use agent_harness::domain::model_load::{InMemoryModelProbe, ModelProbeError, RawModelProbe};
use agent_inmem::domain::engine::TurnEngine;

/// In-memory catalog adapter over the same engine used for turns.
pub struct InMemoryModels {
    engine: Option<Arc<dyn TurnEngine>>,
    current: String,
    access: Arc<dyn InMemModelAccess>,
    user_providers: Arc<dyn UserProviderResolver>,
}

impl InMemoryModels {
    /// Build an adapter over the optional in-memory engine.
    pub fn new(
        engine: Option<Arc<dyn TurnEngine>>,
        current: String,
        access: Arc<dyn InMemModelAccess>,
    ) -> Self {
        Self {
            engine,
            current,
            access,
            user_providers: Arc::new(NoUserProviders),
        }
    }

    /// Append enabled models from the caller's configured custom AI providers,
    /// grouped by provider display name.
    #[must_use]
    pub fn with_user_providers(mut self, resolver: Arc<dyn UserProviderResolver>) -> Self {
        self.user_providers = resolver;
        self
    }
}

impl InMemoryModelProbe for InMemoryModels {
    async fn probe(
        &self,
        caller: &MacroUserIdStr<'static>,
    ) -> Result<RawModelProbe, ModelProbeError> {
        let Some(engine) = &self.engine else {
            return Ok(RawModelProbe::Unsupported);
        };
        let owner = Owner::User(caller.clone());
        let access = self
            .access
            .access(&owner)
            .await
            .map_err(|error| ModelProbeError::Failed(error.to_string()))?;
        let user_models = self.user_providers.list_models(&owner).await;
        let current = if !agent::ModelRouter::has_shared_env_router() {
            user_models
                .iter()
                .find(|model| model.is_default)
                .map(|model| model.id.as_str())
                .unwrap_or_else(|| access.default_model(&self.current))
        } else {
            access.default_model(&self.current)
        };
        Ok(RawModelProbe::Options(
            agent_inmem::domain::model_options::model_config_options_with_user_models(
                current,
                &access.models(engine.supported_models()),
                &user_models,
            ),
        ))
    }
}

impl agent_harness::domain::capability_discovery::CapabilityProbe for InMemoryModels {
    type Target = MacroUserIdStr<'static>;
    async fn probe(
        &self,
        caller: &MacroUserIdStr<'static>,
        model: Option<&str>,
    ) -> Result<RawCapabilityProbe, CapabilityProbeError> {
        let Some(engine) = &self.engine else {
            return Ok(RawCapabilityProbe::Unsupported);
        };
        let owner = Owner::User(caller.clone());
        let access = self
            .access
            .access(&owner)
            .await
            .map_err(|error| CapabilityProbeError::Failed(error.to_string()))?;
        let user_models = self.user_providers.list_models(&owner).await;
        let requested = model.unwrap_or(&self.current);
        let is_user_model = self.user_providers.supports_model(&owner, requested).await;
        let current = if is_user_model {
            requested
        } else {
            let resolved = access.default_model(requested);
            if !engine.supported_models().contains(&resolved) {
                return Err(CapabilityProbeError::Failed("unsupported model".to_owned()));
            }
            resolved
        };
        Ok(RawCapabilityProbe::Options(
            agent_inmem::domain::model_options::model_config_options_with_user_models(
                current,
                &access.models(engine.supported_models()),
                &user_models,
            ),
        ))
    }
}
