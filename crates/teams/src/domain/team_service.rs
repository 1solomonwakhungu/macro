//! Contains the service logic for teams

mod admission;
mod invite_link;
#[cfg(feature = "ports")]
pub mod invite_reminders;
#[cfg(test)]
mod test;

use std::{collections::HashSet, sync::Arc};

use channels::domain::{
    models::{ChannelType, CreateChannelRequest, Sender},
    ports::{ChannelMutationErr, ChannelService},
};
use entity_access::domain::models::{
    AdminTeamRole, EntityAccessReceipt, MemberTeamRole, OwnerTeamRole,
};
use macro_event_broker::{MacroEventBroker, NoopMacroEventBroker};
use macro_user_id::{
    cowlike::CowLike,
    email::{Email, ReadEmailParts},
    lowercased::Lowercase,
    user_id::MacroUserIdStr,
};
use roles_and_permissions::domain::{model::RoleId, port::UserRolesAndPermissionsService};

#[cfg(feature = "ports")]
use model_entity::EntityType;
#[cfg(feature = "ports")]
use model_notifications::{InviteToTeamMetadata, InviteePlan};
#[cfg(feature = "ports")]
use notification::domain::{models::SendNotificationRequestBuilder, service::NotificationIngress};

use crate::domain::{
    contacts_enqueuer::{ContactsEnqueuer, NoOpContactsEnqueuer},
    crm_enqueuer::CrmEnqueuer,
    crm_member_access::{CrmAccessRollout, DisabledCrmAccessRollout},
    events::{
        OwnedEntityMetadata, TeamAutoJoinDomainToggledMetadata, TeamCreatedMetadata,
        TeamDeletedMetadata, TeamInviteCreatedMetadata, TeamInviteRejectedMetadata,
        TeamInviteRevokedMetadata, TeamJoinMethod, TeamMacroEvent, TeamMemberJoinedMetadata,
        TeamMemberRemovedMetadata, TeamMemberRoleChangedMetadata, TeamUpdatedMetadata,
    },
    invite_rewards::{InviteRewardEvent, InviteRewarder, NoOpInviteRewarder},
    model::{
        CreateTeamError, DeleteTeamError, InviteUsersToTeamError, JoinTeamDirectlyError,
        JoinTeamError, PatchTeamCrmSettingsResponse, PatchTeamRequest, RemoveTeamInviteError,
        RemoveUserFromAllTeamsError, RemoveUserFromTeamError, RemovedTeamMember, SeatPlan, Team,
        TeamError, TeamInvite, TeamInviteDetails, TeamMember, TeamMembers, TeamRole,
        TeamWithMembers, ToggleAutoJoinDomainError, is_generic_email_domain, team_slug_from_name,
    },
    owned_entity_cleanup::{
        OwnedEntityCleanup, OwnedEntityCleanupError, UnwiredOwnedEntityCleanup, clear_team,
    },
    team_analytics::{NoOpTeamAnalytics, TeamAnalytics, TeamAnalyticsEvent},
    team_crm_settings_repo::TeamCrmSettingsRepository,
    team_repo::{TeamMembersService, TeamRepository, TeamService},
};
use admission::Membership;

/// Most new invites a non-enterprise team may create in a rolling day.
const MAX_TEAM_INVITES_PER_DAY: usize = 50;

/// How long after an invite's last email it may be sent again: the invite
/// email's own rate-limit window, so a resend is never dropped by it.
#[cfg(feature = "ports")]
pub fn invite_resend_interval() -> std::time::Duration {
    use notification::domain::models::NotificationExtEmail;
    InviteToTeamMetadata::rate_limit_config().window
}

/// The roles a team member holds: the team subscriber role plus the tier role
/// for their seat plan.
fn team_member_roles_to_add(plan: SeatPlan) -> Vec<RoleId> {
    vec![RoleId::TeamSubscriber, plan.role()]
}

/// The roles stripped when a member leaves a team: the team subscriber role
/// and every seat plan's tier role.
fn team_member_roles_to_remove() -> Vec<RoleId> {
    std::iter::once(RoleId::TeamSubscriber)
        .chain(SeatPlan::ALL.iter().map(|plan| plan.role()))
        .collect()
}

/// Whether a direct join is a regular human member or an agent teammate seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeatKind {
    /// A regular human team member.
    Member,
    /// An agent teammate seat (stored as `seat_included = true`).
    Included,
}

/// Implementation of the TeamService using a TeamRepository
#[derive(Debug)]
pub struct TeamServiceImpl<
    TR,
    CS,
    URPS,
    NI,
    CE,
    TCRMS,
    TA = NoOpTeamAnalytics,
    CNE = NoOpContactsEnqueuer,
    EB = NoopMacroEventBroker,
    OEC = UnwiredOwnedEntityCleanup,
> where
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
    /// The underlying team repository
    team_repository: TR,
    /// The channel service
    channel_service: CS,
    /// The underlying user roles and permissions service
    user_roles_and_permissions_service: URPS,
    /// The notification ingress service
    notification_ingress: Arc<NI>,
    /// Outbound enqueuer for the populate / depopulate CRM backfills
    /// fired from `create_team` / `join_team` / `remove_user_from_team`.
    /// See [`CrmEnqueuer`].
    crm_enqueuer: CE,
    /// Legacy CRM settings repository retained for construction compatibility.
    /// Team-wide enable/disable commands no longer enroll mailboxes or purge rows.
    team_crm_settings_repository: TCRMS,
    /// Outbound port for best-effort team lifecycle analytics events.
    team_analytics: TA,
    /// Outbound port for contact connections created through team membership.
    contacts_enqueuer: CNE,
    /// Outbound port for best-effort team events.
    event_broker: EB,
    /// Outbound port that purges everything a team owns before the team is
    /// deleted. The default refuses, so an unwired service cannot delete teams.
    owned_entity_cleanup: OEC,
    /// Rewards whoever brought a new member onto the team.
    invite_rewarder: Arc<dyn InviteRewarder>,
    /// Gates preference changes until every membership writer is upgraded.
    crm_access_rollout: Arc<dyn CrmAccessRollout>,
}

fn channel_error_to_team_error(error: ChannelMutationErr) -> TeamError {
    TeamError::StorageLayerError(error.into())
}

impl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC> Clone
    for TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC>
