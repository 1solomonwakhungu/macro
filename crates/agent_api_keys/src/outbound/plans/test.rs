use macro_user_id::user_id::MacroUserIdStr;
use macro_uuid::Uuid;

use super::*;

#[tokio::test]
async fn every_owner_can_use_agent_keys() {
    let plans = AllowAllKeyPlans;
    let person =
        AgentOwner::User(MacroUserIdStr::try_from("macro|owner@example.com".to_owned()).unwrap());
    let team = AgentOwner::Team(Uuid::nil());

    for owner in [&person, &team] {
        assert!(plans.allows_keys(owner).await.expect("plan read"));
    }
}
