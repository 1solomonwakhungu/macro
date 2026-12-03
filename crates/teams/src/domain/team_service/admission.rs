//! Admitting a member to a team. Every way of joining (an accepted invite,
//! domain auto-join, the invite link, an agent teammate) writes the membership
//! row and runs [`TeamServiceImpl::admit_member`], which grants the team roles
//! and joins the team's channels, undoing completed steps if a later one fails.

use std::collections::HashSet;

use channels::domain::ports::ChannelService;
use macro_event_broker::MacroEventBroker;
use notification::domain::service::NotificationIngress;
use roles_and_permissions::domain::{
    model::{RoleId, UserRolesAndPermissionsError},
    port::UserRolesAndPermissionsService,
};

use super::{TeamServiceImpl, channel_error_to_team_error, team_member_roles_to_add};
use crate::domain::{
    contacts_enqueuer::ContactsEnqueuer,
    crm_enqueuer::CrmEnqueuer,
    model::{AcceptedTeamInvite, JoinTeamError, TeamMember},
    owned_entity_cleanup::OwnedEntityCleanup,
    team_analytics::TeamAnalytics,
    team_crm_settings_repo::TeamCrmSettingsRepository,
    team_repo::TeamRepository,
};

/// How the membership row was written, so a failed admission removes it the
/// same way.
pub(super) enum Membership<'a> {
    /// An accepted invite: undoing it restores the invite.
    Invite(&'a AcceptedTeamInvite<'a>),
    /// A direct add (domain auto-join, invite link, agent teammate).
    Direct,
}

/// What an admission has done so far, undone in reverse when a later step
/// fails.
struct Undo<'a> {
    membership: Membership<'a>,
    /// Only the roles the admission added.
    roles: Vec<RoleId>,
    /// The member was added to the team's channels.
    channels: bool,
}

impl<'a> Undo<'a> {
    fn new(membership: Membership<'a>) -> Self {
        Self {
            membership,
            roles: Vec::new(),
            channels: false,
        }
    }
}

impl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC>
    TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC>
where
    TR: TeamRepository,
    CS: ChannelService + Clone,
    URPS: UserRolesAndPermissionsService,
    NI: NotificationIngress,
    CE: CrmEnqueuer,
    TCRMS: TeamCrmSettingsRepository,
    TA: TeamAnalytics,
    CNE: ContactsEnqueuer,
    EB: MacroEventBroker,
    OEC: OwnedEntityCleanup,
{
    /// Grants team roles and adds a newly joined member to the team's channels.
    /// If any step fails, everything before it is undone, the membership included.
    #[tracing::instrument(
        name = "team.admit_member",
        skip_all,
        fields(team_id = %member.team_id),
        err
    )]
    pub(super) async fn admit_member(
        &self,
        member: &TeamMember<'static>,
        membership: Membership<'_>,
    ) -> Result<(), JoinTeamError> {
        let mut undo = Undo::new(membership);
        let roles_before = match self
            .user_roles_and_permissions_service
            .get_user_roles(&member.user_id)
            .await
        {
            Ok(roles) => roles,
            Err(error) => {
                self.undo_admission(member, undo).await;
                return Err(error.into());
            }
        };

        let admitted = self
            .admit_member_steps(member, &roles_before, &mut undo)
            .await;
        if let Err(error) = &admitted {
            tracing::warn!(error = ?error, "admitting a team member failed; undoing the join");
            self.undo_admission(member, undo).await;
        }
        admitted
    }

    async fn admit_member_steps(
        &self,
        member: &TeamMember<'static>,
        roles_before: &HashSet<RoleId>,
        undo: &mut Undo<'_>,
    ) -> Result<(), JoinTeamError> {
        undo.roles = self.add_seat_roles(member, roles_before).await?;

        self.channel_service
            .auto_join_by_team_id(&member.team_id, &member.user_id)
            .await
            .map_err(|error| JoinTeamError::TeamError(channel_error_to_team_error(error)))?;
        undo.channels = true;

        Ok(())
    }

    /// Adds the team member roles and returns the ones the member did not
    /// already hold, so undoing the join removes only those.
    async fn add_seat_roles(
        &self,
        member: &TeamMember<'_>,
        held: &HashSet<RoleId>,
    ) -> Result<Vec<RoleId>, UserRolesAndPermissionsError> {
        let added: Vec<RoleId> = team_member_roles_to_add(member.plan)
            .into_iter()
            .filter(|role| !held.contains(role))
            .collect();
        if let Ok(roles) = non_empty::NonEmpty::new(added.as_slice()) {
            self.user_roles_and_permissions_service
                .dangerous_upsert_roles_for_user(&member.user_id, roles)
                .await?;
        }
        Ok(added)
    }

    /// Best-effort undo of an admission, in reverse order. Failures are
    /// logged; the join itself has already failed.
    async fn undo_admission(&self, member: &TeamMember<'_>, undo: Undo<'_>) {
        if undo.channels {
            self.channel_service
                .leave_by_team_id(&member.team_id, &member.user_id)
                .await
                .inspect_err(|error| {
                    tracing::error!(error = ?error, "unable to leave the channels of a failed team join");
                })
                .ok();
        }
        if let Ok(roles) = non_empty::NonEmpty::new(undo.roles.as_slice()) {
            self.user_roles_and_permissions_service
                .dangerous_remove_roles_from_user(&member.user_id, &roles)
                .await
                .inspect_err(|error| {
                    tracing::error!(error = ?error, "unable to remove the roles of a failed team join");
                })
                .ok();
        }
        let removed = match undo.membership {
            Membership::Invite(accepted) => self
                .team_repository
                .rollback_accept_team_invite(accepted)
                .await
                .map_err(|error| format!("{error:?}")),
            Membership::Direct => self
                .team_repository
                .remove_user_from_team(&member.team_id, &member.user_id)
                .await
                .map(|_| ())
                .map_err(|error| format!("{error:?}")),
        };
        if let Err(error) = removed {
            tracing::error!(
                error,
                "unable to remove the membership of a failed team join"
            );
        }
    }
}
