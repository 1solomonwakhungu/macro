#[cfg(test)]
mod test;

use crate::domain::{AgentOwner, KeyPlans, Result};

/// Every user and team may register and use agents' own API keys without any
/// paid-plan gate.
#[derive(Debug, Clone, Copy, Default)]
pub struct AllowAllKeyPlans;

#[async_trait::async_trait]
impl KeyPlans for AllowAllKeyPlans {
    async fn allows_keys(&self, _owner: &AgentOwner) -> Result<bool> {
        Ok(true)
    }
}
