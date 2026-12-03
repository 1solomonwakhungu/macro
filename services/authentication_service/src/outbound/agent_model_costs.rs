//! Agent teammates' model cost per day, read directly from `ai_usage`.

use chrono::{DateTime, Utc};
use macro_user_id::user_id::MacroUserIdStr;
use sqlx::PgPool;
use team_agents::domain::{
    models::TeamAgentError,
    oversight::{AgentModelCosts, DailyModelCost},
};

/// Fallback token rates (USD per million tokens) for `ai_usage` rows whose
/// `total` column is `NULL`.
const FALLBACK_PRICE_PER_MILLION_IN: f64 = 5.0;
const FALLBACK_PRICE_PER_MILLION_OUT: f64 = 25.0;
const FALLBACK_PRICE_PER_MILLION_CACHE_READ: f64 = 0.5;
const FALLBACK_PRICE_PER_MILLION_CACHE_WRITE: f64 = 6.25;

/// Postgres-backed [`AgentModelCosts`] over the `ai_usage` table.
#[derive(Clone)]
pub struct PgAgentModelCosts(pub PgPool);

impl AgentModelCosts for PgAgentModelCosts {
    async fn daily_model_cost(
        &self,
        agent: &MacroUserIdStr<'_>,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Result<Vec<DailyModelCost>, TeamAgentError> {
        let rows = sqlx::query_file!(
            "src/outbound/agent_model_costs/daily_cost.sql",
            agent.as_ref(),
            start,
            end,
            FALLBACK_PRICE_PER_MILLION_IN,
            FALLBACK_PRICE_PER_MILLION_OUT,
            FALLBACK_PRICE_PER_MILLION_CACHE_READ,
            FALLBACK_PRICE_PER_MILLION_CACHE_WRITE,
        )
        .fetch_all(&self.0)
        .await
        .map_err(TeamAgentError::internal)?;

        Ok(rows
            .into_iter()
            .map(|row| DailyModelCost {
                day: row.day,
                cost_cents: cost_cents(row.usd),
                counted_cost_cents: cost_cents(row.counted_usd),
            })
            .collect())
    }
}

fn cost_cents(provider_cost_usd: f64) -> i64 {
    if !provider_cost_usd.is_finite() || provider_cost_usd <= 0.0 {
        return 0;
    }
    let micro_cents = (provider_cost_usd * 100.0 * 1_000_000.0).round();
    (micro_cents / 1_000_000.0).ceil() as i64
}
