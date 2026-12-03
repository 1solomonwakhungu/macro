//! Adapters for authentication service use cases.

pub mod agent_addresses;
pub mod agent_connections;
pub mod agent_mailboxes;
pub mod agent_model_costs;
pub mod agent_picture_events;
pub mod crm_member_access;
pub mod email_code_signup;
pub mod google_identity_links;
mod internal_cleanup;
pub mod invite_rewards;
pub mod microsoft;
pub mod team_owned_entity_cleanup;
pub mod user_deletion;
