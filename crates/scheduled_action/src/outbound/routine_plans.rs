//! Unrestricted routine plans: every owner gets the full active-routine limit.

use ai_billing::PlanTier;
use anyhow::Result;
use macro_user_id::user_id::MacroUserIdStr;

use crate::domain::ports::RoutinePlans;

#[cfg(test)]
mod test;

/// Always returns [`PlanTier::Max`] so no user is capped by subscription tier.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnrestrictedRoutinePlans;

impl RoutinePlans for UnrestrictedRoutinePlans {
    async fn plan(&self, _owner: &MacroUserIdStr<'static>) -> Result<PlanTier> {
        Ok(PlanTier::Max)
    }
}
