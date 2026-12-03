//! Errors of the team domain.

use super::*;

/// Errors for team
#[derive(Debug, thiserror::Error)]
pub enum TeamError {
    /// The team does not exist
    #[error("The team does not exist")]
    TeamDoesNotExist,
    /// Team member was not found
    #[error("Team member not found for team {0}")]
    TeamMemberNotFound(uuid::Uuid),
    /// The team invite does not exist
    #[error("The team invite does not exist")]
    TeamInviteDoesNotExist,
    /// The team is held by another write (a CRM import) past the lock
    /// timeout; retrying later succeeds.
    #[error("The team is busy; try again shortly")]
    Busy,
    /// Preference writes are not enabled for this deployment yet.
    #[error("CRM access changes are not available yet")]
    CrmAccessChangesUnavailable,
    /// Underlying entity access error
    #[error("Access error")]
    AccessError(#[from] entity_access::domain::models::AccessError),
    /// Bad request
    #[error("Bad request: {0}")]
    BadRequest(String),
    /// Storage layer error
    #[error("Storage layer error {0}")]
    StorageLayerError(#[from] anyhow::Error),
}

/// Errors for creating team
#[derive(Debug, thiserror::Error)]
pub enum CreateTeamError {
    /// The team name is invalid
    #[error("The team name is invalid: {0}")]
    InvalidTeamName(String),
    /// The user is already on a team; a user can be on at most one.
    #[error("the user is already on a team")]
    AlreadyOnTeam,
    /// Storage layer error
    #[error("Storage layer error {0}")]
    StorageLayerError(#[from] anyhow::Error),
}

/// Errors for inviting users to team
#[derive(Debug, thiserror::Error)]
pub enum InviteUsersToTeamError {
    /// The team has hit its daily limit on new invites
    #[error("the team has sent too many invites today")]
    TooManyEmails,
    /// The team only allows admins to invite and the caller is not an admin
    #[error("only team admins may invite users to this team")]
    NonAdminInvitesDisabled,
    /// Underlying team error
    #[error("Underlying team error {0}")]
    TeamError(#[from] TeamError),
    /// Storage layer error
    #[error("Storage layer error {0}")]
    StorageLayerError(#[from] anyhow::Error),
}

/// Errors for removing a user from a team
#[derive(Debug, thiserror::Error)]
pub enum RemoveUserFromTeamError {
    /// The team does not exist
    #[error("The team does not exist")]
    TeamDoesNotExist,
    /// The user is not in the team
    #[error("The user is not in the team")]
    UserNotInTeam,
    /// The member is an agent teammate: removing it as a person would leave
    /// its computer running and its keys working.
    #[error("agent teammates are removed with the team agents removal, not as members")]
    AgentTeammate,
    /// Team error
    #[error("Team error")]
    TeamError(#[from] TeamError),
    /// The user is the owner of the team
    #[error("Cannot remove owner")]
    CannotRemoveOwner,
    /// Storage layer error
    #[error("Storage layer error")]
    StorageLayerError(#[from] anyhow::Error),
    /// Remove roles from user error
    #[error("Remove roles from user error")]
    RemoveRolesFromUserError(#[from] UserRolesAndPermissionsError),
    /// The member is not an agent seat and cannot be taken back with the agent-join undo path.
    #[error("The member's seat is not included")]
    SeatNotIncluded,
}

/// Errors for removing a team invite
#[derive(Debug, thiserror::Error)]
pub enum RemoveTeamInviteError {
    /// The user is not invited to the team
    #[error("The user is not invited to the team")]
    UserNotInTeam,
    /// The team invite does not exist
    #[error("The team invite does not exist")]
    TeamInviteDoesNotExist,
    /// Storage layer error
    #[error("Storage layer error {0}")]
    StorageLayerError(#[from] anyhow::Error),
    /// Underlying team error
    #[error("Underlying team error {0}")]
    TeamError(#[from] TeamError),
}

/// Errors for deleting a team
#[derive(Debug, thiserror::Error)]
pub enum DeleteTeamError {
    /// Storage layer error
    #[error("Storage layer error")]
    StorageLayerError(#[from] anyhow::Error),
    /// Underlying team error
    #[error("Underlying team error")]
    TeamError(#[from] TeamError),
    /// Remove roles from user error
    #[error("Remove roles from user error")]
    RemoveRolesFromUserError(#[from] UserRolesAndPermissionsError),
    /// The team's content could not be purged, so the team was not deleted
    #[error("unable to purge the team's content")]
    OwnedEntityCleanup(#[from] OwnedEntityCleanupError),
}

/// Errors for detaching a user from every team ahead of account deletion
#[derive(Debug, thiserror::Error)]
pub enum RemoveUserFromAllTeamsError {
    /// Underlying team error
    #[error("Underlying team error")]
    TeamError(#[from] TeamError),
    /// A team the user owns could not be deleted
    #[error("Unable to delete a team the user owns")]
    DeleteTeam(#[from] DeleteTeamError),
    /// The user could not be removed from a team they belong to
    #[error("Unable to remove the user from a team")]
    RemoveUserFromTeam(#[from] RemoveUserFromTeamError),
}

/// Errors for joining a team
#[derive(Debug, thiserror::Error)]
pub enum JoinTeamError {
    /// Storage layer error
    #[error("Storage layer error")]
    StorageLayerError(#[from] anyhow::Error),
    /// Underlying team error
    #[error("Underlying team error")]
    TeamError(#[from] TeamError),
    /// The user was not invited to the team
    #[error("User not invited")]
    UserNotInvited,
    #[error("Underlying user roles and permissions error")]
    /// Underlying user roles and permissions error
    AddRolesToUserError(#[from] UserRolesAndPermissionsError),
}

/// Errors for toggling a team's auto-join domain
#[derive(Debug, thiserror::Error)]
pub enum ToggleAutoJoinDomainError {
    /// The team owner's email domain is a generic email provider domain
    #[error("Auto-join isn't available for {0}")]
    GenericDomainNotAllowed(String),
    /// Underlying team error
    #[error("Underlying team error {0}")]
    TeamError(#[from] TeamError),
}

/// Errors for adding a user to a team without an email invite: by matching
/// the team's auto-join domain, or through the team's invite link.
#[derive(Debug, thiserror::Error)]
pub enum JoinTeamDirectlyError {
    /// Underlying team error
    #[error("Underlying team error {0}")]
    TeamError(#[from] TeamError),
    /// Underlying join team error
    #[error("Underlying join team error {0}")]
    JoinTeamError(#[from] JoinTeamError),
    /// The user is already a member of the team.
    #[error("The user is already a member of the team")]
    AlreadyMember,
}