where
    TR: TeamRepository,
    CS: ChannelService + Clone,
    URPS: UserRolesAndPermissionsService,
    NI: NotificationIngress,
    CE: CrmEnqueuer,
    TCRMS: TeamCrmSettingsRepository,
    TA: TeamAnalytics,
    CNE: ContactsEnqueuer,
    EB: MacroEventBroker + Clone,
    OEC: OwnedEntityCleanup,
{
    fn clone(&self) -> Self {
        Self {
            team_repository: self.team_repository.clone(),
            channel_service: self.channel_service.clone(),
            user_roles_and_permissions_service: self.user_roles_and_permissions_service.clone(),
            notification_ingress: self.notification_ingress.clone(),
            crm_enqueuer: self.crm_enqueuer.clone(),
            team_crm_settings_repository: self.team_crm_settings_repository.clone(),
            team_analytics: self.team_analytics.clone(),
            contacts_enqueuer: self.contacts_enqueuer.clone(),
            event_broker: self.event_broker.clone(),
            owned_entity_cleanup: self.owned_entity_cleanup.clone(),
            invite_rewarder: self.invite_rewarder.clone(),
            crm_access_rollout: self.crm_access_rollout.clone(),
        }
    }
}

impl<TR, CS, URPS, NI, CE, TCRMS>
    TeamServiceImpl<
        TR,
        CS,
        URPS,
        NI,
        CE,
        TCRMS,
        NoOpTeamAnalytics,
        NoOpContactsEnqueuer,
        NoopMacroEventBroker,
        UnwiredOwnedEntityCleanup,
    >
where
    TR: TeamRepository,
    CS: ChannelService + Clone,
    URPS: UserRolesAndPermissionsService,
    NI: NotificationIngress,
    CE: CrmEnqueuer,
    TCRMS: TeamCrmSettingsRepository,
{
    /// Creates a new TeamService with no-op analytics.
    pub fn new(
        team_repository: TR,
        channel_service: CS,
        user_roles_and_permissions_service: URPS,
        notification_ingress: Arc<NI>,
        crm_enqueuer: CE,
        team_crm_settings_repository: TCRMS,
    ) -> Self {
        Self::new_with_analytics(
            team_repository,
            channel_service,
            user_roles_and_permissions_service,
            notification_ingress,
            crm_enqueuer,
            team_crm_settings_repository,
            NoOpTeamAnalytics,
        )
    }
}

impl<TR, CS, URPS, NI, CE, TCRMS, TA>
    TeamServiceImpl<
        TR,
        CS,
        URPS,
        NI,
        CE,
        TCRMS,
        TA,
        NoOpContactsEnqueuer,
        NoopMacroEventBroker,
        UnwiredOwnedEntityCleanup,
    >
