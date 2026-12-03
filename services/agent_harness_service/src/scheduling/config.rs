//! Configuration for the agent schedule service, loaded via the standard
//! `macro_config` pattern so it gets a `doppler_config` validation binary.
//!
//! All required env vars are declared here as typed fields. The
//! `doppler_config` binary loads this `Config` from Doppler for both the dev
//! and prod environments, surfacing any missing or mistyped values at CI time.

use anyhow::Context;
use macro_auth::InternalApiKey;
pub use macro_env::Environment;
use macro_env_var::env_vars;
use secretsmanager_client::LocalOrRemoteSecret;

#[cfg(test)]
#[path = "config/test.rs"]
mod test;

env_vars! {
    /// Comma-separated Kafka bootstrap servers for the macro event broker.
    pub struct KafkaBrokers;
    /// Required authentication service key.
    pub struct AuthenticationServiceSecretKey;
}

/// The configuration parameters for the agent schedule service.
#[derive(macro_config::MacroConfig)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub struct Config {
    /// Required authentication service key or deployed Secrets Manager name.
    pub authentication_service_secret_key: LocalOrRemoteSecret<AuthenticationServiceSecretKey>,
    /// The environment we are in.
    #[macro_config_default(Environment::new_or_prod())]
    pub environment: Environment,
    pub kafka_brokers: KafkaBrokers,
    /// The internal api key
    pub internal_api_key: InternalApiKey,
    /// TypeSafe credential for the Jev classifier behind trigger conditions.
    /// Optional: routines cannot save conditions while it is unset.
    pub typesafe_api_key: jev::outbound::TypesafeApiKey,
    /// PostHog project token for routine run analytics. When unset, runs are
    /// not recorded.
    pub posthog_api_key: agent_harness_service::cognition::config::PosthogApiKey,
    /// PostHog ingestion origin. Falls back to the US origin when unset.
    pub posthog_host: agent_harness_service::cognition::config::PosthogHost,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        macro_config::ConfigLoader::load::<Config>()
            .context("failed to load agent schedule service config")
    }
}
