use macro_db_client::user::organization::{
    get_organization_roles_for_user, match_user_to_organization,
};

#[cfg(test)]
mod test;

/// A unique placeholder customer id for the legacy `macro_user.stripe_customer_id`
/// column, which carries a `UNIQUE NOT NULL` constraint.
fn local_stripe_customer_id(email: &str) -> String {
    format!("local-stripe-customer-{email}")
}

/// Creates a new user
/// This is a fairly involved process and as such will be well documented and broken up into
/// multiple easy-to-follow functions
///
/// Returns the (user_id, Option<organization_id>)
#[tracing::instrument(skip(db), err)]
pub async fn create_user(
    fusionauth_user_id: &str,
    username: &str,
    email: &str,
    is_verified: bool,
    db: &sqlx::Pool<sqlx::Postgres>,
    is_agent: bool,
) -> anyhow::Result<(String, Option<i32>)> {
    let macro_user_customer_id = local_stripe_customer_id(email);

    let organization_id = match_user_to_organization(db, email).await?;

    let roles = match organization_id {
        Some(organization_id) => {
            get_organization_roles_for_user(db, organization_id, email).await?
        }
        None => ["self_serve".to_string()].into_iter().collect(),
    };

    tracing::info!(organization_id=?organization_id, roles=?roles, "resolved organization and roles for new user");

    // Create user in macrodb
    let user_id = macro_db_client::user::create_user::create_user(
        db,
        fusionauth_user_id,
        username,
        email,
        is_verified,
        &macro_user_customer_id,
        None,
        organization_id,
        roles,
        is_agent,
    )
    .await?;

    tracing::info!(user_id, "created macro user and user profile in macrodb");

    if organization_id.is_some() {
        macro_db_client::organization::delete_organization_invitation(db.clone(), email).await?;
        tracing::info!(organization_id=?organization_id, "deleted pending organization invitation");
    }

    Ok((user_id, organization_id))
}

#[tracing::instrument(skip(db))]
pub async fn create_user_profile(
    fusionauth_user_id: &str,
    email: &str,
    db: &sqlx::Pool<sqlx::Postgres>,
) -> anyhow::Result<()> {
    let organization_id = match_user_to_organization(db, email).await?;
    tracing::trace!(organization_id=?organization_id, "matched user to organization");

    let roles = match organization_id {
        Some(organization_id) => {
            get_organization_roles_for_user(db, organization_id, email).await?
        }
        None => ["self_serve".to_string()].into_iter().collect(),
    };

    tracing::trace!(roles=?roles, "got roles for user");

    // Create user in macrodb
    macro_db_client::user::create_user::create_user_profile(
        db,
        fusionauth_user_id,
        email,
        organization_id,
        roles,
    )
    .await?;

    if organization_id.is_some() {
        macro_db_client::organization::delete_organization_invitation(db.clone(), email).await?;
    }

    tracing::trace!("created user in macrodb");

    Ok(())
}