where
    TR: TeamRepository,
    CS: ChannelService + Clone,
    URPS: UserRolesAndPermissionsService,
    NI: NotificationIngress,
    CE: CrmEnqueuer,
    TCRMS: TeamCrmSettingsRepository,
    TA: TeamAnalytics,
{
    /// Creates a new TeamService with an analytics implementation.
    #[allow(
        clippy::too_many_arguments,
        reason = "constructor mirrors TeamServiceImpl::new plus analytics port"
    )]
    pub fn new_with_analytics(
        team_repository: TR,
        channel_service: CS,
        user_roles_and_permissions_service: URPS,
        notification_ingress: Arc<NI>,
        crm_enqueuer: CE,
        team_crm_settings_repository: TCRMS,
        team_analytics: TA,
    ) -> Self {
        Self {
            team_repository,
            channel_service,
            user_roles_and_permissions_service,
            notification_ingress,
            crm_enqueuer,
            team_crm_settings_repository,
            team_analytics,
            contacts_enqueuer: NoOpContactsEnqueuer,
            event_broker: NoopMacroEventBroker,
            owned_entity_cleanup: UnwiredOwnedEntityCleanup,
            invite_rewarder: Arc::new(NoOpInviteRewarder),
            crm_access_rollout: Arc::new(DisabledCrmAccessRollout),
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
    /// Adds the user to the team without an email invite (domain auto-join,
    /// invite link, or agent teammate), then runs the same roles / channels
    /// side effects as `join_team`, rolling the membership back if any of them
    /// fail. Returns None when the user is already a member.
    #[tracing::instrument(skip(self, user_id, join_method), fields(join_method = <&str>::from(&join_method)), err)]
    async fn join_team_directly(
        &self,
        team_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
        join_method: TeamJoinMethod,
        seat_kind: SeatKind,
    ) -> Result<Option<TeamMember<'static>>, JoinTeamDirectlyError> {
        let team_id = *team_id;
        let Some(team_member) = self
            .team_repository
            .add_user_to_team(&team_id, user_id, seat_kind == SeatKind::Included)
            .await?
        else {
            tracing::info!(%team_id, "skipping direct team join: user is already a member");
            return Ok(None);
        };
        self.admit_member(&team_member, Membership::Direct).await?;

        let teammate_ids = self.welcome_member(&team_member).await;
        // NOTE: no TeamJoined analytics event here - that event is tied to
        // the team invite that was accepted, and a direct join has none.
        self.publish_team_event(&TeamMacroEvent::member_joined(TeamMemberJoinedMetadata {
            team_id,
            member_id: team_member.user_id.clone().into_owned(),
            teammate_ids,
            role: team_member.role,
            join_method,
        }));

        Ok(Some(team_member))
    }

    /// The best-effort side effects of a join, once it has committed: seed
    /// the member's CRM from their sent mail, and tell the member and their
    /// teammates about each other. Returns the teammates.
    async fn welcome_member(&self, member: &TeamMember<'_>) -> Vec<MacroUserIdStr<'static>> {
        // A missed enqueue is covered by per-message CRM fan-out, and the
        // email-service consumer is idempotent, so it never fails the join.
        if let Err(e) = self
            .crm_enqueuer
            .enqueue_populate_crm_for_user(&member.user_id)
            .await
        {
            tracing::error!(
                error = ?e,
                team_id = %member.team_id,
                "Failed to enqueue PopulateCrmForUser after a team join; CRM tables will not be seeded from sent-mail history (per-message fan-out will still cover future sends)"
            );
        }

        let teammate_ids = self
            .teammate_ids_except(&member.team_id, &member.user_id)
            .await;
        self.enqueue_joining_user_contacts(&member.user_id, &teammate_ids)
            .await;
        self.send_teammates_changed(&member.team_id, &member.user_id, &teammate_ids)
            .await;
        teammate_ids
    }

    /// Replaces the contacts enqueuer while preserving every other service dependency.
    pub fn with_contacts_enqueuer<CNE2>(
        self,
        contacts_enqueuer: CNE2,
    ) -> TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE2, EB, OEC>
    where
        CNE2: ContactsEnqueuer,
    {
        TeamServiceImpl {
            team_repository: self.team_repository,
            channel_service: self.channel_service,
            user_roles_and_permissions_service: self.user_roles_and_permissions_service,
            notification_ingress: self.notification_ingress,
            crm_enqueuer: self.crm_enqueuer,
            team_crm_settings_repository: self.team_crm_settings_repository,
            team_analytics: self.team_analytics,
            contacts_enqueuer,
            event_broker: self.event_broker,
            owned_entity_cleanup: self.owned_entity_cleanup,
            invite_rewarder: self.invite_rewarder,
            crm_access_rollout: self.crm_access_rollout,
        }
    }

    /// Replaces the event broker while preserving every other service dependency.
    pub fn with_event_broker<EB2>(
        self,
        event_broker: EB2,
    ) -> TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB2, OEC>
    where
        EB2: MacroEventBroker,
    {
        TeamServiceImpl {
            team_repository: self.team_repository,
            channel_service: self.channel_service,
            user_roles_and_permissions_service: self.user_roles_and_permissions_service,
            notification_ingress: self.notification_ingress,
            crm_enqueuer: self.crm_enqueuer,
            team_crm_settings_repository: self.team_crm_settings_repository,
            team_analytics: self.team_analytics,
            contacts_enqueuer: self.contacts_enqueuer,
            event_broker,
            owned_entity_cleanup: self.owned_entity_cleanup,
            invite_rewarder: self.invite_rewarder,
            crm_access_rollout: self.crm_access_rollout,
        }
    }

    /// Supply the rollout gate for CRM preference writes. Read enforcement is unconditional.
    pub fn with_crm_access_rollout(mut self, rollout: Arc<dyn CrmAccessRollout>) -> Self {
        self.crm_access_rollout = rollout;
        self
    }

    /// Replaces the rewarder for whoever brought a new member onto a team.
    pub fn with_invite_rewarder(mut self, invite_rewarder: Arc<dyn InviteRewarder>) -> Self {
        self.invite_rewarder = invite_rewarder;
        self
    }

    /// Rewards `inviter` for `joined`, best-effort: the join already happened.
    pub(crate) async fn reward_inviter(
        &self,
        inviter: &MacroUserIdStr<'_>,
        joined: &MacroUserIdStr<'_>,
        event_key: String,
    ) {
        if inviter == joined {
            return;
        }
        let event = InviteRewardEvent {
            inviter: inviter.clone().into_owned(),
            joined: joined.clone().into_owned(),
            event_key,
        };
        if let Err(error) = self.invite_rewarder.reward_inviter(event).await {
            tracing::error!(
                error = ?error,
                inviter = %inviter,
                "failed to reward the inviter for a team join"
            );
        }
    }

    /// Replaces the owned-entity cleanup that team deletion purges through
    /// while preserving every other service dependency.
    pub fn with_owned_entity_cleanup<OEC2>(
        self,
        owned_entity_cleanup: OEC2,
    ) -> TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC2>
    where
        OEC2: OwnedEntityCleanup,
    {
        TeamServiceImpl {
            team_repository: self.team_repository,
            channel_service: self.channel_service,
            user_roles_and_permissions_service: self.user_roles_and_permissions_service,
            notification_ingress: self.notification_ingress,
            crm_enqueuer: self.crm_enqueuer,
            team_crm_settings_repository: self.team_crm_settings_repository,
            team_analytics: self.team_analytics,
            contacts_enqueuer: self.contacts_enqueuer,
            event_broker: self.event_broker,
            owned_entity_cleanup,
            invite_rewarder: self.invite_rewarder,
            crm_access_rollout: self.crm_access_rollout,
        }
    }

    async fn restore_after_channels_left(
        &self,
        removed_member: &RemovedTeamMember<'_>,
        seat_included: bool,
        user_id: &MacroUserIdStr<'_>,
        left_channel_ids: &[uuid::Uuid],
        failed_step: &'static str,
    ) {
        self.channel_service
            .restore_by_channel_ids(user_id, left_channel_ids)
            .await
            .inspect_err(|rollback_err| {
                tracing::error!(
                    error = ?rollback_err,
                    failed_step,
                    "unable to rollback team channel membership after {failed_step} failed"
                );
            })
            .ok();
        self.team_repository
            .rollback_remove_user_from_team(removed_member, seat_included)
            .await
            .inspect_err(|rollback_err| {
                tracing::error!(
                    error = ?rollback_err,
                    failed_step,
                    "unable to rollback removed team member after {failed_step} failed"
                );
            })
            .ok();
    }

    /// Deletes `team_id` on behalf of `actor_user_id`. Purges everything the
    /// team and its bots own, releases computers, deletes the team with its
    /// memberships, bots, and grants, publishes `team.deleted`, and strips
    /// the team subscriber role from members who are on no other team.
    ///
    /// A failed purge stops before the team row, so the team stays intact and
    /// deleting it again resumes where this attempt stopped.
    async fn delete_team_as(
        &self,
        team_id: uuid::Uuid,
        actor_user_id: MacroUserIdStr<'static>,
    ) -> Result<(), DeleteTeamError> {
        let members = self.team_repository.get_all_team_members(&team_id).await?;
        let member_user_ids: Vec<_> = members
            .iter()
            .map(|member| member.user_id.clone().into_owned())
            .collect();

        let cleared = clear_team(&self.owned_entity_cleanup, team_id)
            .await
            .map_err(DeleteTeamError::OwnedEntityCleanup)?;
        // Computers outlive the team row: release them first so their guests
        // and harnesses go through their own lifecycle.
        self.owned_entity_cleanup
            .release_computers(team_id)
            .await
            .map_err(|source| {
                DeleteTeamError::OwnedEntityCleanup(OwnedEntityCleanupError::ReleaseComputers {
                    source: Box::new(source),
                })
            })?;

        self.team_repository
            .delete_team(&cleared)
            .await
            .map_err(DeleteTeamError::TeamError)?;
        // Every member lost every other member as a teammate.
        if member_user_ids.len() > 1 {
            self.send_directory_changed(&team_id, member_user_ids.clone(), member_user_ids.clone())
                .await;
        }
        self.publish_team_event(&TeamMacroEvent::deleted(TeamDeletedMetadata {
            team_id,
            actor_user_id,
            member_user_ids,
            bot_ids: cleared.bot_ids().to_vec(),
            owned_entities: cleared
                .purged()
                .iter()
                .map(OwnedEntityMetadata::from)
                .collect(),
        }));

        // Remove roles for team members
        let roles = vec![RoleId::TeamSubscriber];
        let roles = non_empty::NonEmpty::new(roles.as_slice()).unwrap();

        // TODO: speed this up
        for member in members {
            if !self
                .team_repository
                .is_user_member_of_team(&member.user_id)
                .await?
            {
                self.user_roles_and_permissions_service
                    .dangerous_remove_roles_from_user(&member.user_id, &roles)
                    .await
                    .map_err(DeleteTeamError::RemoveRolesFromUserError)?;
            }
        }

        Ok(())
    }

    /// Removes `user_id` from `team_id` on behalf of `removed_by_id`, rolling
    /// back every completed side effect when a later one fails.
    async fn remove_member(
        &self,
        team_id: uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
        removed_by_id: MacroUserIdStr<'static>,
    ) -> Result<(), RemoveUserFromTeamError> {
        let seat_included = self
            .team_repository
            .is_seat_included(&team_id, user_id)
            .await?;

        let roles_to_remove = team_member_roles_to_remove();
        let removed_member = self
            .team_repository
            .remove_user_from_team(&team_id, user_id)
            .await?;

        let left_channel_ids = match self
            .channel_service
            .leave_by_team_id(&team_id, user_id)
            .await
        {
            Ok(channel_ids) => channel_ids,
            Err(error) => {
                self.team_repository
                    .rollback_remove_user_from_team(&removed_member, seat_included)
                    .await
                    .inspect_err(|rollback_err| {
                        tracing::error!(
                            error=?rollback_err,
                            "unable to rollback removed team member after removing team member from channels failed"
                        );
                    })
                    .ok();
                return Err(RemoveUserFromTeamError::TeamError(
                    channel_error_to_team_error(error),
                ));
            }
        };

        let roles = non_empty::NonEmpty::new(roles_to_remove.as_slice()).unwrap();

        if let Err(e) = self
            .user_roles_and_permissions_service
            .dangerous_remove_roles_from_user(user_id, &roles)
            .await
        {
            self.restore_after_channels_left(
                &removed_member,
                seat_included,
                user_id,
                &left_channel_ids,
                "removing team member roles",
            )
            .await;
            return Err(RemoveUserFromTeamError::RemoveRolesFromUserError(e));
        }

        // Best-effort: ask the email service to tear down CRM rows
        // sourced from this user's email link. Log and swallow failures
        // - the removal is already committed and the email-service
        // handler is idempotent, so a missed enqueue can be retried
        // without leaving the system in an inconsistent state. Team
        // deletion is handled separately via the
        // `crm_companies.team_id` FK cascade and does NOT route through
        // this enqueuer.
        if let Err(e) = self
            .crm_enqueuer
            .enqueue_depopulate_crm_for_user(&team_id, user_id)
            .await
        {
            tracing::error!(
                error = ?e,
                team_id = %team_id,
                macro_id = %user_id,
                "Failed to enqueue DepopulateCrmForUser after remove_user_from_team; CRM rows owned by the removed user's link will be left in place until manual cleanup"
            );
        }

        let remaining_members = self.teammate_ids_except(&team_id, user_id).await;
        self.send_teammates_changed(&team_id, user_id, &remaining_members)
            .await;

        self.track_team_analytics_event(TeamAnalyticsEvent::TeamLeft {
            team_id,
            member_id: removed_member.member.user_id.clone().into_owned(),
            removed_by_id: removed_by_id.clone(),
            role: removed_member.member.role,
        })
        .await;
        self.publish_team_event(&TeamMacroEvent::member_removed(TeamMemberRemovedMetadata {
            team_id,
            member_id: removed_member.member.user_id.into_owned(),
            removed_by: removed_by_id,
            role: removed_member.member.role,
        }));

        Ok(())
    }

    #[allow(
        dead_code,
        reason = "team mutations publish events in follow-up changes"
    )]
    fn publish_team_event(&self, event: &TeamMacroEvent) {
        drop(self.event_broker.send_event(event).inspect_err(|error| {
            tracing::error!(error = ?error, "failed to schedule team event");
        }));
    }

    async fn track_team_analytics_event(&self, event: TeamAnalyticsEvent) {
        self.team_analytics
            .track_team_event(event)
            .await
            .inspect_err(|error| {
                tracing::error!(
                    error = ?error,
                    "failed to track team analytics event"
                );
            })
            .ok();
    }

    async fn teammate_ids_except(
        &self,
        team_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
    ) -> Vec<MacroUserIdStr<'static>> {
        let Some(team_with_members) = self
            .team_repository
            .get_team_by_id(team_id)
            .await
            .inspect_err(|error| {
                tracing::error!(
                    error = ?error,
                    team_id = %team_id,
                    user_id = %user_id,
                    "failed to load team roster for membership side effects"
                );
            })
            .ok()
        else {
            return Vec::new();
        };

        let joining_user = user_id.clone().into_owned();
        let mut teammate_ids = std::iter::once(team_with_members.team.owner_id)
            .chain(
                team_with_members
                    .members
                    .into_iter()
                    .map(|member| member.user_id),
            )
            .filter(|teammate| teammate != &joining_user)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        teammate_ids.sort_by(|a, b| a.as_ref().cmp(b.as_ref()));
        teammate_ids
    }

    async fn enqueue_joining_user_contacts(
        &self,
        user_id: &MacroUserIdStr<'_>,
        teammate_ids: &[MacroUserIdStr<'static>],
    ) {
        if teammate_ids.is_empty() {
            return;
        }

        let joining_user = user_id.clone().into_owned();
        let connections = teammate_ids
            .iter()
            .cloned()
            .map(|teammate| (joining_user.clone(), teammate))
            .collect::<Vec<_>>();

        self.contacts_enqueuer
            .enqueue_contact_connections(connections)
            .await
            .inspect_err(|error| {
                tracing::error!(
                    error = ?error,
                    user_id = %user_id,
                    "failed to enqueue team contact connections"
                );
            })
            .ok();
    }

    /// Tells `member` and `roster` that they gained or lost each other as
    /// teammates: everyone on the roster re-reads `member`, and `member`
    /// re-reads the roster. Same shape for a join and a removal.
    async fn send_teammates_changed(
        &self,
        team_id: &uuid::Uuid,
        member: &MacroUserIdStr<'_>,
        roster: &[MacroUserIdStr<'static>],
    ) {
        if roster.is_empty() {
            return;
        }

        let member = member.clone().into_owned();
        self.send_directory_changed(team_id, roster.to_vec(), vec![member.clone()])
            .await;
        self.send_directory_changed(team_id, vec![member], roster.to_vec())
            .await;
    }

    /// Best-effort, like the other contacts side effects: the membership is
    /// already committed, and the clients' periodic scan covers a missed
    /// message.
    async fn send_directory_changed(
        &self,
        team_id: &uuid::Uuid,
        users: Vec<MacroUserIdStr<'static>>,
        changed: Vec<MacroUserIdStr<'static>>,
    ) {
        self.contacts_enqueuer
            .directory_changed(users, changed)
            .await
            .inspect_err(|error| {
                tracing::error!(
                    error = ?error,
                    team_id = %team_id,
                    "failed to enqueue team directory change"
                );
            })
            .ok();
    }

    /// The inviter's display name for invite emails. The email falls back to the
    /// inviter's address, so a failed lookup is logged rather than failing the invite.
    async fn inviter_name(&self, inviter: &MacroUserIdStr<'_>) -> Option<String> {
        self.team_repository
            .get_user_display_name(inviter)
            .await
            .inspect_err(|e| tracing::warn!(error=?e, "unable to look up the inviter's name"))
            .ok()
            .flatten()
    }

    /// Sends an invite notification for a team invite
    #[tracing::instrument(skip(self), err)]
    async fn send_invite_notification(
        &self,
        recipient_id: MacroUserIdStr<'_>,
        team_invite_id: uuid::Uuid,
        notification: InviteToTeamMetadata,
    ) -> anyhow::Result<()> {
        let request = SendNotificationRequestBuilder {
            notification_entity: EntityType::Team.with_entity_string(team_invite_id.to_string()),
            secondary_notification_entity: None,
            sender_id: Some(notification.invited_by.clone()),
            notification,
            recipient_ids: HashSet::from([recipient_id]),
        }
        .into_request()
        .with_email()
        .with_conn_gateway();

        self.notification_ingress
            .send_notification(request)
            .await
            .map_err(|e| anyhow::anyhow!("failed to send notification: {}", e))?;

        Ok(())
    }
}

impl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC> TeamMembersService
    for TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC>
where
    TR: TeamRepository,
    CS: ChannelService + Clone,
    URPS: UserRolesAndPermissionsService,
    NI: NotificationIngress,
    CE: CrmEnqueuer,
    TCRMS: TeamCrmSettingsRepository,
    TA: TeamAnalytics,
    CNE: ContactsEnqueuer,
    EB: MacroEventBroker + Clone,
    OEC: OwnedEntityCleanup,
{
    #[tracing::instrument(skip(self), err)]
    async fn list_team_members(
        &self,
        entity_access_receipt: EntityAccessReceipt<MemberTeamRole>,
    ) -> Result<TeamMembers, TeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();

        let members = self.team_repository.get_team_by_id(&team_id).await?.members;
        let invited = self.team_repository.get_team_invites(&team_id).await?;

        Ok(TeamMembers { members, invited })
    }
}

