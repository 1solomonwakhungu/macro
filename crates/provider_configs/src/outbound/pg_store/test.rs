use std::collections::BTreeMap;

use chrono::Utc;
use macro_db_migrator::MACRO_DB_MIGRATIONS;
use sqlx::PgPool;
use uuid::Uuid;

use super::*;
use crate::domain::models::{
    ApiProtocol, EncryptedProviderSecrets, HarnessKind, ProviderInstanceView, ProviderKind,
    ProviderModelOption, StoredProviderInstance,
};

async fn insert_user(pool: &PgPool, user_id: &str, email: &str) -> Result<(), sqlx::Error> {
    let macro_user_id = Uuid::now_v7();
    let stripe_id = format!("stripe_{macro_user_id}");
    sqlx::query!(
        r#"
        WITH new_macro_user AS (
            INSERT INTO macro_user (id, username, email, stripe_customer_id)
            VALUES ($1, $2, $2, $3)
            RETURNING id
        )
        INSERT INTO "User" ("id", "email", "macro_user_id")
        SELECT $4, $2, new_macro_user.id FROM new_macro_user
        "#,
        macro_user_id,
        email,
        stripe_id,
        user_id,
    )
    .execute(pool)
    .await?;
    Ok(())
}

fn sample_record(user_id: &str, slug: &str, is_default: bool) -> StoredProviderInstance {
    let now = Utc::now();
    StoredProviderInstance {
        user_id: user_id.to_owned(),
        view: ProviderInstanceView {
            id: Uuid::now_v7(),
            slug: slug.to_owned(),
            display_name: format!("Provider {slug}"),
            provider_kind: ProviderKind::CustomProvider,
            harness: HarnessKind::ClaudeCode,
            api_protocol: ApiProtocol::Anthropic,
            base_url: Some("https://gateway.example.com".to_owned()),
            has_api_key: true,
            api_key_hint: Some("••••abcd".to_owned()),
            env_vars: BTreeMap::from([("FOO".to_owned(), "bar".to_owned())]),
            secret_env_keys: vec!["TOKEN".to_owned()],
            acp_registry_id: None,
            custom_command: None,
            custom_args: Vec::new(),
            default_model_id: Some("claude-sonnet-4-5".to_owned()),
            custom_models: vec![ProviderModelOption {
                id: "claude-sonnet-4-5".to_owned(),
                label: Some("Sonnet".to_owned()),
            }],
            enabled: true,
            is_default_for_workspace_ai: is_default,
            created_at: now,
            updated_at: now,
        },
        encrypted_secrets: Some(EncryptedProviderSecrets {
            ciphertext: vec![1, 2, 3, 4],
            encryption_version: 2,
            kms_key_id: "local-aes-256-gcm".to_owned(),
        }),
    }
}

#[sqlx::test(migrator = "MACRO_DB_MIGRATIONS")]
async fn pg_store_crud_duplicate_slug_default_switch_and_user_isolation(pool: PgPool) {
    let alice = "macro|alice-provider@example.com";
    let bob = "macro|bob-provider@example.com";
    insert_user(&pool, alice, "alice-provider@example.com")
        .await
        .unwrap();
    insert_user(&pool, bob, "bob-provider@example.com")
        .await
        .unwrap();

    let repo = PgProviderConfigRepo::new(pool.clone());

    let first = repo
        .insert(&sample_record(alice, "gateway-1", true))
        .await
        .unwrap();
    assert_eq!(first.view.slug, "gateway-1");
    assert!(first.view.is_default_for_workspace_ai);
    assert_eq!(repo.count_by_user(alice).await.unwrap(), 1);

    // Duplicate slug for same user yields DuplicateSlug.
    let dup = repo.insert(&sample_record(alice, "gateway-1", false)).await;
    assert!(matches!(dup, Err(ProviderConfigError::DuplicateSlug(_))));

    // Same slug for another user is allowed.
    let bob_row = repo
        .insert(&sample_record(bob, "gateway-1", true))
        .await
        .unwrap();
    assert_eq!(bob_row.user_id, bob);

    // Cross-user get/delete returns None/false.
    assert!(repo.get_by_id(bob, first.view.id).await.unwrap().is_none());
    assert!(!repo.delete(bob, first.view.id).await.unwrap());

    // Inserting a second default workspace AI provider atomically clears the previous default.
    let second = repo
        .insert(&sample_record(alice, "gateway-2", true))
        .await
        .unwrap();
    assert!(second.view.is_default_for_workspace_ai);
    let reloaded_first = repo.get_by_id(alice, first.view.id).await.unwrap().unwrap();
    assert!(!reloaded_first.view.is_default_for_workspace_ai);

    let default_row = repo
        .get_default_for_workspace_ai(alice)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(default_row.view.id, second.view.id);

    // Updating a missing or unowned row with is_default_for_workspace_ai = true
    // must return Ok(None) and roll back without clearing Alice's existing default.
    let mut missing_default = sample_record(alice, "ghost-default", true);
    missing_default.view.id = Uuid::now_v7();
    assert!(repo.update(&missing_default).await.unwrap().is_none());
    let mut unowned_default = bob_row.clone();
    unowned_default.user_id = alice.to_owned();
    unowned_default.view.is_default_for_workspace_ai = true;
    assert!(repo.update(&unowned_default).await.unwrap().is_none());
    let still_default = repo
        .get_default_for_workspace_ai(alice)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still_default.view.id, second.view.id);

    // Updating harness and disabling excludes it from list_enabled_by_user.
    let mut updated_record = second.clone();
    updated_record.view.harness = HarnessKind::Antigravity;
    updated_record.view.enabled = false;
    let updated = repo.update(&updated_record).await.unwrap().unwrap();
    assert_eq!(updated.view.harness, HarnessKind::Antigravity);
    assert!(!updated.view.enabled);

    let all_alice = repo.list_by_user(alice).await.unwrap();
    assert_eq!(all_alice.len(), 2);
    let enabled_alice = repo.list_enabled_by_user(alice).await.unwrap();
    assert_eq!(enabled_alice.len(), 1);
    assert_eq!(enabled_alice[0].view.id, first.view.id);

    // Deleting works and returns false on repeat.
    assert!(repo.delete(alice, first.view.id).await.unwrap());
    assert!(!repo.delete(alice, first.view.id).await.unwrap());
}
