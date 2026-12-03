//! No-op invite and referral rewarder (billing credits are disabled).

use macro_user_id::user_id::MacroUserIdStr;
use teams::domain::invite_rewards::{InviteRewardEvent, InviteRewardFuture, InviteRewarder};

/// No-op [`InviteRewarder`] and [`referral::domain::ports::ReferralRewarder`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct NoOpInviteRewards;

impl InviteRewarder for NoOpInviteRewards {
    fn reward_inviter(&self, _event: InviteRewardEvent) -> InviteRewardFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}

impl referral::domain::ports::ReferralRewarder for NoOpInviteRewards {
    async fn reward_referrer(
        &self,
        _referrer: MacroUserIdStr<'static>,
        _referred: MacroUserIdStr<'static>,
        _event_key: String,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}
