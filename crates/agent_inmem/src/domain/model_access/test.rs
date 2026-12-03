use super::*;
use chat::domain::models::FREE_MODEL;
use macro_user_id::user_id::MacroUserIdStr;
use roles_and_permissions::domain::model::{
    PermissionId, ProductTier, RoleId, SubscriptionStatus, UserRolesAndPermissionsError,
};
use std::collections::HashSet;

#[test]
fn all_models_are_allowed_without_plan_gating() {
    let models = [
        FREE_MODEL,
        "anthropic/claude-haiku-5-5",
        "anthropic/claude-sonnet-5-5",
        "fireworks/kimi-k3",
    ];
    for access in [ModelAccess::Free, ModelAccess::Paid] {
        assert_eq!(access.models(&models), models);
        assert_eq!(access.default_model(models[1]), models[1]);
        assert!(access.allows("anthropic/claude-opus-5-5"));
        assert!(access.allows(FREE_MODEL));
    }
}

#[test]
fn a_retired_default_model_opens_on_its_replacement() {
    for access in [ModelAccess::Free, ModelAccess::Paid] {
        assert_eq!(
            access.default_model("anthropic/claude-haiku-4-5"),
            "anthropic/claude-haiku-5-5"
        );
        assert_eq!(
            access.default_model("openai/gpt-5.6-mini"),
            "openai/gpt-6-luna"
        );
        assert_eq!(
            access.default_model("google/gemini-3.8-flash"),
            "google/gemini-4-hydrogen"
        );
    }
}

#[derive(Clone)]
struct Permissions;

impl UserRolesAndPermissionsService for Permissions {
    async fn get_user_permissions(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> Result<HashSet<PermissionId>, UserRolesAndPermissionsError> {
        Ok(HashSet::new())
    }
    async fn get_user_roles(
        &self,
        _: &MacroUserIdStr<'_>,
    ) -> Result<HashSet<RoleId>, UserRolesAndPermissionsError> {
        unreachable!()
    }
    async fn update_user_roles_and_permissions_for_subscription(
        &self,
        _: &MacroUserIdStr<'_>,
        _: SubscriptionStatus,
        _: ProductTier,
    ) -> Result<(), UserRolesAndPermissionsError> {
        unreachable!()
    }
    async fn dangerous_upsert_roles_for_user(
        &self,
        _: &MacroUserIdStr<'_>,
        _: non_empty::NonEmpty<&[RoleId]>,
    ) -> Result<(), UserRolesAndPermissionsError> {
        unreachable!()
    }
    async fn dangerous_remove_roles_from_user(
        &self,
        _: &MacroUserIdStr<'_>,
        _: &non_empty::NonEmpty<&[RoleId]>,
    ) -> Result<(), UserRolesAndPermissionsError> {
        unreachable!()
    }
}

#[tokio::test]
async fn every_owner_gets_full_model_access() {
    let policy = PermissionModelAccess::new(Permissions);
    let user = Owner::User(MacroUserIdStr::try_from_email("owner@macro.com").unwrap());
    let bot = Owner::Bot(bot_id::MACRO_NEW_BOT_ID);
    assert_eq!(policy.access(&user).await.unwrap(), ModelAccess::Paid);
    assert_eq!(policy.access(&bot).await.unwrap(), ModelAccess::Paid);
}

#[test]
fn an_agents_key_scopes_models_to_its_provider() {
    let supported = [
        "anthropic/claude-sonnet-5-5",
        "openai/gpt-6-astra",
        FREE_MODEL,
    ];
    let keyed = SessionModels::new(
        ModelAccess::Paid,
        Some(agent_api_keys::domain::ModelProvider::Anthropic),
    );
    assert_eq!(keyed.models(&supported), ["anthropic/claude-sonnet-5-5"]);
    assert!(!keyed.allows(FREE_MODEL));
    assert_eq!(
        keyed.default_model("anthropic/claude-sonnet-5-5", &supported),
        "anthropic/claude-sonnet-5-5",
    );
    assert_eq!(
        keyed.default_model("openai/gpt-6-astra", &supported),
        "anthropic/claude-sonnet-5-5",
        "a model saved before the key moves to one the key can run"
    );

    let unkeyed = SessionModels::new(ModelAccess::Free, None);
    assert_eq!(unkeyed.models(&supported), supported);
    assert_eq!(
        unkeyed.default_model("anthropic/claude-sonnet-5-5", &supported),
        "anthropic/claude-sonnet-5-5"
    );
}