impl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC> TeamService
    for TeamServiceImpl<TR, CS, URPS, NI, CE, TCRMS, TA, CNE, EB, OEC>
where
    TR: TeamRepository,
    CS: ChannelService + Clone,
    URPS: UserRolesAndPermissionsService,
    NI: NotificationIngress,
    CE: CrmEnqueuer,
    TCRMS: TeamCrmSettingsRepository,
    TA: TeamAnalytics,
    CNE: ContactsEnqueuer,
    EB: MacroEventBroker + Clone,
    OEC: OwnedEntityCleanup,
{
    #[tracing::instrument(skip(self), err)]
    async fn create_team(
        &self,
        user_id: &MacroUserIdStr<'_>,
        team_name: &str,
        allow_domain_join: bool,
    ) -> Result<Team, CreateTeamError> {
        // CRM records are available immediately. Email backfill is requested
        // separately when each member explicitly consents to their mailbox.
        let team_slug = team_slug_from_name(team_name);
        let owner_plan = SeatPlan::from_roles(
            &self
                .user_roles_and_permissions_service
                .get_user_roles(user_id)
                .await
                .map_err(|e| CreateTeamError::StorageLayerError(e.into()))?,
        );
        // Colleagues who sign up with the owner's work domain join the team
        // automatically unless the owner opted out. Owners can change it in
        // settings.
        let owner_email = user_id.email_part().lowercase();
        let auto_join_domain = (allow_domain_join
            && !is_generic_email_domain(owner_email.domain_part()))
        .then(|| owner_email.domain_part().to_owned());
        let team = self
            .team_repository
            .create_team(
                user_id,
                team_name,
                &team_slug,
                owner_plan,
                auto_join_domain.as_deref(),
            )
            .await?;
        let owner_id = user_id.clone().into_owned();
        self.channel_service
            .create_channel(
                Sender::new_from_user(owner_id.clone()),
                None,
                CreateChannelRequest {
                    name: Some(team.name().to_owned()),
                    channel_type: ChannelType::Team,
                    team_id: Some(*team.id()),
                    auto_join_team: true,
                    participants: HashSet::from([owner_id]),
                },
            )
            .await
            .map_err(|error| CreateTeamError::StorageLayerError(error.into()))?;

        self.team_repository
            .move_github_app_installation_to_team_if_exists(user_id, team.id())
            .await?;

        self.track_team_analytics_event(TeamAnalyticsEvent::TeamCreated {
            team_id: *team.id(),
            owner_id: user_id.clone().into_owned(),
            team_name: team.name().to_owned(),
        })
        .await;
        self.publish_team_event(&TeamMacroEvent::created(TeamCreatedMetadata {
            team_id: *team.id(),
            name: team.name().to_owned(),
            slug: team.slug().to_owned(),
            owner: user_id.clone().into_owned(),
            enterprise: team.enterprise(),
            paid: false,
            auto_join_domain,
        }));

        Ok(team)
    }

    #[tracing::instrument(skip(self), err)]
    async fn invite_users_to_team(
        &self,
        entity_access_receipt: EntityAccessReceipt<MemberTeamRole>,
        invites: non_empty::NonEmpty<&[Email<Lowercase<'_>>]>,
        is_agent: bool,
    ) -> Result<Vec<TeamInvite<'_>>, InviteUsersToTeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();

        let enterprise = self
            .team_repository
            .get_team_enterprise_status(&team_id)
            .await?;

        let invited_by = entity_access_receipt
            .get_authenticated_user()
            .map_err(|e| InviteUsersToTeamError::TeamError(TeamError::AccessError(e)))?;

        // Inviting is member-level by default; when the team has turned
        // `allow_non_admin_invites` off, only admins/owners may invite.
        if !self
            .team_repository
            .get_team_allow_non_admin_invites(&team_id)
            .await?
        {
            let role = self
                .team_repository
                .get_team_role(&team_id, invited_by)
                .await?;
            if !matches!(role, Some(TeamRole::Admin | TeamRole::Owner)) {
                return Err(InviteUsersToTeamError::NonAdminInvitesDisabled);
            }
        }

        let new_invites = self
            .team_repository
            .get_new_invites(&team_id, invites.clone())
            .await?;

        // Every new invite sends an email, so a team cannot be used to mail
        // strangers in bulk. Enterprise teams onboard many people at once.
        if !enterprise && !new_invites.is_empty() {
            let day_ago = chrono::Utc::now() - chrono::Duration::days(1);
            let invited_today = self
                .team_repository
                .get_team_invites(&team_id)
                .await?
                .iter()
                .filter(|invite| invite.created_at > day_ago)
                .count();
            if invited_today + new_invites.len() > MAX_TEAM_INVITES_PER_DAY {
                return Err(InviteUsersToTeamError::TooManyEmails);
            }
        }

        let new_invite_emails: HashSet<String> = new_invites
            .iter()
            .map(|email| email.as_ref().to_owned())
            .collect();

        let invited = self
            .team_repository
            .invite_users_to_team(&team_id, invited_by, invites, is_agent)
            .await?;

        let team_name = if invited.is_empty() {
            None
        } else {
            self.team_repository.get_team_name(&team_id).await.ok()
        };

        // Send notifications for new invites
        if !invited.is_empty()
            && let Some(team_name) = team_name.clone()
        {
            let invited_by_owned = invited_by.clone().into_owned();
            let inviter_name = self.inviter_name(invited_by).await;
            let mut sent_invite_ids = Vec::new();
            for invite in &invited {
                if self
                    .send_invite_notification(
                        MacroUserIdStr::try_from_email(invite.email.as_ref())
                            .expect("this cannot fail"),
                        invite.team_invite_id,
                        InviteToTeamMetadata {
                            team_id,
                            team_invite_id: invite.team_invite_id,
                            invited_by: invited_by_owned.clone(),
                            team_name: team_name.clone(),
                            role: None,
                            sender_profile_picture_url: None,
                            invitee_plan: InviteePlan::Free,
                            reminder: false,
                            is_agent: invite.is_agent,
                            inviter_name: inviter_name.clone(),
                        },
                    )
                    .await
                    .inspect_err(
                        |e| tracing::error!(error=?e, "unable to send invite notification"),
                    )
                    .is_ok()
                {
                    sent_invite_ids.push(invite.team_invite_id);
                }
            }
            if !sent_invite_ids.is_empty() {
                self.team_repository
                    .mark_invites_sent(&sent_invite_ids)
                    .await
                    .inspect_err(|e| tracing::error!(error=?e, "unable to mark invites as sent"))
                    .ok();
            }
        }

        for invite in &invited {
            if !new_invite_emails.contains(invite.email.as_ref()) {
                continue;
            }

            self.track_team_analytics_event(TeamAnalyticsEvent::TeamInvited {
                team_id,
                team_invite_id: invite.team_invite_id,
                inviter_id: invited_by.clone().into_owned(),
                team_name: team_name.clone(),
            })
            .await;
            self.publish_team_event(&TeamMacroEvent::invite_created(TeamInviteCreatedMetadata {
                team_id,
                invite_id: invite.team_invite_id,
                email: invite.email.as_ref().to_owned(),
                invited_by: invited_by.clone().into_owned(),
                team_name: team_name.clone(),
            }));
        }

        Ok(invited)
    }

    #[tracing::instrument(skip(self, entity_access_receipt, user_id), fields(team_id = %entity_access_receipt.entity().entity_id), err)]
    async fn remove_user_from_team(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<(), RemoveUserFromTeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();
        let removed_by_id = entity_access_receipt
            .get_authenticated_user()
            .map_err(|e| RemoveUserFromTeamError::TeamError(TeamError::AccessError(e)))?
            .clone()
            .into_owned();

        // Only agent teammates hold an included seat.
        if self
            .team_repository
            .is_seat_included(&team_id, user_id)
            .await?
        {
            return Err(RemoveUserFromTeamError::AgentTeammate);
        }

        self.remove_member(team_id, user_id, removed_by_id).await
    }

    #[tracing::instrument(skip(self), err)]
    async fn remove_team_agent(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        agent_user_id: &MacroUserIdStr<'_>,
    ) -> Result<(), RemoveUserFromTeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();
        let removed_by_id = entity_access_receipt
            .get_authenticated_user()
            .map_err(|e| RemoveUserFromTeamError::TeamError(TeamError::AccessError(e)))?
            .clone()
            .into_owned();

        self.remove_member(team_id, agent_user_id, removed_by_id)
            .await
    }

    #[tracing::instrument(skip(self), err)]
    async fn take_back_team_agent(
        &self,
        team_id: uuid::Uuid,
        agent_user_id: &MacroUserIdStr<'_>,
        removed_by: MacroUserIdStr<'static>,
    ) -> Result<(), RemoveUserFromTeamError> {
        self.remove_member(team_id, agent_user_id, removed_by).await
    }

    #[tracing::instrument(skip(self), err)]
    async fn reject_invitation(
        &self,
        user_id: &MacroUserIdStr<'_>,
        team_invite_id: &uuid::Uuid,
    ) -> Result<(), RemoveTeamInviteError> {
        let team_invite = self
            .team_repository
            .get_team_invite_by_id(team_invite_id)
            .await?;

        if team_invite.email.as_ref() != user_id.email_part().as_ref() {
            return Err(RemoveTeamInviteError::UserNotInTeam);
        }

        self.team_repository
            .delete_team_invite(&team_invite.team_id, team_invite_id)
            .await?;

        self.publish_team_event(&TeamMacroEvent::invite_rejected(
            TeamInviteRejectedMetadata {
                team_id: team_invite.team_id,
                invite_id: team_invite.team_invite_id,
                email: team_invite.email.as_ref().to_owned(),
                actor_user_id: user_id.clone().into_owned(),
            },
        ));

        Ok(())
    }

    #[tracing::instrument(skip(self), err)]
    async fn delete_team_invite(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        team_invite_id: &uuid::Uuid,
    ) -> Result<(), RemoveTeamInviteError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();
        let actor_user_id = entity_access_receipt
            .get_authenticated_user()
            .map_err(|error| RemoveTeamInviteError::TeamError(TeamError::AccessError(error)))?
            .clone()
            .into_owned();
        let team_invite = self
            .team_repository
            .get_team_invite_by_id(team_invite_id)
            .await?;

        self.team_repository
            .delete_team_invite(&team_id, team_invite_id)
            .await?;

        self.publish_team_event(&TeamMacroEvent::invite_revoked(TeamInviteRevokedMetadata {
            team_id,
            invite_id: team_invite.team_invite_id,
            email: team_invite.email.as_ref().to_owned(),
            actor_user_id,
        }));

        Ok(())
    }

    #[tracing::instrument(skip(self), err)]
    async fn delete_team(
        &self,
        entity_access_receipt: EntityAccessReceipt<OwnerTeamRole>,
    ) -> Result<(), DeleteTeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();
        let actor_user_id = entity_access_receipt
            .get_authenticated_user()
            .map_err(|error| DeleteTeamError::TeamError(TeamError::AccessError(error)))?
            .clone()
            .into_owned();

        self.delete_team_as(team_id, actor_user_id).await
    }

    #[tracing::instrument(skip(self), err)]
    async fn remove_user_from_all_teams(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<(), RemoveUserFromAllTeamsError> {
        let teams = self.team_repository.get_user_teams(user_id).await?;
        for team in teams {
            let team_id = *team.id();
            if team.owner_id() == user_id.as_ref() {
                self.delete_team_as(team_id, user_id.clone().into_owned())
                    .await?;
            } else {
                match self
                    .remove_member(team_id, user_id, user_id.clone().into_owned())
                    .await
                {
                    // The goal is that the user is off the team, so a
                    // membership that vanished between the lookup and the
                    // removal is already done.
                    Ok(()) | Err(RemoveUserFromTeamError::UserNotInTeam) => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(())
    }

    #[tracing::instrument(skip(self, user_id), err)]
    async fn join_team(
        &self,
        team_invite_id: &uuid::Uuid,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<TeamMember<'_>, JoinTeamError> {
        // This will fail if the user is already in another team
        let accepted_invite = self
            .team_repository
            .accept_team_invite(team_invite_id, user_id)
            .await
            .map_err(JoinTeamError::TeamError)?;
        let team_member = accepted_invite.member.clone();
        self.admit_member(&team_member, Membership::Invite(&accepted_invite))
            .await?;

        let teammate_ids = self.welcome_member(&team_member).await;
        self.reward_inviter(
            &accepted_invite.invite.invited_by,
            user_id,
            format!("team-invite:{}", accepted_invite.invite.id),
        )
        .await;

        self.track_team_analytics_event(TeamAnalyticsEvent::TeamJoined {
            team_id: team_member.team_id,
            team_invite_id: accepted_invite.invite.id,
            member_id: team_member.user_id.clone().into_owned(),
            role: team_member.role,
        })
        .await;
        self.publish_team_event(&TeamMacroEvent::member_joined(TeamMemberJoinedMetadata {
            team_id: team_member.team_id,
            member_id: team_member.user_id.clone().into_owned(),
            teammate_ids,
            role: team_member.role,
            join_method: TeamJoinMethod::InviteAccepted {
                invite_id: accepted_invite.invite.id,
                invited_by: accepted_invite.invite.invited_by,
            },
        }));

        Ok(team_member)
    }

    #[tracing::instrument(skip(self), err)]
    async fn get_team(
        &self,
        entity_access_receipt: EntityAccessReceipt<MemberTeamRole>,
    ) -> Result<TeamWithMembers, TeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();
        self.team_repository.get_team_by_id(&team_id).await
    }

    #[tracing::instrument(skip(self), err)]
    async fn get_user_teams(&self, user_id: &MacroUserIdStr<'_>) -> Result<Vec<Team>, TeamError> {
        self.team_repository.get_user_teams(user_id).await
    }

    #[tracing::instrument(skip(self), err)]
    async fn get_user_invites(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<Vec<TeamInviteDetails>, TeamError> {
        self.team_repository.get_user_team_invites(user_id).await
    }

    #[tracing::instrument(skip(self), err)]
    async fn get_team_invites(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
    ) -> Result<Vec<TeamInviteDetails>, TeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();
        self.team_repository.get_team_invites(&team_id).await
    }

    #[tracing::instrument(skip_all, fields(team_id = %entity_access_receipt.entity().entity_id), err)]
    async fn patch_team(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        req: &PatchTeamRequest,
    ) -> Result<(), TeamError> {
        let actor_user_id = entity_access_receipt
            .get_authenticated_user()
            .map_err(TeamError::AccessError)?
            .clone()
            .into_owned();
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();

        if let Some(change) = &req.member_crm_access {
            self.crm_access_rollout.require_enabled().await?;
            if req
                .user_role_updates
                .as_ref()
                .is_some_and(|updates| !updates.is_empty())
            {
                return Err(TeamError::BadRequest(
                    "change roles and CRM access in separate requests".into(),
                ));
            }
            self.team_repository
                .set_member_crm_access(team_id, &actor_user_id, &change.user_id, change.enabled)
                .await?;
        }

        if let Some(user_role_updates) = req.user_role_updates.as_ref() {
            if user_role_updates.iter().any(|u| u.role == TeamRole::Owner) {
                return Err(TeamError::BadRequest(
                    "cannot assign the Owner role".to_string(),
                ));
            }

            if !user_role_updates.is_empty() {
                let team = self.team_repository.get_team_by_id(&team_id).await?;

                if user_role_updates
                    .iter()
                    .any(|u| u.team_user_id.as_ref() == team.team.owner_id())
                {
                    return Err(TeamError::BadRequest(
                        "cannot downgrade the team owner's role".to_string(),
                    ));
                }

                for update in user_role_updates {
                    let previous_role = team
                        .members
                        .iter()
                        .find(|member| member.user_id == update.team_user_id)
                        .map(|member| member.role);
                    self.team_repository
                        .patch_team_user_role(&team_id, &update.team_user_id, update.role)
                        .await?;
                    self.publish_team_event(&TeamMacroEvent::member_role_changed(
                        TeamMemberRoleChangedMetadata {
                            team_id,
                            actor_user_id: actor_user_id.clone(),
                            member_id: update.team_user_id.clone(),
                            role: update.role,
                            previous_role,
                        },
                    ));
                }
            }
        }

        self.team_repository.patch_team(&team_id, req).await?;
        if req.name.is_some() || req.slug.is_some() {
            self.publish_team_event(&TeamMacroEvent::updated(TeamUpdatedMetadata {
                team_id,
                actor_user_id,
                name: req.name.clone(),
                slug: req.slug.clone(),
            }));
        }

        Ok(())
    }

    #[tracing::instrument(skip(self), err)]
    async fn get_team_user_permissions(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<HashSet<roles_and_permissions::domain::model::PermissionId>, TeamError> {
        self.user_roles_and_permissions_service
            .get_user_permissions(user_id)
            .await
            .map_err(|e| TeamError::StorageLayerError(e.into()))
    }

    #[tracing::instrument(skip(self), err)]
    async fn set_team_crm_enabled(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        enabled: bool,
        backfill: bool,
    ) -> Result<PatchTeamCrmSettingsResponse, TeamError> {
        let _ = (entity_access_receipt, backfill);
        if !enabled {
            return Err(TeamError::BadRequest(
                "Manage member CRM access separately from mailbox contribution consent".into(),
            ));
        }
        Ok(PatchTeamCrmSettingsResponse {
            enabled: true,
            changed: false,
            backfill_enqueued: 0,
            backfill_failed: 0,
        })
    }

    #[tracing::instrument(skip(self), err)]
    async fn toggle_auto_join_domain(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
    ) -> Result<Option<String>, ToggleAutoJoinDomainError> {
        let actor_user_id = entity_access_receipt
            .get_authenticated_user()
            .map_err(TeamError::AccessError)?
            .clone()
            .into_owned();
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();

        let auto_join_domain = self
            .team_repository
            .toggle_auto_join_domain(&team_id)
            .await?;
        self.publish_team_event(&TeamMacroEvent::auto_join_domain_toggled(
            TeamAutoJoinDomainToggledMetadata {
                team_id,
                actor_user_id,
                auto_join_domain: auto_join_domain.clone(),
            },
        ));

        Ok(auto_join_domain)
    }

    #[tracing::instrument(skip(self), err)]
    async fn toggle_allow_non_admin_invites(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
    ) -> Result<bool, TeamError> {
        let team_id =
            macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id).unwrap();

        self.team_repository
            .toggle_allow_non_admin_invites(&team_id)
            .await
    }

    #[tracing::instrument(skip(self), err)]
    async fn try_join_team_by_domain(
        &self,
        user_id: &MacroUserIdStr<'_>,
    ) -> Result<Option<TeamMember<'static>>, JoinTeamDirectlyError> {
        let Some(team_id) = self.team_repository.get_team_id_by_domain(user_id).await? else {
            return Ok(None);
        };

        self.join_team_directly(
            &team_id,
            user_id,
            TeamJoinMethod::DomainAutoJoin,
            SeatKind::Member,
        )
        .await
    }

    #[tracing::instrument(skip(self, entity_access_receipt, agent_user_id), fields(team_id = %entity_access_receipt.entity().entity_id), err)]
    async fn add_team_agent(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        agent_user_id: &MacroUserIdStr<'_>,
    ) -> Result<TeamMember<'static>, JoinTeamDirectlyError> {
        let team_id = macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id)
            .map_err(|_| TeamError::TeamDoesNotExist)?;
        let added_by = entity_access_receipt
            .get_authenticated_user()
            .map_err(TeamError::AccessError)?
            .clone()
            .into_owned();

        self.join_team_directly(
            &team_id,
            agent_user_id,
            TeamJoinMethod::TeamAgent { added_by },
            SeatKind::Included,
        )
        .await?
        .ok_or(JoinTeamDirectlyError::AlreadyMember)
    }

    #[tracing::instrument(skip(self, entity_access_receipt, agent_user_id), fields(team_id = %entity_access_receipt.entity().entity_id), err)]
    async fn undo_team_agent_join(
        &self,
        entity_access_receipt: EntityAccessReceipt<AdminTeamRole>,
        agent_user_id: &MacroUserIdStr<'_>,
    ) -> Result<(), RemoveUserFromTeamError> {
        let team_id = macro_uuid::string_to_uuid(&entity_access_receipt.entity().entity_id)
            .map_err(|_| RemoveUserFromTeamError::TeamDoesNotExist)?;

        if !self
            .team_repository
            .is_seat_included(&team_id, agent_user_id)
            .await?
        {
            let is_member = self
                .team_repository
                .get_all_team_members(&team_id)
                .await?
                .iter()
                .any(|member| member.user_id.as_ref() == agent_user_id.as_ref());

            return Err(if is_member {
                RemoveUserFromTeamError::SeatNotIncluded
            } else {
                RemoveUserFromTeamError::UserNotInTeam
            });
        }

        self.team_repository
            .remove_user_from_team(&team_id, agent_user_id)
            .await?;

        Ok(())
    }
}
