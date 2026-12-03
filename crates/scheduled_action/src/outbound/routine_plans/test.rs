use ai_billing::PlanTier;
use macro_user_id::user_id::MacroUserIdStr;

use super::UnrestrictedRoutinePlans;
use crate::domain::ports::RoutinePlans;

#[tokio::test]
async fn every_owner_gets_max_routine_plan() {
    let owner = MacroUserIdStr::parse_from_str("macro|owner@example.com").unwrap();
    assert_eq!(
        UnrestrictedRoutinePlans.plan(&owner).await.unwrap(),
        PlanTier::Max
    );
}
